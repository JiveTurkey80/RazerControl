use windows::Win32::Media::DirectShow::{
    CameraControl_Exposure, CameraControl_Flags_Auto, CameraControl_Flags_Manual,
    CameraControl_Focus, CameraControl_Iris, CameraControl_Pan, CameraControl_Roll,
    CameraControl_Tilt, CameraControl_Zoom, IAMCameraControl, IAMVideoProcAmp, IBaseFilter,
    ICreateDevEnum, VideoProcAmp_BacklightCompensation, VideoProcAmp_Brightness,
    VideoProcAmp_ColorEnable, VideoProcAmp_Contrast, VideoProcAmp_Flags_Auto,
    VideoProcAmp_Flags_Manual, VideoProcAmp_Gain, VideoProcAmp_Gamma, VideoProcAmp_Hue,
    VideoProcAmp_Saturation, VideoProcAmp_Sharpness, VideoProcAmp_WhiteBalance,
};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IEnumMoniker, IMoniker, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use std::cell::{Cell, RefCell};
use windows::core::{w, Interface, GUID, HRESULT, PCWSTR, VARIANT};

thread_local! {
    static KIYO_FILTER: RefCell<Option<(String, IBaseFilter)>> = const { RefCell::new(None) };
    static KIYO_SCANNED: Cell<bool> = const { Cell::new(false) };
}

pub fn invalidate_kiyo_x_cache() {
    KIYO_FILTER.with(|slot| {
        *slot.borrow_mut() = None;
    });
    KIYO_SCANNED.with(|scanned| scanned.set(false));
}

const CLSID_SYSTEM_DEVICE_ENUM: GUID = GUID::from_u128(0x62BE5D10_60EB_11D0_BD3B_00A0C911CE86);
const CLSID_VIDEO_INPUT_DEVICE_CATEGORY: GUID =
    GUID::from_u128(0x860BB310_5D01_11D0_BD3B_00A0C911CE86);

const RPC_E_CHANGED_MODE_HR: HRESULT = HRESULT(0x80010106u32 as i32);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CameraPropKind {
    ProcAmp(i32),
    CamCtrl(i32),
}

#[derive(Clone)]
pub struct CameraPropState {
    pub label: &'static str,
    pub kind: CameraPropKind,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub default: i32,
    pub supports_auto: bool,
    pub value: i32,
    pub is_auto: bool,
}

#[derive(Clone, Default)]
pub struct KiyoXState {
    pub found: bool,
    pub device_name: String,
    pub props: Vec<CameraPropState>,
}

/// Layout sample for Settings preview. These rows are not read from a camera.
pub fn preview_kiyo_x_props() -> Vec<CameraPropState> {
    fn prop(
        label: &'static str,
        kind: CameraPropKind,
        min: i32,
        max: i32,
        default: i32,
        supports_auto: bool,
    ) -> CameraPropState {
        CameraPropState {
            label,
            kind,
            min,
            max,
            step: 1,
            default,
            supports_auto,
            value: default,
            is_auto: supports_auto,
        }
    }

    vec![
        prop(
            "Brightness",
            CameraPropKind::ProcAmp(VideoProcAmp_Brightness.0),
            0,
            255,
            128,
            false,
        ),
        prop(
            "Contrast",
            CameraPropKind::ProcAmp(VideoProcAmp_Contrast.0),
            0,
            255,
            128,
            false,
        ),
        prop(
            "Saturation",
            CameraPropKind::ProcAmp(VideoProcAmp_Saturation.0),
            0,
            255,
            128,
            false,
        ),
        prop(
            "White Balance (K)",
            CameraPropKind::ProcAmp(VideoProcAmp_WhiteBalance.0),
            2800,
            6500,
            4000,
            true,
        ),
        prop(
            "Sharpness",
            CameraPropKind::ProcAmp(VideoProcAmp_Sharpness.0),
            0,
            255,
            128,
            false,
        ),
        prop(
            "Backlight Compensation",
            CameraPropKind::ProcAmp(VideoProcAmp_BacklightCompensation.0),
            0,
            1,
            0,
            false,
        ),
        prop("Gain", CameraPropKind::ProcAmp(VideoProcAmp_Gain.0), 0, 255, 0, false),
        prop("Hue", CameraPropKind::ProcAmp(VideoProcAmp_Hue.0), -180, 180, 0, false),
        prop(
            "Gamma",
            CameraPropKind::ProcAmp(VideoProcAmp_Gamma.0),
            100,
            300,
            100,
            false,
        ),
        prop(
            "Color Enable",
            CameraPropKind::ProcAmp(VideoProcAmp_ColorEnable.0),
            0,
            1,
            1,
            false,
        ),
        prop(
            "Exposure",
            CameraPropKind::CamCtrl(CameraControl_Exposure.0),
            -11,
            -2,
            -5,
            true,
        ),
        prop(
            "Focus",
            CameraPropKind::CamCtrl(CameraControl_Focus.0),
            0,
            250,
            0,
            true,
        ),
        prop(
            "Zoom",
            CameraPropKind::CamCtrl(CameraControl_Zoom.0),
            100,
            400,
            100,
            false,
        ),
    ]
}

fn ensure_com_init() {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() && hr != RPC_E_CHANGED_MODE_HR {
            // Best-effort; COM calls below will surface errors if COM is unavailable.
        }
    }
}

unsafe fn read_prop_bag_string(bag: &IPropertyBag, name: PCWSTR) -> Option<String> {
    let mut var = VARIANT::default();
    if bag.Read(name, &mut var, None).is_ok() {
        return Some(var.to_string());
    }
    None
}

fn find_kiyo_x_filter() -> Result<Option<(String, IBaseFilter)>, String> {
    if let Some(cached) = KIYO_FILTER.with(|slot| slot.borrow().clone()) {
        return Ok(Some(cached));
    }
    // A miss stays cached until an explicit rescan. Walking DirectShow again on
    // every Webcam tab click can stall the window for seconds.
    if KIYO_SCANNED.with(|scanned| scanned.get()) {
        return Ok(None);
    }
    ensure_com_init();

    unsafe {
        let dev_enum: ICreateDevEnum =
            CoCreateInstance(&CLSID_SYSTEM_DEVICE_ENUM, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("SystemDeviceEnum error: {e}"))?;

        let mut enum_moniker: Option<IEnumMoniker> = None;
        let hr = dev_enum.CreateClassEnumerator(
            &CLSID_VIDEO_INPUT_DEVICE_CATEGORY,
            &mut enum_moniker,
            0,
        );
        if hr.is_err() {
            KIYO_SCANNED.with(|scanned| scanned.set(true));
            return Ok(None);
        }
        let Some(enum_moniker) = enum_moniker else {
            KIYO_SCANNED.with(|scanned| scanned.set(true));
            return Ok(None);
        };

        let mut monikers: [Option<IMoniker>; 1] = [None];
        let mut fetched = 0u32;

        while enum_moniker.Next(&mut monikers, Some(&mut fetched)).is_ok() && fetched > 0 {
            let Some(moniker) = monikers[0].take() else {
                continue;
            };

            let bag_res: Result<IPropertyBag, _> = moniker.BindToStorage(None, None);
            let Ok(bag) = bag_res else {
                continue;
            };

            let friendly = read_prop_bag_string(&bag, w!("FriendlyName")).unwrap_or_default();
            let dev_path = read_prop_bag_string(&bag, w!("DevicePath")).unwrap_or_default();

            let f_low = friendly.to_ascii_lowercase();
            let p_low = dev_path.to_ascii_lowercase();

            if f_low.contains("kiyo x") || p_low.contains("vid_1532&pid_0e06") {
                let filter: IBaseFilter = moniker
                    .BindToObject(None, None)
                    .map_err(|e| format!("BindToObject failed: {e}"))?;
                KIYO_FILTER.with(|slot| {
                    *slot.borrow_mut() = Some((friendly.clone(), filter.clone()));
                });
                KIYO_SCANNED.with(|scanned| scanned.set(true));
                return Ok(Some((friendly, filter)));
            }
        }
    }

    KIYO_SCANNED.with(|scanned| scanned.set(true));
    Ok(None)
}

pub fn query_kiyo_x() -> Result<KiyoXState, String> {
    let Some((device_name, filter)) = find_kiyo_x_filter()? else {
        return Ok(KiyoXState::default());
    };

    let mut props = Vec::new();

    unsafe {
        if let Ok(proc_amp) = filter.cast::<IAMVideoProcAmp>() {
            let list = [
                ("Brightness", VideoProcAmp_Brightness.0),
                ("Contrast", VideoProcAmp_Contrast.0),
                ("Saturation", VideoProcAmp_Saturation.0),
                ("White Balance (K)", VideoProcAmp_WhiteBalance.0),
                ("Sharpness", VideoProcAmp_Sharpness.0),
                ("Backlight Compensation", VideoProcAmp_BacklightCompensation.0),
                ("Gain", VideoProcAmp_Gain.0),
                ("Hue", VideoProcAmp_Hue.0),
                ("Gamma", VideoProcAmp_Gamma.0),
                ("Color Enable", VideoProcAmp_ColorEnable.0),
            ];
            for (label, id) in list {
                let (mut min, mut max, mut step, mut default, mut caps) = (0, 0, 0, 0, 0);
                if proc_amp
                    .GetRange(id, &mut min, &mut max, &mut step, &mut default, &mut caps)
                    .is_ok()
                {
                    let (mut val, mut flags) = (default, 0);
                    let _ = proc_amp.Get(id, &mut val, &mut flags);
                    props.push(CameraPropState {
                        label,
                        kind: CameraPropKind::ProcAmp(id),
                        min,
                        max,
                        step: step.max(1),
                        default,
                        supports_auto: (caps & VideoProcAmp_Flags_Auto.0) != 0,
                        value: val,
                        is_auto: (flags & VideoProcAmp_Flags_Auto.0) != 0,
                    });
                }
            }
        }

        if let Ok(cam_ctrl) = filter.cast::<IAMCameraControl>() {
            let list = [
                ("Exposure", CameraControl_Exposure.0),
                ("Focus", CameraControl_Focus.0),
                ("Zoom", CameraControl_Zoom.0),
                ("Pan", CameraControl_Pan.0),
                ("Tilt", CameraControl_Tilt.0),
                ("Roll", CameraControl_Roll.0),
                ("Iris", CameraControl_Iris.0),
            ];
            for (label, id) in list {
                let (mut min, mut max, mut step, mut default, mut caps) = (0, 0, 0, 0, 0);
                if cam_ctrl
                    .GetRange(id, &mut min, &mut max, &mut step, &mut default, &mut caps)
                    .is_ok()
                {
                    let (mut val, mut flags) = (default, 0);
                    let _ = cam_ctrl.Get(id, &mut val, &mut flags);
                    props.push(CameraPropState {
                        label,
                        kind: CameraPropKind::CamCtrl(id),
                        min,
                        max,
                        step: step.max(1),
                        default,
                        supports_auto: (caps & CameraControl_Flags_Auto.0) != 0,
                        value: val,
                        is_auto: (flags & CameraControl_Flags_Auto.0) != 0,
                    });
                }
            }
        }
    }

    Ok(KiyoXState {
        found: true,
        device_name,
        props,
    })
}

pub fn set_kiyo_x_prop(prop: &CameraPropState) -> Result<(), String> {
    let set_once = |filter: &IBaseFilter| -> Result<(), String> {
        unsafe {
            match prop.kind {
                CameraPropKind::ProcAmp(id) => {
                    let proc_amp: IAMVideoProcAmp = filter
                        .cast()
                        .map_err(|e| format!("IAMVideoProcAmp unavailable: {e}"))?;
                    let flags = if prop.is_auto && prop.supports_auto {
                        VideoProcAmp_Flags_Auto.0
                    } else {
                        VideoProcAmp_Flags_Manual.0
                    };
                    proc_amp
                        .Set(id, prop.value, flags)
                        .map_err(|e| format!("Set {} failed: {e}", prop.label))?;
                }
                CameraPropKind::CamCtrl(id) => {
                    let cam_ctrl: IAMCameraControl = filter
                        .cast()
                        .map_err(|e| format!("IAMCameraControl unavailable: {e}"))?;
                    let flags = if prop.is_auto && prop.supports_auto {
                        CameraControl_Flags_Auto.0
                    } else {
                        CameraControl_Flags_Manual.0
                    };
                    cam_ctrl
                        .Set(id, prop.value, flags)
                        .map_err(|e| format!("Set {} failed: {e}", prop.label))?;
                }
            }
        }
        Ok(())
    };

    let Some((_, filter)) = find_kiyo_x_filter()? else {
        return Err("Razer Kiyo X not found".to_string());
    };
    match set_once(&filter) {
        Ok(()) => Ok(()),
        Err(first) => {
            invalidate_kiyo_x_cache();
            let Some((_, filter)) = find_kiyo_x_filter()? else {
                return Err(first);
            };
            set_once(&filter)
        }
    }
}

pub fn reset_kiyo_x_defaults(props: &mut [CameraPropState]) -> Result<(), String> {
    let Some((_, filter)) = find_kiyo_x_filter()? else {
        return Err("Razer Kiyo X not found".to_string());
    };

    unsafe {
        let proc_amp = filter.cast::<IAMVideoProcAmp>().ok();
        let cam_ctrl = filter.cast::<IAMCameraControl>().ok();

        for prop in props.iter_mut() {
            prop.value = prop.default;
            prop.is_auto = prop.supports_auto;

            match prop.kind {
                CameraPropKind::ProcAmp(id) => {
                    if let Some(ref pa) = proc_amp {
                        let flags = if prop.is_auto {
                            VideoProcAmp_Flags_Auto.0
                        } else {
                            VideoProcAmp_Flags_Manual.0
                        };
                        let _ = pa.Set(id, prop.value, flags);
                    }
                }
                CameraPropKind::CamCtrl(id) => {
                    if let Some(ref cc) = cam_ctrl {
                        let flags = if prop.is_auto {
                            CameraControl_Flags_Auto.0
                        } else {
                            CameraControl_Flags_Manual.0
                        };
                        let _ = cc.Set(id, prop.value, flags);
                    }
                }
            }
        }
    }

    Ok(())
}
