use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    STGM_READ,
};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::core::{GUID, HRESULT, PCWSTR};

const RPC_E_CHANGED_MODE_HR: HRESULT = HRESULT(0x80010106u32 as i32);
const ENDPOINT_CACHE_TTL: Duration = Duration::from_secs(2);

struct EndpointCache {
    filled_at: Instant,
    render: Vec<(String, IMMDevice)>,
    capture: Vec<(String, IMMDevice)>,
}

thread_local! {
    static ENDPOINT_CACHE: RefCell<Option<EndpointCache>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AudioFlow {
    Render,
    Capture,
}

impl AudioFlow {
    fn as_win32(self) -> EDataFlow {
        match self {
            AudioFlow::Render => eRender,
            AudioFlow::Capture => eCapture,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AudioEndpointState {
    pub found: bool,
    pub volume_pct: f32,
    pub muted: bool,
}

impl Default for AudioEndpointState {
    fn default() -> Self {
        Self {
            found: false,
            volume_pct: 100.0,
            muted: false,
        }
    }
}

fn ensure_com_init() {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() && hr != RPC_E_CHANGED_MODE_HR {
            // Best-effort; COM calls below will surface errors if COM is unavailable.
        }
    }
}

fn enumerate_flow(flow: AudioFlow) -> Result<Vec<(String, IMMDevice)>, String> {
    ensure_com_init();
    let mut devices = Vec::new();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("MMDeviceEnumerator error: {e}"))?;

        let collection = enumerator
            .EnumAudioEndpoints(flow.as_win32(), DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("EnumAudioEndpoints error: {e}"))?;

        let count = collection
            .GetCount()
            .map_err(|e| format!("GetCount error: {e}"))?;

        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                continue;
            };
            let Ok(prop) = store.GetValue(&PKEY_Device_FriendlyName) else {
                continue;
            };
            let Ok(pwstr) = PropVariantToStringAlloc(&prop) else {
                continue;
            };
            let friendly = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            if !friendly.is_empty() {
                devices.push((friendly, device));
            }
        }
    }
    Ok(devices)
}

pub fn invalidate_endpoint_cache() {
    ENDPOINT_CACHE.with(|cache| {
        *cache.borrow_mut() = None;
    });
}

fn refresh_endpoint_cache() -> Result<(), String> {
    let render = enumerate_flow(AudioFlow::Render)?;
    let capture = enumerate_flow(AudioFlow::Capture)?;
    ENDPOINT_CACHE.with(|cache| {
        *cache.borrow_mut() = Some(EndpointCache {
            filled_at: Instant::now(),
            render,
            capture,
        });
    });
    Ok(())
}

fn cached_endpoints(flow: AudioFlow, force: bool) -> Result<Vec<(String, IMMDevice)>, String> {
    let stale = ENDPOINT_CACHE.with(|cache| match cache.borrow().as_ref() {
        Some(cached) => force || cached.filled_at.elapsed() >= ENDPOINT_CACHE_TTL,
        None => true,
    });
    if stale {
        refresh_endpoint_cache()?;
    }
    Ok(ENDPOINT_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .map(|cached| match flow {
                AudioFlow::Render => cached.render.clone(),
                AudioFlow::Capture => cached.capture.clone(),
            })
            .unwrap_or_default()
    }))
}

fn find_endpoint(name_substr: &str, flow: AudioFlow) -> Result<Option<IMMDevice>, String> {
    let needle = name_substr.to_ascii_lowercase();
    Ok(cached_endpoints(flow, false)?.into_iter().find_map(
        |(friendly, device)| {
            if friendly.to_ascii_lowercase().contains(&needle) {
                Some(device)
            } else {
                None
            }
        },
    ))
}

pub fn list_render_endpoints() -> Result<Vec<String>, String> {
    Ok(cached_endpoints(AudioFlow::Render, true)?
        .into_iter()
        .map(|(name, _)| name)
        .collect())
}

pub fn get_endpoint_state(name_substr: &str, flow: AudioFlow) -> Result<AudioEndpointState, String> {
    let Some(device) = find_endpoint(name_substr, flow)? else {
        return Ok(AudioEndpointState::default());
    };

    unsafe {
        let ep_vol: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;

        let scalar = ep_vol
            .GetMasterVolumeLevelScalar()
            .map_err(|e| format!("GetMasterVolumeLevelScalar failed: {e}"))?;
        let muted = ep_vol
            .GetMute()
            .map_err(|e| format!("GetMute failed: {e}"))?
            .as_bool();

        Ok(AudioEndpointState {
            found: true,
            volume_pct: (scalar * 100.0).round().clamp(0.0, 100.0),
            muted,
        })
    }
}

pub fn set_endpoint_volume(name_substr: &str, flow: AudioFlow, volume_pct: f32) -> Result<(), String> {
    let device = find_endpoint(name_substr, flow)?
        .ok_or_else(|| format!("Audio endpoint '{name_substr}' not found"))?;

    unsafe {
        let ep_vol: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;

        let scalar = (volume_pct / 100.0).clamp(0.0, 1.0);
        ep_vol
            .SetMasterVolumeLevelScalar(scalar, &GUID::zeroed())
            .map_err(|e| format!("SetMasterVolumeLevelScalar failed: {e}"))?;
    }

    Ok(())
}

pub fn get_endpoint_peak(name_substr: &str, flow: AudioFlow) -> Result<f32, String> {
    let Some(device) = find_endpoint(name_substr, flow)? else {
        return Ok(0.0);
    };

    unsafe {
        let meter: IAudioMeterInformation = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate IAudioMeterInformation failed: {e}"))?;
        meter
            .GetPeakValue()
            .map_err(|e| format!("GetPeakValue failed: {e}"))
    }
}

pub fn set_endpoint_mute(name_substr: &str, flow: AudioFlow, muted: bool) -> Result<(), String> {
    let device = find_endpoint(name_substr, flow)?
        .ok_or_else(|| format!("Audio endpoint '{name_substr}' not found"))?;

    unsafe {
        let ep_vol: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;

        ep_vol
            .SetMute(muted, &GUID::zeroed())
            .map_err(|e| format!("SetMute failed: {e}"))?;
    }

    Ok(())
}

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
    get_mix_format: usize,
    get_device_format: usize,
    reset_device_format: usize,
    set_device_format: usize,
    get_processing_period: usize,
    set_processing_period: usize,
    get_share_mode: usize,
    set_share_mode: usize,
    get_property_value: usize,
    set_property_value: usize,
    set_default_endpoint: unsafe extern "system" fn(
        this: *mut std::ffi::c_void,
        wsz_device_id: PCWSTR,
        e_role: u32,
    ) -> HRESULT,
    set_endpoint_visibility: usize,
}

#[repr(C)]
struct IPolicyConfigRaw {
    vtbl: *const IPolicyConfigVtbl,
}

pub fn get_default_playback_name() -> Option<String> {
    ensure_com_init();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let prop = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let pwstr = PropVariantToStringAlloc(&prop).ok()?;
        let name = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const _));
        name
    }
}

pub fn set_default_playback_device(name_substr: &str) -> Result<String, String> {
    let device = find_endpoint(name_substr, AudioFlow::Render)?
        .ok_or_else(|| format!("Playback device '{name_substr}' not found"))?;

    unsafe {
        let id_pwstr = device
            .GetId()
            .map_err(|e| format!("GetId failed: {e}"))?;

        let friendly = device
            .OpenPropertyStore(STGM_READ)
            .ok()
            .and_then(|s| s.GetValue(&PKEY_Device_FriendlyName).ok())
            .and_then(|p| PropVariantToStringAlloc(&p).ok())
            .map(|pw| {
                let s = pw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pw.0 as *const _));
                s
            })
            .unwrap_or_else(|| name_substr.to_string());

        let mut policy_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = windows::Win32::System::Com::CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_POLICY_CONFIG_CLIENT,
            None,
            CLSCTX_ALL,
        );
        let res = match hr {
            Ok(unk) => {
                use windows::core::Interface;
                let qi_hr = (unk.vtable().QueryInterface)(
                    unk.as_raw(),
                    &IID_IPOLICY_CONFIG,
                    &mut policy_ptr,
                );
                if qi_hr.is_err() || policy_ptr.is_null() {
                    Err(format!("QueryInterface IPolicyConfig failed: {qi_hr:?}"))
                } else {
                    let raw = &*(policy_ptr as *const IPolicyConfigRaw);
                    let set_fn = (*raw.vtbl).set_default_endpoint;
                    let mut last_hr = HRESULT(0);
                    for role in 0..=2u32 {
                        last_hr = set_fn(policy_ptr, PCWSTR(id_pwstr.0), role);
                    }
                    ((*raw.vtbl).release)(policy_ptr);
                    if last_hr.is_err() {
                        Err(format!("SetDefaultEndpoint failed: {last_hr:?}"))
                    } else {
                        Ok(friendly)
                    }
                }
            }
            Err(e) => Err(format!("CoCreateInstance PolicyConfigClient failed: {e}")),
        };

        CoTaskMemFree(Some(id_pwstr.0 as *const _));
        res
    }
}
