#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod game_mode_hook;
mod theme;
mod tray;
mod widgets;
mod win_audio;
mod win_camera;

use config::{
    AppConfig, ChromaEffect, EqCustomPreset, EqPreset, KiyoPreset, PollingRate, SavedCameraProp,
};
use eframe::egui;
use hidapi::{HidApi, HidDevice};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use theme::{Theme, ThemeWatch};
use widgets::*;
use win_audio::{AudioEndpointState, AudioFlow};
use win_camera::KiyoXState;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD,
    REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW, WM_COMMAND,
};

// Vendor & Product IDs
const RAZER_VID: u16 = 0x1532;
const PID_BLACKWIDOW_V3: u16 = 0x024E;
const PID_KRAKEN_ULTIMATE: u16 = 0x0527;
const PID_LEVIATHAN_V2X: u16 = 0x054A;
const PID_SEIREN_V3_MINI: u16 = 0x056A;
const PID_KIYO_X: u16 = 0x0E06;
const PID_BASE_STATION_V2: u16 = 0x0F20;

const TXID: u8 = 0x1F;
const APP_TITLE: &str = "RazerControl";
const REPO_SLUG: &str = "JiveTurkey80/RazerControl";
const REPO_URL: &str = "https://github.com/JiveTurkey80/RazerControl";
const RAZER_NOTICE: &str = "This app is not affiliated with Razer Inc. It is not officially endorsed by Razer, Inc.";

// Most Razer HID commands use feature report id 0x00. Leviathan V2 X only
// accepts 91-byte feature reports with id 0x07.
fn razer_feature_report_id(pid: u16) -> u8 {
    match pid {
        PID_LEVIATHAN_V2X => 0x07,
        _ => 0x00,
    }
}

const EQ_BAND_LABELS: [&str; 10] = [
    "31 Hz", "63 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz", "16 kHz",
];

// Single persistent HidApi instance protected by a global Mutex
static HID_API: OnceLock<Mutex<Result<HidApi, String>>> = OnceLock::new();
// Keep the Leviathan lighting handle open. Reopening it for every Reactive
// frame is what made HidD_SetFeature stall with a semaphore timeout.
static LEVIATHAN_HID: OnceLock<Mutex<Option<HidDevice>>> = OnceLock::new();

fn hid_api() -> &'static Mutex<Result<HidApi, String>> {
    HID_API.get_or_init(|| Mutex::new(HidApi::new().map_err(|e| format!("HID init error: {e}"))))
}

fn leviathan_hid() -> &'static Mutex<Option<HidDevice>> {
    LEVIATHAN_HID.get_or_init(|| Mutex::new(None))
}

fn close_leviathan_hid() {
    if let Ok(mut slot) = leviathan_hid().lock() {
        *slot = None;
    }
}

fn hid_write_timed_out(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("0x00000079") || lower.contains("timeout") || lower.contains("semaphore")
}

fn find_leviathan_info(api: &HidApi) -> Option<hidapi::DeviceInfo> {
    api.device_list()
        .find(|d| {
            d.vendor_id() == RAZER_VID
                && d.product_id() == PID_LEVIATHAN_V2X
                && d.interface_number() == 0
        })
        .cloned()
}

fn ensure_leviathan_device(api: &mut HidApi, slot: &mut Option<HidDevice>) -> Result<(), String> {
    if slot.is_some() {
        return Ok(());
    }
    let mut info = find_leviathan_info(api);
    if info.is_none() {
        let _ = api.refresh_devices();
        info = find_leviathan_info(api);
    }
    let info = info.ok_or_else(|| "Device 1532:054A not found".to_string())?;
    let device = info
        .open_device(api)
        .map_err(|e| format!("Open failed (if 0): {e}"))?;
    *slot = Some(device);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Keyboard,
    Audio,
    Mic,
    Webcam,
    Chroma,
    Settings,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChromaTarget {
    All,
    BlackWidow,
    Leviathan,
    Kraken,
    BaseStationV2,
}

impl ChromaTarget {
    fn label(self) -> &'static str {
        match self {
            ChromaTarget::All => "All Connected RGB Devices",
            ChromaTarget::BlackWidow => "BlackWidow V3",
            ChromaTarget::Leviathan => "Leviathan V2 X",
            ChromaTarget::Kraken => "Kraken Ultimate",
            ChromaTarget::BaseStationV2 => "Base Station V2 Chroma",
        }
    }
}

const LOG_PANEL_MIN_HEIGHT: f32 = 96.0;
const LOG_PANEL_MAX_HEIGHT: f32 = 420.0;
const LOG_PANEL_DEFAULT_HEIGHT: f32 = 148.0;
const LOG_PANEL_COLLAPSED_HEIGHT: f32 = 80.0;

fn clamp_log_panel_height(height: f32) -> f32 {
    if height.is_finite() {
        height.clamp(LOG_PANEL_MIN_HEIGHT, LOG_PANEL_MAX_HEIGHT)
    } else {
        LOG_PANEL_DEFAULT_HEIGHT
    }
}

fn chroma_target_key(target: ChromaTarget) -> &'static str {
    match target {
        ChromaTarget::All => "all",
        ChromaTarget::BlackWidow => "blackwidow",
        ChromaTarget::Leviathan => "leviathan",
        ChromaTarget::Kraken => "kraken",
        ChromaTarget::BaseStationV2 => "base_station",
    }
}

fn parse_chroma_target(value: &str) -> ChromaTarget {
    match value {
        "blackwidow" => ChromaTarget::BlackWidow,
        "leviathan" => ChromaTarget::Leviathan,
        "kraken" => ChromaTarget::Kraken,
        "base_station" => ChromaTarget::BaseStationV2,
        _ => ChromaTarget::All,
    }
}

fn chroma_effect_label(e: ChromaEffect) -> &'static str {
    match e {
        ChromaEffect::Off => "Off",
        ChromaEffect::Static => "Static",
        ChromaEffect::Breathing => "Breathing",
        ChromaEffect::Spectrum => "Spectrum Cycle",
        ChromaEffect::Wave => "Wave",
        ChromaEffect::Reactive => "Reactive",
    }
}

fn polling_label(r: PollingRate) -> &'static str {
    match r {
        PollingRate::Hz125 => "125 Hz (8 ms)",
        PollingRate::Hz500 => "500 Hz (2 ms)",
        PollingRate::Hz1000 => "1000 Hz (1 ms)",
    }
}

fn on_off(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
    }
}

fn found_label(value: bool) -> &'static str {
    if value {
        "connected"
    } else {
        "not found"
    }
}

fn audio_endpoint_line(name: &str, state: &AudioEndpointState) -> String {
    if state.found {
        format!(
            "  {name}: found, {:.0}%, muted {}",
            state.volume_pct,
            if state.muted { "yes" } else { "no" }
        )
    } else {
        format!("  {name}: not found")
    }
}

fn windows_os_line() -> String {
    const KEY: windows::core::PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let mut product = read_hklm_string(KEY, w!("ProductName")).unwrap_or_else(|| "Windows".to_string());
    let build = read_hklm_string(KEY, w!("CurrentBuildNumber"))
        .or_else(|| read_hklm_string(KEY, w!("CurrentBuild")))
        .unwrap_or_default();
    let display = read_hklm_string(KEY, w!("DisplayVersion"))
        .or_else(|| read_hklm_string(KEY, w!("ReleaseId")));
    let ubr = read_hklm_dword(KEY, w!("UBR"));
    if build.parse::<u32>().unwrap_or(0) >= 22000 {
        product = product.replace("Windows 10", "Windows 11");
    }

    let mut parts = vec![product];
    if let Some(display) = display.filter(|value| !value.is_empty()) {
        parts.push(display);
    }
    if !build.is_empty() {
        parts.push(match ubr {
            Some(ubr) => format!("build {build}.{ubr}"),
            None => format!("build {build}"),
        });
    }
    format!("{} ({})", parts.join(", "), std::env::consts::ARCH)
}

fn razer_hid_lines() -> Vec<String> {
    match hid_api().lock() {
        Ok(mut guard) => match guard.as_mut() {
            Ok(api) => {
                let _ = api.refresh_devices();
                let mut lines = Vec::new();
                for device in api.device_list() {
                    if device.vendor_id() != RAZER_VID {
                        continue;
                    }
                    let product = device
                        .product_string()
                        .filter(|name| !name.is_empty())
                        .unwrap_or("unknown");
                    lines.push(format!(
                        "  {:04X}:{:04X} if {}  {}",
                        device.vendor_id(),
                        device.product_id(),
                        device.interface_number(),
                        product
                    ));
                }
                if lines.is_empty() {
                    vec!["  none".to_string()]
                } else {
                    lines
                }
            }
            Err(err) => vec![format!("  HID error: {err}")],
        },
        Err(_) => vec!["  HID lock error".to_string()],
    }
}

fn read_hklm_string(subkey: PCWSTR, name: PCWSTR) -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut kind = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        if RegQueryValueExW(hkey, name, None, Some(&mut kind), None, Some(&mut size)).is_err()
            || size < 2
            || kind != REG_SZ
        {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let words = ((size as usize) + 1) / 2;
        let mut buf = vec![0u16; words.max(1)];
        let mut byte_size = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut byte_size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok || kind != REG_SZ {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

fn read_hklm_dword(subkey: PCWSTR, name: PCWSTR) -> Option<u32> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut kind = REG_VALUE_TYPE::default();
        let mut data = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut kind),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok && kind == REG_DWORD {
            Some(data)
        } else {
            None
        }
    }
}

fn polling_byte(r: PollingRate) -> u8 {
    match r {
        PollingRate::Hz125 => 0x40,
        PollingRate::Hz500 => 0x10,
        PollingRate::Hz1000 => 0x08,
    }
}

fn eq_label(p: EqPreset) -> &'static str {
    match p {
        EqPreset::Flat => "Flat",
        EqPreset::Game => "Game",
        EqPreset::Movie => "Movie",
        EqPreset::Music => "Music",
        EqPreset::Custom => "Custom",
    }
}

fn selected_custom_preset_name(presets: &[EqCustomPreset], bands: [i8; 10]) -> String {
    presets
        .iter()
        .find(|preset| preset.bands == bands)
        .map(|preset| preset.name.clone())
        .unwrap_or_default()
}

fn eq_byte(p: EqPreset) -> u8 {
    match p {
        EqPreset::Flat => 0x00,
        EqPreset::Game => 0x01,
        EqPreset::Movie => 0x02,
        EqPreset::Music => 0x03,
        EqPreset::Custom => 0x06,
    }
}

fn custom_eq_args_from(bands: [i8; 10]) -> [u8; 11] {
    let mut args = [0u8; 11];
    for (i, &db) in bands.iter().enumerate() {
        args[1 + i] = config::eq_level(db);
    }
    args
}

/// Apply a tray equalizer choice even while the main window is hidden.
pub(crate) fn apply_tray_eq(preset: EqPreset) {
    let mut cfg = config::load_config();
    cfg.eq_preset = preset;
    config::save_config(&cfg);
    let _ = send_leviathan_command(0x07, 0x08, 0x02, &[0x01, eq_byte(preset)]);
    if preset == EqPreset::Custom {
        let _ = send_custom_eq(custom_eq_args_from(cfg.custom_eq_db));
    }
}

pub(crate) fn apply_tray_custom(name: &str) {
    let mut cfg = config::load_config();
    let Some(preset) = cfg
        .eq_custom_presets
        .iter()
        .find(|preset| preset.name == name)
        .cloned()
    else {
        return;
    };
    cfg.custom_eq_db = preset.bands;
    config::clamp_eq_bands(&mut cfg.custom_eq_db);
    cfg.eq_preset = EqPreset::Custom;
    config::save_config(&cfg);
    let _ = send_leviathan_command(0x07, 0x08, 0x02, &[0x01, eq_byte(EqPreset::Custom)]);
    let _ = send_custom_eq(custom_eq_args_from(cfg.custom_eq_db));
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct DeviceStatus {
    blackwidow: bool,
    leviathan: bool,
    kraken: bool,
    seiren_v3_mini: bool,
    kiyo_x: bool,
    base_station_v2: bool,
}

impl DeviceStatus {
    fn audio_any(self) -> bool {
        self.leviathan || self.kraken || self.base_station_v2
    }

    fn chroma_any(self) -> bool {
        self.blackwidow || self.leviathan || self.kraken || self.base_station_v2
    }

    fn any(self) -> bool {
        self.blackwidow || self.audio_any() || self.seiren_v3_mini || self.kiyo_x
    }
}

struct RazerControlApp {
    active_tab: Tab,
    status: DeviceStatus,
    log: Vec<String>,
    autostart: bool,
    theme: Theme,
    theme_watch: ThemeWatch,

    // BlackWidow V3 state
    game_mode: bool,
    disable_alt_tab: bool,
    disable_alt_f4: bool,
    polling_rate: PollingRate,

    // Leviathan V2 X state
    leviathan_audio: AudioEndpointState,
    eq_preset: EqPreset,
    custom_eq_db: [i8; 10],
    eq_link_nearby: bool,
    eq_custom_presets: Vec<EqCustomPreset>,
    new_eq_preset_name: String,
    eq_delete_name: Option<String>,
    eq_overwrite_name: Option<String>,
    soundbar_idle_mins: u16,
    soundbar_power_saving: bool,

    // Kraken Ultimate & Default Output state
    kraken_out_audio: AudioEndpointState,
    kraken_mic_audio: AudioEndpointState,
    base_station_audio: AudioEndpointState,
    default_playback_name: Option<String>,

    // Seiren V3 Mini state
    seiren_audio: AudioEndpointState,

    // Kiyo X state
    kiyo_x: KiyoXState,
    kiyo_presets: Vec<KiyoPreset>,
    new_kiyo_preset_name: String,

    chroma_enabled: bool,
    chroma_target: ChromaTarget,
    chroma_effect: ChromaEffect,
    chroma_color: [u8; 3],
    chroma_brightness: u8,
    chroma_wave_right: bool,
    leviathan_reactive: bool,
    last_reactive_frame: Instant,
    last_reactive_peak_log: Instant,

    close_to_tray: bool,
    preview_missing_devices: bool,
    theme_mode: String,
    color_mode: String,
    custom_accent: [u8; 3],
    backup_status: String,
    last_device_scan: Instant,
    kiyo_hid_present: bool,

    about_clone_ssh: bool,
    about_show_icons: bool,
    about_update_status: String,
    about_checking_update: bool,
    about_commit_sha: String,
    about_commit_full: String,
    about_commit_msg: String,
    about_push_date: String,
    about_fetch_started: bool,
    about_tx: Option<Sender<AboutEvent>>,
    about_rx: Option<Receiver<AboutEvent>>,
    logo_tex: Option<egui::TextureHandle>,
    github_tex: Option<egui::TextureHandle>,
    about_avatars: HashMap<String, egui::TextureHandle>,
    log_collapsed: bool,
    log_panel_height: f32,
    log_panel_dirty: bool,
}

enum AboutEvent {
    Repo {
        sha: String,
        message: String,
        date: String,
    },
    Avatar { login: String, bytes: Vec<u8> },
    Release(String),
}

impl Default for RazerControlApp {
    fn default() -> Self {
        let cfg = config::load_config();
        let theme = Theme::current();
        let mut app = Self {
            active_tab: Tab::Audio,
            status: DeviceStatus::default(),
            log: vec![if cfg.chroma_enabled {
                "Ready. Chroma RGB restored from the last session.".to_string()
            } else {
                "Ready. Chroma RGB is off.".to_string()
            }],
            autostart: config::is_autostart_enabled(),
            theme,
            theme_watch: ThemeWatch::new(theme),

            game_mode: cfg.game_mode,
            disable_alt_tab: cfg.disable_alt_tab,
            disable_alt_f4: cfg.disable_alt_f4,
            polling_rate: cfg.polling_rate,

            leviathan_audio: AudioEndpointState::default(),
            eq_preset: cfg.eq_preset,
            custom_eq_db: cfg.custom_eq_db,
            eq_link_nearby: cfg.eq_link_nearby,
            eq_custom_presets: cfg.eq_custom_presets.clone(),
            new_eq_preset_name: selected_custom_preset_name(&cfg.eq_custom_presets, cfg.custom_eq_db),
            eq_delete_name: None,
            eq_overwrite_name: None,
            soundbar_idle_mins: cfg.soundbar_idle_mins,
            soundbar_power_saving: cfg.soundbar_power_saving,

            kraken_out_audio: AudioEndpointState::default(),
            kraken_mic_audio: AudioEndpointState::default(),
            base_station_audio: AudioEndpointState::default(),
            default_playback_name: None,

            seiren_audio: AudioEndpointState::default(),

            kiyo_x: KiyoXState::default(),
            kiyo_presets: cfg.kiyo_presets,
            new_kiyo_preset_name: String::new(),

            chroma_enabled: cfg.chroma_enabled,
            chroma_target: parse_chroma_target(&cfg.chroma_target),
            chroma_effect: cfg.chroma_effect,
            chroma_color: cfg.chroma_color,
            chroma_brightness: cfg.chroma_brightness,
            chroma_wave_right: cfg.chroma_wave_right,
            leviathan_reactive: false,
            last_reactive_frame: Instant::now(),
            last_reactive_peak_log: Instant::now(),

            close_to_tray: cfg.close_to_tray,
            preview_missing_devices: cfg.preview_missing_devices,
            theme_mode: cfg.theme_mode,
            color_mode: cfg.color_mode,
            custom_accent: theme::parse_accent(&cfg.custom_accent),
            backup_status: String::new(),
            last_device_scan: Instant::now(),
            kiyo_hid_present: false,

            about_clone_ssh: false,
            about_show_icons: false,
            about_update_status: String::new(),
            about_checking_update: false,
            about_commit_sha: "abdc6b0".to_string(),
            about_commit_full: "abdc6b0459db404c3c327d7958fd17a1923ab61f".to_string(),
            about_commit_msg: "Initial commit: Razer Functional Control utility with MIT license"
                .to_string(),
            about_push_date: "Dec 23, 2026".to_string(),
            about_fetch_started: false,
            about_tx: None,
            about_rx: None,
            logo_tex: None,
            github_tex: None,
            about_avatars: HashMap::new(),
            log_collapsed: cfg.log_collapsed,
            log_panel_height: clamp_log_panel_height(cfg.log_panel_height),
            log_panel_dirty: false,
        };
        app.refresh_devices();
        app.apply_saved_settings();
        app.ensure_visible_tab();
        app
    }
}

fn build_razer_packet(report_id: u8, cmd_class: u8, cmd_id: u8, args: &[u8]) -> [u8; 91] {
    let mut buf = [0u8; 91];
    buf[0] = report_id;
    buf[1] = 0x00;
    buf[2] = TXID;
    buf[6] = args.len() as u8;
    buf[7] = cmd_class;
    buf[8] = cmd_id;

    for (i, &b) in args.iter().enumerate() {
        if 9 + i < 89 {
            buf[9 + i] = b;
        }
    }

    let mut crc: u8 = 0;
    for &b in &buf[3..=88] {
        crc ^= b;
    }
    buf[89] = crc;
    buf
}

fn poll_razer_response(
    device: &HidDevice,
    report_id: u8,
    last_err: &mut String,
    iface: i32,
) -> Option<[u8; 91]> {
    let mut resp = [0u8; 91];
    for _poll in 0..6 {
        thread::sleep(Duration::from_millis(45));
        resp = [0u8; 91];
        resp[0] = report_id;
        match device.get_feature_report(&mut resp) {
            Ok(_) => {
                if resp[1] != 0x01 && resp[1] != 0x00 {
                    return Some(resp);
                }
            }
            Err(e) => {
                *last_err = format!("Read failed (if {iface}): {e}");
                return None;
            }
        }
    }
    if resp[1] == 0x02 {
        Some(resp)
    } else {
        None
    }
}

struct EqJob {
    args: [u8; 11],
    reply: Option<Sender<Result<(), String>>>,
}

fn eq_errors() -> &'static Mutex<Vec<String>> {
    static ERRORS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    ERRORS.get_or_init(|| Mutex::new(Vec::new()))
}

fn eq_jobs() -> &'static Sender<EqJob> {
    static TX: OnceLock<Sender<EqJob>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<EqJob>();
        thread::spawn(move || eq_worker(rx));
        tx
    })
}

fn run_eq_job(job: EqJob) {
    let result = send_leviathan_command_wait(0x07, 0x08, 0x04, &job.args, false).map(|_| ());
    if let Some(reply) = job.reply {
        let _ = reply.send(result);
    } else if let Err(e) = result {
        if let Ok(mut errors) = eq_errors().lock() {
            errors.push(e);
        }
    }
}

fn eq_worker(rx: Receiver<EqJob>) {
    while let Ok(mut job) = rx.recv() {
        loop {
            match rx.try_recv() {
                Ok(next) if job.reply.is_none() && next.reply.is_none() => job = next,
                Ok(next) => {
                    run_eq_job(job);
                    job = next;
                }
                Err(_) => break,
            }
        }
        run_eq_job(job);
    }
}

fn queue_custom_eq(args: [u8; 11]) {
    let _ = eq_jobs().send(EqJob { args, reply: None });
}

fn send_custom_eq(args: [u8; 11]) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    eq_jobs()
        .send(EqJob {
            args,
            reply: Some(tx),
        })
        .map_err(|_| "Equalizer sender stopped".to_string())?;
    rx.recv()
        .map_err(|_| "Equalizer sender stopped".to_string())?
}

fn send_leviathan_command(
    report_id: u8,
    cmd_class: u8,
    cmd_id: u8,
    args: &[u8],
) -> Result<[u8; 91], String> {
    send_leviathan_command_wait(report_id, cmd_class, cmd_id, args, true)
}

fn send_leviathan_command_wait(
    report_id: u8,
    cmd_class: u8,
    cmd_id: u8,
    args: &[u8],
    wait_for_reply: bool,
) -> Result<[u8; 91], String> {
    let mut guard = hid_api()
        .lock()
        .map_err(|_| "HID lock poisoned".to_string())?;
    let api = guard.as_mut().map_err(|e| e.clone())?;
    let packet = build_razer_packet(report_id, cmd_class, cmd_id, args);
    let mut last_err = String::from("Write failed (if 0)");

    for attempt in 0..2 {
        let mut slot = leviathan_hid()
            .lock()
            .map_err(|_| "HID lock poisoned".to_string())?;
        if let Err(e) = ensure_leviathan_device(api, &mut slot) {
            last_err = e;
            *slot = None;
            if attempt == 0 {
                thread::sleep(Duration::from_millis(40));
                continue;
            }
            return Err(last_err);
        }
        let device = slot.as_ref().expect("Leviathan handle");
        match device.send_feature_report(&packet) {
            Ok(_) => {
                if !wait_for_reply {
                    return Ok([0u8; 91]);
                }
                if let Some(resp) = poll_razer_response(device, report_id, &mut last_err, 0) {
                    return Ok(resp);
                }
            }
            Err(e) => {
                last_err = format!("Write failed (if 0): {e}");
                *slot = None;
                if hid_write_timed_out(&last_err) && attempt == 0 {
                    thread::sleep(Duration::from_millis(40));
                    continue;
                }
                if attempt == 0 {
                    thread::sleep(Duration::from_millis(40));
                    continue;
                }
                return Err(last_err);
            }
        }
        thread::sleep(Duration::from_millis(60));
    }

    Err(last_err)
}

fn send_razer_command(
    pid: u16,
    preferred_interface: i32,
    report_id: u8,
    cmd_class: u8,
    cmd_id: u8,
    args: &[u8],
) -> Result<[u8; 91], String> {
    if pid == PID_LEVIATHAN_V2X {
        return send_leviathan_command(report_id, cmd_class, cmd_id, args);
    }

    let mut guard = hid_api()
        .lock()
        .map_err(|_| "HID lock poisoned".to_string())?;
    let api = guard.as_mut().map_err(|e| e.clone())?;

    let packet = build_razer_packet(report_id, cmd_class, cmd_id, args);

    let mut candidates: Vec<_> = api
        .device_list()
        .filter(|d| d.vendor_id() == RAZER_VID && d.product_id() == pid)
        .collect();

    if candidates.is_empty() {
        let _ = api.refresh_devices();
        candidates = api
            .device_list()
            .filter(|d| d.vendor_id() == RAZER_VID && d.product_id() == pid)
            .collect();
    }

    if candidates.is_empty() {
        return Err(format!("Device 1532:{pid:04X} not found"));
    }

    candidates.sort_by_key(|d| {
        if d.interface_number() == preferred_interface {
            0
        } else {
            1
        }
    });

    let mut last_err = String::from("No interface accepted feature report");
    for dev_info in candidates {
        match dev_info.open_device(api) {
            Ok(device) => {
                for _attempt in 0..3 {
                    let mut wrote = false;
                    for write_try in 0..3 {
                        match device.send_feature_report(&packet) {
                            Ok(_) => {
                                wrote = true;
                                break;
                            }
                            Err(e) => {
                                last_err = format!(
                                    "Write failed (if {}): {e}",
                                    dev_info.interface_number()
                                );
                                if write_try + 1 < 3 {
                                    thread::sleep(Duration::from_millis(40));
                                }
                            }
                        }
                    }
                    if !wrote {
                        break;
                    }

                    if let Some(resp) =
                        poll_razer_response(&device, report_id, &mut last_err, dev_info.interface_number())
                    {
                        return Ok(resp);
                    }
                    thread::sleep(Duration::from_millis(60));
                }
            }
            Err(e) => {
                last_err = format!("Open failed (if {}): {e}", dev_info.interface_number());
            }
        }
    }

    Err(last_err)
}

fn send_leviathan_frame(rgb: &[[u8; 3]; 14]) -> Result<(), String> {
    let mut guard = hid_api()
        .lock()
        .map_err(|_| "HID lock poisoned".to_string())?;
    let api = guard.as_mut().map_err(|e| e.clone())?;
    let packet = {
        let mut args = Vec::with_capacity(5 + 14 * 3);
        args.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x0D]);
        for color in rgb {
            args.extend_from_slice(color);
        }
        build_razer_packet(0x07, 0x0F, 0x03, &args)
    };

    let mut slot = leviathan_hid()
        .lock()
        .map_err(|_| "HID lock poisoned".to_string())?;
    ensure_leviathan_device(api, &mut slot)?;
    let device = slot.as_ref().expect("Leviathan handle");
    match device.send_feature_report(&packet) {
        Ok(_) => Ok(()),
        Err(e) => {
            let err = format!("Write failed (if 0): {e}");
            *slot = None;
            Err(err)
        }
    }
}

fn format_status_byte(status: u8) -> &'static str {
    match status {
        0x00 => "NEW/NO_REPLY",
        0x01 => "BUSY",
        0x02 => "OK",
        0x03 => "FAILURE",
        0x04 => "TIMEOUT",
        0x05 => "NOT_SUPPORTED",
        _ => "UNKNOWN",
    }
}

impl RazerControlApp {
    fn save_cfg(&self) {
        let cfg = AppConfig {
            game_mode: self.game_mode,
            disable_alt_tab: self.disable_alt_tab,
            disable_alt_f4: self.disable_alt_f4,
            polling_rate: self.polling_rate,
            eq_preset: self.eq_preset,
            custom_eq_db: self.custom_eq_db,
            eq_link_nearby: self.eq_link_nearby,
            eq_custom_presets: self.eq_custom_presets.clone(),
            soundbar_idle_mins: self.soundbar_idle_mins,
            soundbar_power_saving: self.soundbar_power_saving,
            kiyo_presets: self.kiyo_presets.clone(),
            chroma_enabled: self.chroma_enabled,
            chroma_target: chroma_target_key(self.chroma_target).to_string(),
            chroma_effect: self.chroma_effect,
            chroma_color: self.chroma_color,
            chroma_brightness: self.chroma_brightness,
            chroma_wave_right: self.chroma_wave_right,
            close_to_tray: self.close_to_tray,
            preview_missing_devices: self.preview_missing_devices,
            theme_mode: self.theme_mode.clone(),
            color_mode: self.color_mode.clone(),
            custom_accent: theme::accent_hex(self.custom_accent),
            log_collapsed: self.log_collapsed,
            log_panel_height: self.log_panel_height,
        };
        config::save_config(&cfg);
    }

    fn apply_saved_settings(&mut self) {
        game_mode_hook::sync_hook(self.game_mode, self.disable_alt_tab, self.disable_alt_f4);

        if self.status.blackwidow {
            let state = if self.game_mode { 0x01 } else { 0x00 };
            self.exec_cmd(
                "Startup BlackWidow Game Mode",
                PID_BLACKWIDOW_V3,
                0,
                0x00,
                0x03,
                0x00,
                &[0x01, 0x08, state],
            );
            let pb = polling_byte(self.polling_rate);
            self.exec_cmd(
                &format!("Startup BlackWidow Polling {}", polling_label(self.polling_rate)),
                PID_BLACKWIDOW_V3,
                0,
                0x00,
                0x00,
                0x05,
                &[pb],
            );
        }

        if self.status.leviathan {
            let eq = eq_byte(self.eq_preset);
            self.exec_cmd(
                &format!("Startup Leviathan EQ {}", eq_label(self.eq_preset)),
                PID_LEVIATHAN_V2X,
                0,
                0x07,
                0x08,
                0x02,
                &[0x01, eq],
            );
            if self.eq_preset == EqPreset::Custom {
                let mut args = [0u8; 11];
                args[0] = 0x00;
                for (i, &db) in self.custom_eq_db.iter().enumerate() {
                    args[1 + i] = config::eq_level(db);
                }
                self.exec_cmd(
                    "Startup Leviathan Custom EQ",
                    PID_LEVIATHAN_V2X,
                    0,
                    0x07,
                    0x08,
                    0x04,
                    &args,
                );
            }
            let secs = self.soundbar_idle_mins * 60;
            self.exec_cmd(
                &format!("Startup Leviathan Idle {}m", self.soundbar_idle_mins),
                PID_LEVIATHAN_V2X,
                0,
                0x07,
                0x07,
                0x03,
                &[(secs >> 8) as u8, (secs & 0xFF) as u8],
            );
            let ps = if self.soundbar_power_saving { 0x01 } else { 0x00 };
            self.exec_cmd(
                "Startup Leviathan Power Saving",
                PID_LEVIATHAN_V2X,
                0,
                0x07,
                0x07,
                0x08,
                &[0x00, ps],
            );
        }

        if self.chroma_enabled {
            self.apply_current_chroma();
        }
    }

    fn add_log(&mut self, msg: String) {
        self.log.push(msg);
        if self.log.len() > 80 {
            self.log.remove(0);
        }
    }

    fn refresh_audio_endpoints(&mut self) {
        win_audio::invalidate_endpoint_cache();
        if let Ok(st) = win_audio::get_endpoint_state("Leviathan V2 X", AudioFlow::Render) {
            self.leviathan_audio = st;
        }
        if let Ok(st) = win_audio::get_endpoint_state("Kraken Ultimate", AudioFlow::Render) {
            self.kraken_out_audio = st;
        }
        if let Ok(st) = win_audio::get_endpoint_state("Kraken Ultimate", AudioFlow::Capture) {
            self.kraken_mic_audio = st;
        }
        if let Ok(st) = win_audio::get_endpoint_state("Seiren V3 Mini", AudioFlow::Capture) {
            self.seiren_audio = st;
        }
        if let Ok(st) = win_audio::get_endpoint_state("Base Station V2", AudioFlow::Render) {
            self.base_station_audio = st;
        }
        self.default_playback_name = win_audio::get_default_playback_name();
    }

    fn refresh_camera(&mut self) {
        self.load_camera(false);
    }

    fn rescan_camera(&mut self) {
        self.load_camera(true);
    }

    fn load_camera(&mut self, force: bool) {
        if force {
            win_camera::invalidate_kiyo_x_cache();
        }
        match win_camera::query_kiyo_x() {
            Ok(st) => self.kiyo_x = st,
            Err(e) => self.add_log(format!("Kiyo X query error: {e}")),
        }
        self.sync_preview_camera();
    }

    fn preview_active(&self) -> bool {
        cfg!(debug_assertions) && self.preview_missing_devices
    }

    fn sync_preview_camera(&mut self) {
        if self.kiyo_x.found {
            return;
        }
        if self.preview_active() {
            if self.kiyo_x.props.is_empty() {
                self.kiyo_x.device_name = "Razer Kiyo X".to_string();
                self.kiyo_x.props = win_camera::preview_kiyo_x_props();
            }
        } else {
            self.kiyo_x = KiyoXState::default();
        }
    }

    fn show_missing(&self, connected: bool) -> bool {
        connected || self.preview_active()
    }

    fn tab_visible(&self, tab: Tab) -> bool {
        match tab {
            Tab::Keyboard => self.show_missing(self.status.blackwidow),
            Tab::Audio => self.show_missing(self.status.audio_any()),
            Tab::Mic => self.show_missing(self.status.seiren_v3_mini),
            Tab::Webcam => self.show_missing(self.status.kiyo_x),
            Tab::Chroma => self.show_missing(self.status.chroma_any()),
            Tab::Settings | Tab::About => true,
        }
    }

    fn page_subtitle_text(&self) -> String {
        if self.active_tab != Tab::Audio {
            return page_subtitle(self.active_tab).to_string();
        }
        let mut names = Vec::new();
        if self.show_missing(self.status.leviathan) {
            names.push("Leviathan V2 X");
        }
        if self.show_missing(self.status.kraken) {
            names.push("Kraken Ultimate");
        }
        if self.show_missing(self.status.base_station_v2) {
            names.push("Base Station V2");
        }
        names.push("Windows output");
        names.join(", ")
    }

    fn first_visible_tab(&self) -> Tab {
        for tab in [
            Tab::Audio,
            Tab::Keyboard,
            Tab::Mic,
            Tab::Webcam,
            Tab::Chroma,
        ] {
            if self.tab_visible(tab) {
                return tab;
            }
        }
        Tab::Settings
    }

    fn chroma_target_visible(&self, target: ChromaTarget) -> bool {
        match target {
            ChromaTarget::All => self.show_missing(self.status.chroma_any()),
            ChromaTarget::BlackWidow => self.show_missing(self.status.blackwidow),
            ChromaTarget::Leviathan => self.show_missing(self.status.leviathan),
            ChromaTarget::Kraken => self.show_missing(self.status.kraken),
            ChromaTarget::BaseStationV2 => self.show_missing(self.status.base_station_v2),
        }
    }

    fn ensure_visible_tab(&mut self) {
        if !self.tab_visible(self.active_tab) {
            self.active_tab = self.first_visible_tab();
        }
    }

    fn scan_devices(&mut self, log: bool) {
        let mut s = DeviceStatus::default();
        let previous = self.status;

        match hid_api().lock() {
            Ok(mut guard) => match guard.as_mut() {
                Ok(api) => {
                    let _ = api.refresh_devices();
                    for d in api.device_list() {
                        if d.vendor_id() == RAZER_VID {
                            match d.product_id() {
                                PID_BLACKWIDOW_V3 => s.blackwidow = true,
                                PID_LEVIATHAN_V2X => s.leviathan = true,
                                PID_KRAKEN_ULTIMATE => s.kraken = true,
                                PID_SEIREN_V3_MINI => s.seiren_v3_mini = true,
                                PID_KIYO_X => s.kiyo_x = true,
                                PID_BASE_STATION_V2 => s.base_station_v2 = true,
                                _ => {}
                            }
                        }
                    }
                }
                Err(e) => {
                    if log {
                        self.add_log(format!("USB scan error: {e}"));
                    }
                }
            },
            Err(_) => {
                if log {
                    self.add_log("HID lock error.".to_string());
                }
            }
        }

        self.refresh_audio_endpoints();
        // DirectShow BindToObject can stall the window, so only reopen the camera
        // when the user asks for a scan or the USB camera appears or disappears.
        let kiyo_hid = s.kiyo_x;
        if log || kiyo_hid != self.kiyo_hid_present {
            self.rescan_camera();
        }
        self.kiyo_hid_present = kiyo_hid;

        if self.leviathan_audio.found {
            s.leviathan = true;
        }
        if self.kraken_out_audio.found || self.kraken_mic_audio.found {
            s.kraken = true;
        }
        if self.seiren_audio.found {
            s.seiren_v3_mini = true;
        }
        if self.kiyo_x.found {
            s.kiyo_x = true;
        }

        if !s.leviathan {
            close_leviathan_hid();
        }
        self.status = s;
        self.sync_preview_camera();
        self.last_device_scan = Instant::now();
        self.ensure_visible_tab();
        if log {
            self.add_log("Scanned USB, Audio, and UVC Camera devices.".to_string());
        } else if previous != s {
            self.add_log("Device list changed.".to_string());
            if (s.blackwidow && !previous.blackwidow) || (s.leviathan && !previous.leviathan) {
                self.apply_saved_settings();
            }
        }
    }

    fn refresh_devices(&mut self) {
        self.scan_devices(true);
    }

    fn handle_tray_commands(&mut self) {
        for command in tray::take_commands() {
            match command {
                tray::TrayCommand::RefreshDevices => self.refresh_devices(),
                tray::TrayCommand::SetEq(preset) => {
                    if self.eq_preset != preset {
                        self.eq_preset = preset;
                        self.apply_eq_preset();
                        if self.eq_preset == EqPreset::Custom {
                            self.apply_custom_eq();
                        }
                        self.save_cfg();
                    }
                }
                tray::TrayCommand::LoadCustom(name) => {
                    self.load_custom_eq_preset(&name);
                }
            }
        }
    }

    fn modal_default_pressed(ctx: &egui::Context, id: &'static str) -> bool {
        let key = egui::Id::new(id);
        let ready = ctx.data(|data| data.get_temp::<bool>(key)).unwrap_or(false);
        if !ready {
            ctx.data_mut(|data| data.insert_temp(key, true));
            return false;
        }
        ctx.input(|input| input.key_pressed(egui::Key::Enter))
    }

    fn modal_default_reset(ctx: &egui::Context, id: &'static str) {
        ctx.data_mut(|data| data.remove::<bool>(egui::Id::new(id)));
    }

    fn show_eq_delete_confirm(&mut self, ctx: &egui::Context) {
        let Some(name) = self.eq_delete_name.clone() else {
            return;
        };
        let theme = self.theme;
        let mut open = true;
        let mut cancel = false;
        let mut confirm = false;
        egui::Window::new("Delete preset")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.add(egui::Label::new(format!("Delete the custom preset \"{name}\"?")).wrap());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if secondary_button(
                        ui,
                        theme,
                        ICON_CLOSE,
                        "Cancel",
                        "Keep this custom equalizer preset.",
                    )
                    .clicked()
                    {
                        cancel = true;
                    }
                    if primary_button(
                        ui,
                        theme,
                        ICON_DELETE,
                        "Delete",
                        "Delete this custom equalizer preset.",
                    )
                    .clicked()
                        || Self::modal_default_pressed(ui.ctx(), "eq_delete_enter")
                    {
                        confirm = true;
                    }
                });
            });
        if cancel || !open || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.eq_delete_name = None;
            Self::modal_default_reset(ctx, "eq_delete_enter");
        } else if confirm {
            Self::modal_default_reset(ctx, "eq_delete_enter");
            if let Some(i) = self
                .eq_custom_presets
                .iter()
                .position(|preset| preset.name == name)
            {
                let removed = self.eq_custom_presets.remove(i);
                self.save_cfg();
                self.add_log(format!("Deleted custom EQ preset '{}'.", removed.name));
                if self.new_eq_preset_name.trim() == removed.name {
                    self.new_eq_preset_name.clear();
                }
            }
            self.eq_delete_name = None;
        }
    }

    fn show_eq_overwrite_confirm(&mut self, ctx: &egui::Context) {
        let Some(name) = self.eq_overwrite_name.clone() else {
            return;
        };
        let theme = self.theme;
        let mut open = true;
        let mut cancel = false;
        let mut confirm = false;
        egui::Window::new("Overwrite preset")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.add(egui::Label::new(format!("Overwrite the custom preset \"{name}\"?")).wrap());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if secondary_button(
                        ui,
                        theme,
                        ICON_CLOSE,
                        "Cancel",
                        "Keep the saved custom equalizer preset.",
                    )
                    .clicked()
                    {
                        cancel = true;
                    }
                    if primary_button(
                        ui,
                        theme,
                        ICON_SAVE,
                        "Overwrite",
                        "Replace this custom equalizer preset with the current bands.",
                    )
                    .clicked()
                        || Self::modal_default_pressed(ui.ctx(), "eq_overwrite_enter")
                    {
                        confirm = true;
                    }
                });
            });
        if cancel || !open || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.eq_overwrite_name = None;
            Self::modal_default_reset(ctx, "eq_overwrite_enter");
        } else if confirm {
            self.write_custom_eq_preset(&name);
            self.new_eq_preset_name = name;
            self.eq_overwrite_name = None;
            Self::modal_default_reset(ctx, "eq_overwrite_enter");
        }
    }

    fn load_custom_eq_preset(&mut self, name: &str) {
        let Some(preset) = self
            .eq_custom_presets
            .iter()
            .find(|preset| preset.name == name)
            .cloned()
        else {
            return;
        };
        for (band, saved) in self.custom_eq_db.iter_mut().zip(preset.bands) {
            *band = config::clamp_eq_db(saved);
        }
        self.eq_preset = EqPreset::Custom;
        self.new_eq_preset_name = preset.name.clone();
        self.apply_eq_preset();
        self.apply_custom_eq();
        self.save_cfg();
        self.add_log(format!("Loaded custom EQ preset '{}'.", preset.name));
    }

    fn request_save_custom_eq_preset(&mut self) {
        let name = self.new_eq_preset_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        if self
            .eq_custom_presets
            .iter()
            .any(|preset| preset.name == name)
        {
            self.eq_overwrite_name = Some(name);
        } else {
            self.write_custom_eq_preset(&name);
        }
    }

    fn write_custom_eq_preset(&mut self, name: &str) {
        let bands = self.custom_eq_db;
        if let Some(existing) = self
            .eq_custom_presets
            .iter_mut()
            .find(|preset| preset.name == name)
        {
            existing.bands = bands;
        } else {
            self.eq_custom_presets.push(EqCustomPreset {
                name: name.to_string(),
                bands,
            });
        }
        self.save_cfg();
        self.add_log(format!("Saved custom EQ preset '{name}'."));
    }

    fn exec_cmd(
        &mut self,
        label: &str,
        pid: u16,
        preferred_if: i32,
        report_id: u8,
        cmd_class: u8,
        cmd_id: u8,
        args: &[u8],
    ) -> Option<[u8; 91]> {
        match send_razer_command(pid, preferred_if, report_id, cmd_class, cmd_id, args) {
            Ok(resp) => {
                let st = format_status_byte(resp[1]);
                self.add_log(format!("{label} -> {st} (0x{:02X})", resp[1]));
                Some(resp)
            }
            Err(e) => {
                self.add_log(format!("{label} -> ERR: {e}"));
                None
            }
        }
    }

    fn launch_cmd(&mut self, program: &str, args: &[&str], label: &str) {
        match Command::new(program).args(args).spawn() {
            Ok(_) => self.add_log(format!("Opened {label}")),
            Err(e) => self.add_log(format!("Failed to open {label}: {e}")),
        }
    }

    fn open_windows_uri(&mut self, uri: &str, label: &str) {
        self.launch_cmd("cmd", &["/C", "start", "", uri], label);
    }

    fn apply_polling_rate(&mut self) {
        if self.status.blackwidow {
            let b = polling_byte(self.polling_rate);
            self.exec_cmd(
                &format!("BlackWidow Polling {}", polling_label(self.polling_rate)),
                PID_BLACKWIDOW_V3,
                0,
                0x00,
                0x00,
                0x05,
                &[b],
            );
        }
        self.save_cfg();
    }

    fn apply_eq_preset(&mut self) {
        let p = eq_byte(self.eq_preset);
        self.exec_cmd(
            &format!("Leviathan EQ {}", eq_label(self.eq_preset)),
            PID_LEVIATHAN_V2X,
            0,
            0x07,
            0x08,
            0x02,
            &[0x01, p],
        );
    }

    fn custom_eq_args(&self) -> [u8; 11] {
        let mut args = [0u8; 11];
        args[0] = 0x00;
        for (i, &db) in self.custom_eq_db.iter().enumerate() {
            args[1 + i] = config::eq_level(db);
        }
        args
    }

    fn apply_custom_eq_live(&mut self) {
        queue_custom_eq(self.custom_eq_args());
    }

    fn apply_custom_eq(&mut self) {
        match send_custom_eq(self.custom_eq_args()) {
            Ok(()) => self.add_log("Leviathan Custom 10-Band EQ -> OK".to_string()),
            Err(e) => self.add_log(format!("Leviathan Custom 10-Band EQ -> ERR: {e}")),
        }
    }

    fn take_eq_errors(&mut self) {
        let Ok(mut errors) = eq_errors().lock() else {
            return;
        };
        for err in errors.drain(..) {
            self.add_log(format!("Leviathan Custom 10-Band EQ -> ERR: {err}"));
        }
    }

    fn apply_soundbar_power(&mut self) {
        let secs = self.soundbar_idle_mins * 60;
        self.exec_cmd(
            &format!("Leviathan Idle {}m", self.soundbar_idle_mins),
            PID_LEVIATHAN_V2X,
            0,
            0x07,
            0x07,
            0x03,
            &[(secs >> 8) as u8, (secs & 0xFF) as u8],
        );
        let ps = if self.soundbar_power_saving { 0x01 } else { 0x00 };
        self.exec_cmd(
            "Leviathan Power Saving",
            PID_LEVIATHAN_V2X,
            0,
            0x07,
            0x07,
            0x08,
            &[0x00, ps],
        );
        self.save_cfg();
    }

    fn ui_audio_controls(
        &mut self,
        ui: &mut egui::Ui,
        device_match: &str,
        flow: AudioFlow,
        label: &str,
        state: &mut AudioEndpointState,
    ) {
        if !state.found {
            if self.preview_active() {
                let mut preview = AudioEndpointState {
                    found: true,
                    volume_pct: 50.0,
                    muted: false,
                };
                ui.add_enabled_ui(false, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        icon(ui, ICON_VOLUME_UP, 16.0, self.theme.muted);
                        ui.label(
                            egui::RichText::new(label)
                                .size(13.0)
                                .color(self.theme.muted),
                        );
                        let _ = slider(
                            ui,
                            self.theme,
                            &mut preview.volume_pct,
                            0.0..=100.0,
                            180.0,
                            &format!("{label} is not connected. This is a preview."),
                        );
                        ui.label(
                            egui::RichText::new(format!("{:.0}%", preview.volume_pct))
                                .size(13.0)
                                .color(self.theme.text),
                        );
                        let _ = check_item(
                            ui,
                            self.theme,
                            &mut preview.muted,
                            ICON_VOLUME_OFF,
                            "Mute",
                            "Mute stays inactive while this device is not connected.",
                        );
                    });
                });
                note(
                    ui,
                    self.theme,
                    "Not connected. These controls are a preview and do not change audio.",
                );
            } else {
                ui.label(format!(
                    "{label}: Windows audio endpoint not currently active."
                ));
            }
            return;
        }

        ui.horizontal_wrapped(|ui| {
            icon(
                ui,
                if state.muted {
                    ICON_VOLUME_OFF
                } else {
                    ICON_VOLUME_UP
                },
                16.0,
                self.theme.muted,
            );
            ui.label(egui::RichText::new(label).size(13.0).color(self.theme.muted));
            let vol_resp = slider(
                ui,
                self.theme,
                &mut state.volume_pct,
                0.0..=100.0,
                180.0,
                &format!("Set {label} for this device."),
            );
            ui.label(
                egui::RichText::new(format!("{:.0}%", state.volume_pct))
                    .size(13.0)
                    .color(self.theme.text),
            );
            if vol_resp.changed() {
                if let Err(e) = win_audio::set_endpoint_volume(device_match, flow, state.volume_pct)
                {
                    self.add_log(format!("{label} volume error: {e}"));
                }
            }

            if check_item(
                ui,
                self.theme,
                &mut state.muted,
                ICON_VOLUME_OFF,
                "Mute",
                "Mute or unmute this Windows audio endpoint.",
            ) {
                match win_audio::set_endpoint_mute(device_match, flow, state.muted) {
                    Ok(_) => self.add_log(format!(
                        "{label} {}",
                        if state.muted { "Muted" } else { "Unmuted" }
                    )),
                    Err(e) => self.add_log(format!("{label} mute error: {e}")),
                }
            }
        });
    }
}

impl eframe::App for RazerControlApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            tray::hide_window_to_tray();
        }
        if self.close_to_tray && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            tray::hide_window_to_tray();
        }

        self.theme_watch.poll(ctx, &mut self.theme);
        self.poll_about_fetch(ctx);
        self.take_eq_errors();
        self.handle_tray_commands();
        self.show_eq_delete_confirm(ctx);
        self.show_eq_overwrite_confirm(ctx);
        if self.last_device_scan.elapsed() >= Duration::from_secs(2) {
            self.scan_devices(false);
        }
        if self.leviathan_reactive {
            self.tick_leviathan_reactive();
            ctx.request_repaint_after(Duration::from_millis(50));
        } else {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        let theme = self.theme;
        self.ensure_logo_texture(ctx);
        let logo = self.logo_tex.clone();

        egui::SidePanel::left("sidebar")
            .exact_width(232.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::none()
                    .fill(theme.bg)
                    .inner_margin(egui::Margin::symmetric(8.0, 12.0)),
            )
            .show(ctx, |ui| {
                let sidebar_rect = ui.max_rect();
                ui.painter().vline(
                    sidebar_rect.right() + 8.0,
                    sidebar_rect.y_range(),
                    egui::Stroke::new(1.0_f32, theme.border),
                );
                ui.horizontal(|ui| {
                    if let Some(logo) = logo.as_ref() {
                        brand_mark(ui, logo, 32.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("RazerControl")
                                .font(egui::FontId::new(16.0, egui::FontFamily::Name("Bold".into())))
                                .color(theme.text),
                        );
                        ui.label(
                            egui::RichText::new("Functional controls")
                                .size(11.0)
                                .color(theme.muted),
                        );
                    });
                });

                ui.add_space(12.0);
                let nav_count = [
                    Tab::Audio,
                    Tab::Keyboard,
                    Tab::Mic,
                    Tab::Webcam,
                    Tab::Chroma,
                ]
                .into_iter()
                .filter(|tab| self.tab_visible(*tab))
                .count()
                    + 2;
                let status_count = [
                    self.show_missing(self.status.blackwidow),
                    self.status.leviathan,
                    self.show_missing(self.status.kraken),
                    self.show_missing(self.status.seiren_v3_mini),
                    self.show_missing(self.status.kiyo_x),
                    self.show_missing(self.status.base_station_v2),
                    !self.status.any() && !self.preview_active(),
                ]
                .into_iter()
                .filter(|shown| *shown)
                .count()
                .max(1);
                let needed_height =
                    8.0 + nav_count as f32 * 40.0 + 36.0 + status_count as f32 * 24.0;
                if ui.available_height() < needed_height {
                    egui::ScrollArea::vertical()
                        .id_salt("sidebar_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.draw_sidebar_nav(ui, theme);
                            ui.add_space(12.0);
                            ui.painter().hline(
                                ui.max_rect().x_range(),
                                ui.cursor().top(),
                                egui::Stroke::new(1.0_f32, theme.border),
                            );
                            ui.add_space(12.0);
                            self.draw_sidebar_status(ui, theme);
                        });
                } else {
                    self.draw_sidebar_nav(ui, theme);
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        ui.add_space(4.0);
                        self.draw_sidebar_status_bottom_up(ui, theme);
                        ui.add_space(12.0);
                        let footer_top = ui.cursor().top();
                        ui.painter().hline(
                            ui.max_rect().x_range(),
                            footer_top,
                            egui::Stroke::new(1.0_f32, theme.border),
                        );
                    });
                }
            });

        let log_was_collapsed = self.log_collapsed;
        let log_panel_id = if self.log_collapsed {
            "log_panel_collapsed"
        } else {
            "log_panel"
        };
        let mut log_panel = egui::TopBottomPanel::bottom(log_panel_id)
            .show_separator_line(!self.log_collapsed)
            .frame(
                egui::Frame::none()
                    .fill(theme.bg)
                    .inner_margin(egui::Margin::symmetric(20.0, 8.0)),
            );
        log_panel = if self.log_collapsed {
            log_panel
                .resizable(false)
                .exact_height(LOG_PANEL_COLLAPSED_HEIGHT)
        } else {
            log_panel
                .resizable(true)
                .default_height(self.log_panel_height)
                .min_height(LOG_PANEL_MIN_HEIGHT)
                .max_height(LOG_PANEL_MAX_HEIGHT)
        };
        let log_inner = log_panel.show(ctx, |ui| {
            let status_str = if self.chroma_enabled {
                "Chroma Enabled"
            } else {
                "Chroma Disabled"
            };
            ui.set_min_size(ui.available_size());
            log_frame(theme).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                let header_top = ui.cursor().top();
                ui.horizontal(|ui| {
                    ui.style_mut().interaction.selectable_labels = false;
                    let glyph = if self.log_collapsed {
                        ICON_EXPAND_LESS
                    } else {
                        ICON_EXPAND_MORE
                    };
                    icon(ui, glyph, 16.0, theme.muted);
                    ui.label(
                        egui::RichText::new(format!("HID and device log ({status_str})"))
                            .size(12.0)
                            .color(theme.muted),
                    );
                });
                let header_rect = egui::Rect::from_min_max(
                    egui::pos2(ui.max_rect().left(), header_top),
                    egui::pos2(ui.max_rect().right(), ui.cursor().top()),
                );
                let header = ui
                    .interact(
                        header_rect,
                        ui.id().with("log_header"),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if self.log_collapsed {
                        "Expand the device log."
                    } else {
                        "Collapse the device log."
                    });
                if header.clicked() {
                    self.log_collapsed = !self.log_collapsed;
                    self.save_cfg();
                }
                if !self.log_collapsed {
                    ui.add_space(6.0);
                    let log_height = ui.available_height().max(24.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .max_height(log_height)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            for line in &self.log {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(line)
                                            .monospace()
                                            .size(12.0)
                                            .color(theme.muted),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                }
            });
        });
        if !log_was_collapsed {
            let height = clamp_log_panel_height(log_inner.response.rect.height());
            if (height - self.log_panel_height).abs() > 0.5 {
                self.log_panel_height = height;
                self.log_panel_dirty = true;
            }
        }
        if self.log_panel_dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.log_panel_dirty = false;
            self.save_cfg();
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme.bg)
                    .inner_margin(egui::Margin {
                        left: 28.0,
                        right: 28.0,
                        top: 20.0,
                        bottom: 16.0,
                    }),
            )
            .show(ctx, |ui| {
                let header_narrow = ui.available_width() < 560.0;
                let show_page_action = self.active_tab != Tab::Settings;
                if header_narrow {
                    page_header(
                        ui,
                        theme,
                        page_icon(self.active_tab),
                        page_title(self.active_tab),
                        &self.page_subtitle_text(),
                    );
                    if show_page_action {
                        ui.add_space(8.0);
                        self.draw_page_action(ui, ctx, theme);
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if show_page_action {
                                self.draw_page_action(ui, ctx, theme);
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.vertical(|ui| {
                                    page_header(
                                        ui,
                                        theme,
                                        page_icon(self.active_tab),
                                        page_title(self.active_tab),
                                        &self.page_subtitle_text(),
                                    );
                                });
                            });
                        });
                    });
                }
                ui.add_space(16.0);
                egui::ScrollArea::vertical()
                    .id_salt("page_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width());
                        match self.active_tab {
                            Tab::Keyboard => self.ui_keyboard(ui),
                            Tab::Audio => self.ui_audio(ui),
                            Tab::Mic => self.ui_mic(ui),
                            Tab::Webcam => self.ui_webcam(ui),
                            Tab::Chroma => self.ui_chroma(ui),
                            Tab::Settings => self.ui_settings(ui, ctx),
                            Tab::About => self.ui_about(ui, ctx),
                        }
                    });
            });

        theme.apply_titlebar();
    }
}

impl RazerControlApp {
    fn draw_page_action(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, theme: Theme) {
        if self.active_tab == Tab::About {
            if secondary_button(
                ui,
                theme,
                ICON_CONTENT_COPY,
                "Copy System Info",
                "Copy the version, Windows build, devices, settings, and recent log for a bug report.",
            )
            .clicked()
            {
                ctx.copy_text(self.system_info_text());
                self.add_log("Copied system info.".to_string());
            }
        } else if secondary_button(
            ui,
            theme,
            ICON_REFRESH,
            "Refresh Devices",
            "Scan USB, audio, and camera devices again.",
        )
        .clicked()
        {
            self.refresh_devices();
        }
    }

    fn draw_sidebar_nav(&mut self, ui: &mut egui::Ui, theme: Theme) {
        let prev_tab = self.active_tab;
        ui.spacing_mut().item_spacing.y = 4.0;
        if self.tab_visible(Tab::Audio)
            && nav_item(
                ui,
                theme,
                self.active_tab == Tab::Audio,
                ICON_SPEAKER,
                "Audio",
                "Open speaker, headset, and Windows output controls.",
            )
        {
            self.active_tab = Tab::Audio;
        }
        if self.tab_visible(Tab::Keyboard)
            && nav_item(
                ui,
                theme,
                self.active_tab == Tab::Keyboard,
                ICON_KEYBOARD,
                "BlackWidow V3",
                "Open BlackWidow V3 game mode and polling controls.",
            )
        {
            self.active_tab = Tab::Keyboard;
        }
        if self.tab_visible(Tab::Mic)
            && nav_item(
                ui,
                theme,
                self.active_tab == Tab::Mic,
                ICON_MIC,
                "Seiren V3 Mini",
                "Open Seiren V3 Mini gain and mute controls.",
            )
        {
            self.active_tab = Tab::Mic;
        }
        if self.tab_visible(Tab::Webcam)
            && nav_item(
                ui,
                theme,
                self.active_tab == Tab::Webcam,
                ICON_VIDEOCAM,
                "Kiyo X",
                "Open Kiyo X camera controls and saved profiles.",
            )
        {
            self.active_tab = Tab::Webcam;
        }
        if self.tab_visible(Tab::Chroma)
            && nav_item(
                ui,
                theme,
                self.active_tab == Tab::Chroma,
                ICON_PALETTE,
                "Chroma RGB",
                "Open optional Chroma lighting controls.",
            )
        {
            self.active_tab = Tab::Chroma;
        }
        if nav_item(
            ui,
            theme,
            self.active_tab == Tab::Settings,
            ICON_SETTINGS,
            "Settings",
            "Open startup, tray, appearance, and backup settings.",
        ) {
            self.active_tab = Tab::Settings;
        }
        if nav_item(
            ui,
            theme,
            self.active_tab == Tab::About,
            ICON_INFO,
            "About",
            "Open version, repository, license, and library details.",
        ) {
            self.active_tab = Tab::About;
        }
        if self.active_tab != prev_tab && self.active_tab == Tab::Webcam {
            // Reuse the camera already opened at startup. Opening it again here
            // is what made a tab click freeze the window.
            if self.status.kiyo_x || self.kiyo_x.found {
                self.refresh_camera();
            } else {
                self.sync_preview_camera();
            }
        }
    }

    fn draw_sidebar_status(&self, ui: &mut egui::Ui, theme: Theme) {
        if self.show_missing(self.status.blackwidow) {
            status_row(ui, theme, ICON_KEYBOARD, "BlackWidow V3", self.status.blackwidow);
        }
        if self.status.leviathan {
            status_row(ui, theme, ICON_SPEAKER, "Leviathan V2 X", true);
        }
        if self.show_missing(self.status.kraken) {
            status_row(ui, theme, ICON_HEADPHONES, "Kraken Ultimate", self.status.kraken);
        }
        if self.show_missing(self.status.seiren_v3_mini) {
            status_row(ui, theme, ICON_MIC, "Seiren V3 Mini", self.status.seiren_v3_mini);
        }
        if self.show_missing(self.status.kiyo_x) {
            status_row(ui, theme, ICON_VIDEOCAM, "Kiyo X", self.status.kiyo_x);
        }
        if self.show_missing(self.status.base_station_v2) {
            status_row(
                ui,
                theme,
                ICON_RADIO,
                "Base Station V2",
                self.status.base_station_v2,
            );
        }
        if !self.status.any() && !self.preview_active() {
            ui.label(
                egui::RichText::new("No Razer devices found")
                    .size(12.0)
                    .color(theme.muted),
            );
        }
    }

    fn draw_sidebar_status_bottom_up(&self, ui: &mut egui::Ui, theme: Theme) {
        if self.show_missing(self.status.base_station_v2) {
            status_row(
                ui,
                theme,
                ICON_RADIO,
                "Base Station V2",
                self.status.base_station_v2,
            );
        }
        if self.show_missing(self.status.kiyo_x) {
            status_row(ui, theme, ICON_VIDEOCAM, "Kiyo X", self.status.kiyo_x);
        }
        if self.show_missing(self.status.seiren_v3_mini) {
            status_row(ui, theme, ICON_MIC, "Seiren V3 Mini", self.status.seiren_v3_mini);
        }
        if self.show_missing(self.status.kraken) {
            status_row(ui, theme, ICON_HEADPHONES, "Kraken Ultimate", self.status.kraken);
        }
        if self.status.leviathan {
            status_row(ui, theme, ICON_SPEAKER, "Leviathan V2 X", true);
        }
        if self.show_missing(self.status.blackwidow) {
            status_row(ui, theme, ICON_KEYBOARD, "BlackWidow V3", self.status.blackwidow);
        }
        if !self.status.any() && !self.preview_active() {
            ui.label(
                egui::RichText::new("No Razer devices found")
                    .size(12.0)
                    .color(theme.muted),
            );
        }
    }

    fn ui_keyboard(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        if !self.status.blackwidow {
            note(
                ui,
                theme,
                "BlackWidow V3 is not connected. These controls are a preview and do not change the keyboard.",
            );
            ui.add_space(8.0);
        }
        card(ui, theme, ICON_SPORTS_ESPORTS, "Game Mode", |ui| {
        if check_item(
            ui,
            theme,
            &mut self.game_mode,
            ICON_KEYBOARD,
            "Game Mode (Disable Windows Key)",
            "Turn Game Mode on or off. This disables the Windows key while you play.",
        ) {
            if self.status.blackwidow {
                let state = if self.game_mode { 0x01 } else { 0x00 };
                self.exec_cmd(
                    &format!(
                        "Keyboard Game Mode {}",
                        if self.game_mode { "ON" } else { "OFF" }
                    ),
                    PID_BLACKWIDOW_V3,
                    0,
                    0x00,
                    0x03,
                    0x00,
                    &[0x01, 0x08, state],
                );
            }
            game_mode_hook::sync_hook(self.game_mode, self.disable_alt_tab, self.disable_alt_f4);
            self.save_cfg();
        }

        ui.indent("game_mode_opts", |ui| {
            ui.add_enabled_ui(self.game_mode, |ui| {
                if check_item(
                    ui,
                    theme,
                    &mut self.disable_alt_tab,
                    ICON_TAB,
                    "Disable Alt + Tab",
                    "Block Alt+Tab while Game Mode is on.",
                ) {
                    game_mode_hook::sync_hook(
                        self.game_mode,
                        self.disable_alt_tab,
                        self.disable_alt_f4,
                    );
                    self.add_log(format!(
                        "Game Mode Alt+Tab block {}",
                        if self.disable_alt_tab { "ON" } else { "OFF" }
                    ));
                    self.save_cfg();
                }
                if check_item(
                    ui,
                    theme,
                    &mut self.disable_alt_f4,
                    ICON_BLOCK,
                    "Disable Alt + F4",
                    "Block Alt+F4 while Game Mode is on.",
                ) {
                    game_mode_hook::sync_hook(
                        self.game_mode,
                        self.disable_alt_tab,
                        self.disable_alt_f4,
                    );
                    self.add_log(format!(
                        "Game Mode Alt+F4 block {}",
                        if self.disable_alt_f4 { "ON" } else { "OFF" }
                    ));
                    self.save_cfg();
                }
            });
        });
        });

        card_gap(ui);
        card(ui, theme, ICON_SPEED, "Performance", |ui| {
        let previous_polling = self.polling_rate;
        combo_box(
            ui,
            theme,
            "polling_rate",
            ICON_SPEED,
            "Polling Rate",
            polling_label(self.polling_rate),
            "Choose how often the keyboard reports to Windows.",
            |ui| {
                for r in [PollingRate::Hz125, PollingRate::Hz500, PollingRate::Hz1000] {
                    ui.selectable_value(&mut self.polling_rate, r, polling_label(r));
                }
            },
        );
        if self.polling_rate != previous_polling {
            self.apply_polling_rate();
        }

        ui.add_space(8.0);
        if secondary_button(
            ui,
            theme,
            ICON_KEYBOARD,
            "Windows Keyboard Properties",
            "Open the Windows keyboard properties dialog.",
        )
        .clicked()
        {
            self.launch_cmd("control", &["keyboard"], "Windows Keyboard Properties");
        }
        });

        ui.add_space(10.0);
        note(ui, theme, "Keyboard lighting stays with RGBJunkie.");
    }

    fn ui_audio(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        card(ui, theme, ICON_VOLUME_UP, "Default Playback Output", |ui| {
        let current_out = self
            .default_playback_name
            .as_deref()
            .unwrap_or("Unknown");
        let is_lev = current_out.to_ascii_lowercase().contains("leviathan v2 x");
        let is_krk = current_out.to_ascii_lowercase().contains("kraken ultimate");
        ui.label(format!("Current Default Output: {current_out}"));
        ui.horizontal_wrapped(|ui| {
            if self.status.leviathan
                && (if is_lev {
                    primary_button(
                        ui,
                        theme,
                        ICON_SPEAKER,
                        "Use Leviathan V2 X",
                        "Make Leviathan V2 X the default Windows playback device.",
                    )
                } else {
                    secondary_button(
                        ui,
                        theme,
                        ICON_SPEAKER,
                        "Use Leviathan V2 X",
                        "Make Leviathan V2 X the default Windows playback device.",
                    )
                })
                .clicked()
            {
                match win_audio::set_default_playback_device("Leviathan V2 X") {
                    Ok(name) => {
                        self.add_log(format!("Default output -> {name}"));
                        self.refresh_audio_endpoints();
                    }
                    Err(e) => self.add_log(format!("Switch output error: {e}")),
                }
            }
            if self.show_missing(self.status.kraken) {
                let kraken_ready = self.status.kraken;
                let clicked = ui
                    .add_enabled_ui(kraken_ready, |ui| {
                        if is_krk {
                            primary_button(
                                ui,
                                theme,
                                ICON_HEADPHONES,
                                "Use Kraken Ultimate",
                                "Make Kraken Ultimate the default Windows playback device.",
                            )
                        } else {
                            secondary_button(
                                ui,
                                theme,
                                ICON_HEADPHONES,
                                "Use Kraken Ultimate",
                                if kraken_ready {
                                    "Make Kraken Ultimate the default Windows playback device."
                                } else {
                                    "Kraken Ultimate is not connected. This button is a preview."
                                },
                            )
                        }
                        .clicked()
                    })
                    .inner;
                if clicked && kraken_ready {
                    match win_audio::set_default_playback_device("Kraken Ultimate") {
                        Ok(name) => {
                            self.add_log(format!("Default output -> {name}"));
                            self.refresh_audio_endpoints();
                        }
                        Err(e) => self.add_log(format!("Switch output error: {e}")),
                    }
                }
            }
        });
        });

        if self.status.leviathan {
        card_gap(ui);
        card(ui, theme, ICON_SPEAKER, "Leviathan V2 X", |ui| {

        let mut lev_state = self.leviathan_audio.clone();
        self.ui_audio_controls(
            ui,
            "Leviathan V2 X",
            AudioFlow::Render,
            "Output Volume",
            &mut lev_state,
        );
        self.leviathan_audio = lev_state;

        ui.add_space(10.0);
        field_label(ui, theme, ICON_GRAPHIC_EQ, "Hardware EQ Preset");
        let previous_eq = self.eq_preset;
        select_box(
            ui,
            theme,
            "leviathan_eq",
            eq_label(self.eq_preset),
            "Choose the Leviathan V2 X hardware equalizer preset.",
            |ui| {
                for p in [
                    EqPreset::Flat,
                    EqPreset::Game,
                    EqPreset::Movie,
                    EqPreset::Music,
                    EqPreset::Custom,
                ] {
                    ui.selectable_value(&mut self.eq_preset, p, eq_label(p));
                }
            },
        );
        if self.eq_preset != previous_eq {
            self.apply_eq_preset();
            if self.eq_preset == EqPreset::Custom {
                self.apply_custom_eq();
            }
            self.save_cfg();
        }

        if self.eq_preset == EqPreset::Custom {
            ui.add_space(6.0);
            inset_group(ui, theme, |ui| {
                ui.label("Custom 10-Band Equalizer (-10 dB to +10 dB)");
                ui.add_space(6.0);
                let eq_edit = graphic_eq(
                    ui,
                    theme,
                    "leviathan_graphic_eq",
                    &mut self.custom_eq_db,
                    &EQ_BAND_LABELS,
                    self.eq_link_nearby,
                );
                if eq_edit.changed {
                    self.apply_custom_eq_live();
                }
                if eq_edit.finished {
                    self.save_cfg();
                }
                ui.add_space(4.0);
                let mut link = self.eq_link_nearby;
                let mut link_changed = false;
                let mut reset_flat = false;
                ui.horizontal_wrapped(|ui| {
                    if check_item(
                        ui,
                        theme,
                        &mut link,
                        ICON_GRAPHIC_EQ,
                        "Move nearby sliders together",
                        "When this is on, dragging one band also moves the bands next to it.",
                    ) {
                        link_changed = true;
                    }
                    ui.add_space(8.0);
                    if small_secondary_button(
                        ui,
                        theme,
                        ICON_RESTART_ALT,
                        "Reset Flat (0 dB)",
                        "Set every custom equalizer band back to 0 dB.",
                    )
                    .clicked()
                    {
                        reset_flat = true;
                    }
                });
                if link_changed {
                    self.eq_link_nearby = link;
                    self.save_cfg();
                }
                if reset_flat {
                    self.custom_eq_db = [0; 10];
                    self.new_eq_preset_name.clear();
                    self.apply_custom_eq();
                    self.save_cfg();
                }

                ui.add_space(10.0);
                field_label(ui, theme, ICON_SAVE_AS, "Custom Presets");
                ui.horizontal_wrapped(|ui| {
                    let name_edit = text_field(
                        ui,
                        &mut self.new_eq_preset_name,
                        "Preset name (e.g. Night)",
                        "Type a name for the current custom equalizer. Press Enter to save it.",
                    );
                    let enter_save = name_edit.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let save_clicked = primary_button(
                        ui,
                        theme,
                        ICON_SAVE,
                        "Save Preset",
                        "Save the current custom equalizer under this name. Saving over an existing name asks first.",
                    )
                    .clicked();
                    if save_clicked || enter_save {
                        self.request_save_custom_eq_preset();
                    }
                });

                if !self.eq_custom_presets.is_empty() {
                    ui.add_space(4.0);
                    let mut load_idx: Option<usize> = None;
                    let mut delete_idx: Option<usize> = None;
                    ui.horizontal_wrapped(|ui| {
                        for (i, preset) in self.eq_custom_presets.iter().enumerate() {
                            let selected = self.new_eq_preset_name.trim() == preset.name;
                            if preset_button(
                                ui,
                                theme,
                                ICON_GRAPHIC_EQ,
                                &preset.name,
                                if selected {
                                    "This custom equalizer preset is selected."
                                } else {
                                    "Load this saved custom equalizer."
                                },
                                selected,
                            )
                            .clicked()
                            {
                                load_idx = Some(i);
                            }
                            if icon_button(
                                ui,
                                theme,
                                ICON_DELETE,
                                "Delete this custom equalizer preset.",
                            )
                            .clicked()
                            {
                                delete_idx = Some(i);
                            }
                        }
                    });

                    if let Some(i) = load_idx {
                        let name = self.eq_custom_presets[i].name.clone();
                        self.load_custom_eq_preset(&name);
                    }
                    if let Some(i) = delete_idx {
                        self.eq_delete_name = Some(self.eq_custom_presets[i].name.clone());
                    }
                }
            });
        }

        ui.add_space(10.0);
        field_label(ui, theme, ICON_TIMER, "Idle Timeout (min, 0 = Never)");
        let mut idle_changed = false;
        let mut idle_commit = false;
        ui.horizontal_wrapped(|ui| {
            let idle = slider(
                ui,
                theme,
                &mut self.soundbar_idle_mins,
                0..=60,
                220.0,
                "Set how many idle minutes pass before the soundbar sleeps. 0 means never.",
            );
            ui.label(format!("{} min", self.soundbar_idle_mins));
            idle_changed = idle.changed();
            idle_commit = slider_committed(&idle);
        });
        if idle_changed {
            self.save_cfg();
        }
        if idle_commit {
            self.apply_soundbar_power();
        }
        ui.add_space(6.0);
        if check_item(
            ui,
            theme,
            &mut self.soundbar_power_saving,
            ICON_BEDTIME,
            "Power Saving Mode",
            "Turn Leviathan V2 X power saving on or off.",
        ) {
            self.apply_soundbar_power();
        }
        });
        }

        if self.show_missing(self.status.kraken) {
        card_gap(ui);
        card(ui, theme, ICON_HEADPHONES, "Kraken Ultimate and Windows Audio", |ui| {

        let mut kraken_out = self.kraken_out_audio.clone();
        self.ui_audio_controls(
            ui,
            "Kraken Ultimate",
            AudioFlow::Render,
            "Headset Volume",
            &mut kraken_out,
        );
        self.kraken_out_audio = kraken_out;

        let mut kraken_mic = self.kraken_mic_audio.clone();
        self.ui_audio_controls(
            ui,
            "Kraken Ultimate",
            AudioFlow::Capture,
            "Headset Mic Gain",
            &mut kraken_mic,
        );
        self.kraken_mic_audio = kraken_mic;

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button(
                ui,
                theme,
                ICON_VOLUME_UP,
                "Windows Sound / Output Switcher",
                "Open Windows Sound settings.",
            )
            .clicked()
            {
                self.open_windows_uri("ms-settings:sound", "Windows Sound Settings");
            }
            if secondary_button(
                ui,
                theme,
                ICON_TUNE,
                "Volume Mixer",
                "Open the Windows volume mixer.",
            )
            .clicked()
            {
                self.open_windows_uri("ms-settings:apps-volume", "Volume Mixer");
            }
            if secondary_button(
                ui,
                theme,
                ICON_SURROUND_SOUND,
                "Sound Control Panel (Spatial/Props)",
                "Open the classic Windows Sound control panel.",
            )
            .clicked()
            {
                self.launch_cmd("control", &["mmsys.cpl"], "Sound Control Panel");
            }
        });

        ui.add_space(4.0);
        note(
            ui,
            theme,
            "THX Spatial Audio, Bass Boost, Voice Clarity, and Mic ANC EQ in Synapse are software effects, not USB HID hardware settings.",
        );
        });
        }

        if self.show_missing(self.status.base_station_v2) {
        card_gap(ui);
        card(ui, theme, ICON_RADIO, "Base Station V2", |ui| {
        let mut bs_audio = self.base_station_audio.clone();
        self.ui_audio_controls(
            ui,
            "Base Station V2",
            AudioFlow::Render,
            "3.5mm DAC Volume",
            &mut bs_audio,
        );
        self.base_station_audio = bs_audio;
        });
        }
    }

    fn ui_mic(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        card(ui, theme, ICON_MIC, "Microphone", |ui| {

        let mut seiren = self.seiren_audio.clone();
        self.ui_audio_controls(
            ui,
            "Seiren V3 Mini",
            AudioFlow::Capture,
            "Mic Gain / Input Level",
            &mut seiren,
        );
        self.seiren_audio = seiren;

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button(
                ui,
                theme,
                ICON_REFRESH,
                "Refresh Mic State",
                "Read the current Seiren V3 Mini gain and mute state from Windows.",
            )
            .clicked()
            {
                self.refresh_audio_endpoints();
                self.add_log("Refreshed Seiren V3 Mini Windows audio state.".to_string());
            }
            if secondary_button(
                ui,
                theme,
                ICON_MIC,
                "Recording Properties",
                "Open Windows recording device properties.",
            )
            .clicked()
            {
                self.launch_cmd(
                    "control",
                    &["mmsys.cpl,,1"],
                    "Windows Sound Recording Properties",
                );
            }
            if secondary_button(
                ui,
                theme,
                ICON_OPEN_IN_NEW,
                "Windows Sound Settings",
                "Open Windows Sound settings.",
            )
            .clicked()
            {
                self.open_windows_uri("ms-settings:sound", "Windows Sound Settings");
            }
        });

        ui.add_space(8.0);
        note(
            ui,
            theme,
            "The top Tap-to-Mute sensor toggles Windows mute on the microphone. Sample rate and Low Frequency Protection live in Recording Properties. Stream Mix is a Synapse software mixer feature.",
        );
        });
    }

    fn ui_webcam(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        if !self.kiyo_x.found && !self.preview_active() {
            card(ui, theme, ICON_PHOTO_CAMERA, "Camera", |ui| {
                ui.label("Razer Kiyo X not detected via Windows DirectShow video capture.");
                if secondary_button(
                    ui,
                    theme,
                    ICON_REFRESH,
                    "Rescan Camera",
                    "Look for the Kiyo X camera again.",
                )
                .clicked()
                {
                    self.rescan_camera();
                }
            });
            return;
        }

        let camera_live = self.kiyo_x.found;
        if !camera_live {
            note(
                ui,
                theme,
                "Kiyo X is not connected. These controls are a preview and do not change a camera.",
            );
            ui.add_space(8.0);
        }

        card(ui, theme, ICON_PHOTO_CAMERA, "Camera", |ui| {

        ui.add(
            egui::Label::new(format!("Device: {}", self.kiyo_x.device_name)).wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button(
                ui,
                theme,
                ICON_REFRESH,
                "Refresh from Camera",
                "Read the current Kiyo X settings from the camera.",
            )
            .clicked()
            {
                self.rescan_camera();
                if self.kiyo_x.found {
                    self.add_log("Refreshed Kiyo X settings from hardware.".to_string());
                }
            }
            if secondary_button(
                ui,
                theme,
                ICON_RESTART_ALT,
                "Reset to Defaults",
                "Restore the Kiyo X hardware camera defaults.",
            )
            .clicked()
            {
                if self.kiyo_x.found {
                    let mut props = self.kiyo_x.props.clone();
                    match win_camera::reset_kiyo_x_defaults(&mut props) {
                        Ok(_) => {
                            self.kiyo_x.props = props;
                            self.add_log("Reset Kiyo X settings to hardware defaults.".to_string());
                        }
                        Err(e) => self.add_log(format!("Kiyo X reset error: {e}")),
                    }
                } else {
                    for prop in &mut self.kiyo_x.props {
                        prop.value = prop.default;
                        prop.is_auto = prop.supports_auto;
                    }
                }
            }
        });

        ui.add_space(6.0);
        inset_group(ui, theme, |ui| {
            field_label(ui, theme, ICON_SAVE_AS, "Quick Camera Profiles");
            ui.horizontal_wrapped(|ui| {
                text_field(
                    ui,
                    &mut self.new_kiyo_preset_name,
                    "Profile name (e.g. Daylight)",
                    "Type a name for the current camera settings.",
                );
                if primary_button(
                    ui,
                    theme,
                    ICON_SAVE,
                    "Save Current as Profile",
                    "Save the current Kiyo X settings under this profile name.",
                )
                .clicked()
                {
                    let name = self.new_kiyo_preset_name.trim().to_string();
                    if self.kiyo_x.found && !name.is_empty() {
                        let saved_props: Vec<SavedCameraProp> = self
                            .kiyo_x
                            .props
                            .iter()
                            .map(|p| SavedCameraProp {
                                label: p.label.to_string(),
                                value: p.value,
                                is_auto: p.is_auto,
                            })
                            .collect();
                        if let Some(existing) =
                            self.kiyo_presets.iter_mut().find(|p| p.name == name)
                        {
                            existing.props = saved_props;
                        } else {
                            self.kiyo_presets.push(KiyoPreset {
                                name: name.clone(),
                                props: saved_props,
                            });
                        }
                        self.new_kiyo_preset_name.clear();
                        self.save_cfg();
                        self.add_log(format!("Saved Kiyo X profile '{name}'."));
                    }
                }
            });

            if !self.kiyo_presets.is_empty() {
                ui.add_space(4.0);
                let mut apply_idx: Option<usize> = None;
                let mut delete_idx: Option<usize> = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, preset) in self.kiyo_presets.iter().enumerate() {
                        if secondary_button(
                            ui,
                            theme,
                            ICON_PHOTO_CAMERA,
                            &preset.name,
                            "Apply this saved camera profile.",
                        )
                        .clicked()
                        {
                            apply_idx = Some(i);
                        }
                        if icon_button(ui, theme, ICON_DELETE, "Delete this camera profile.").clicked()
                        {
                            delete_idx = Some(i);
                        }
                    }
                });

                if let Some(i) = apply_idx {
                    let preset = self.kiyo_presets[i].clone();
                    for saved in &preset.props {
                        if let Some(prop) = self
                            .kiyo_x
                            .props
                            .iter_mut()
                            .find(|p| p.label == saved.label)
                        {
                            prop.value = saved.value.clamp(prop.min, prop.max);
                            prop.is_auto = saved.is_auto && prop.supports_auto;
                            if self.kiyo_x.found {
                                let _ = win_camera::set_kiyo_x_prop(prop);
                            }
                        }
                    }
                    self.add_log(format!("Applied Kiyo X profile '{}'.", preset.name));
                }
                if let Some(i) = delete_idx {
                    let removed = self.kiyo_presets.remove(i);
                    self.save_cfg();
                    self.add_log(format!("Deleted Kiyo X profile '{}'.", removed.name));
                }
            }
        });

        ui.add_space(6.0);
        let mut changed_idx: Option<usize> = None;

        let stacked_props = ui.available_width() < 460.0;
        let draw_prop = |ui: &mut egui::Ui, prop: &mut win_camera::CameraPropState, idx: usize, changed_idx: &mut Option<usize>| {
            ui.label(prop.label);
            let slider_resp = ui
                .add_enabled_ui(!prop.is_auto, |ui| {
                    slider(
                        ui,
                        theme,
                        &mut prop.value,
                        prop.min..=prop.max,
                        180.0,
                        &format!("Adjust {}.", prop.label),
                    )
                })
                .inner;
            if slider_resp.changed() {
                *changed_idx = Some(idx);
            }
            if prop.supports_auto {
                if check_item(
                    ui,
                    theme,
                    &mut prop.is_auto,
                    ICON_AUTORENEW,
                    "Auto",
                    &format!("Let the camera choose {} automatically.", prop.label),
                ) {
                    *changed_idx = Some(idx);
                }
            } else if !stacked_props {
                ui.label("");
            }
        };
        if stacked_props {
            for (idx, prop) in self.kiyo_x.props.iter_mut().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    draw_prop(ui, prop, idx, &mut changed_idx);
                });
            }
        } else {
            egui::Grid::new("kiyo_x_props_grid")
                .num_columns(3)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    for (idx, prop) in self.kiyo_x.props.iter_mut().enumerate() {
                        draw_prop(ui, prop, idx, &mut changed_idx);
                        ui.end_row();
                    }
                });
        }

        if let Some(idx) = changed_idx {
            if self.kiyo_x.found {
                let prop = self.kiyo_x.props[idx].clone();
                if let Err(e) = win_camera::set_kiyo_x_prop(&prop) {
                    self.add_log(format!("Kiyo X {} error: {e}", prop.label));
                }
            }
        }

        ui.add_space(8.0);
        if secondary_button(
            ui,
            theme,
            ICON_OPEN_IN_NEW,
            "Windows Camera Settings",
            "Open Windows camera settings.",
        )
        .clicked()
        {
            self.open_windows_uri("ms-settings:camera", "Windows Camera Settings");
        }
        });
    }

    fn chroma_target_pids(&self) -> Vec<(&'static str, u16)> {
        let mut out = Vec::new();
        match self.chroma_target {
            ChromaTarget::All => {
                if self.status.blackwidow {
                    out.push(("BlackWidow V3", PID_BLACKWIDOW_V3));
                }
                if self.status.leviathan {
                    out.push(("Leviathan V2 X", PID_LEVIATHAN_V2X));
                }
                if self.status.kraken {
                    out.push(("Kraken Ultimate", PID_KRAKEN_ULTIMATE));
                }
                if self.status.base_station_v2 {
                    out.push(("Base Station V2 Chroma", PID_BASE_STATION_V2));
                }
            }
            ChromaTarget::BlackWidow if self.status.blackwidow => {
                out.push(("BlackWidow V3", PID_BLACKWIDOW_V3))
            }
            ChromaTarget::Leviathan if self.status.leviathan => {
                out.push(("Leviathan V2 X", PID_LEVIATHAN_V2X))
            }
            ChromaTarget::Kraken if self.status.kraken => {
                out.push(("Kraken Ultimate", PID_KRAKEN_ULTIMATE))
            }
            ChromaTarget::BaseStationV2 if self.status.base_station_v2 => {
                out.push(("Base Station V2 Chroma", PID_BASE_STATION_V2))
            }
            _ => {}
        }
        out
    }

    fn chroma_effect_args(&self, pid: u16, effect: ChromaEffect) -> Vec<u8> {
        let [r, g, b] = self.chroma_color;
        let wave_dir = if self.chroma_wave_right { 0x01 } else { 0x02 };
        if pid == PID_LEVIATHAN_V2X {
            return match effect {
                ChromaEffect::Off => vec![0x01, 0x00, 0x00],
                ChromaEffect::Static => vec![0x01, 0x00, 0x01, 0x00, 0x00, 0x01, r, g, b],
                ChromaEffect::Breathing => vec![0x01, 0x00, 0x02, 0x01, r, g, b],
                ChromaEffect::Spectrum => vec![0x01, 0x00, 0x03],
                ChromaEffect::Wave => vec![0x01, 0x00, 0x04, wave_dir, 0x28, 0x00],
                ChromaEffect::Reactive => vec![0x00, 0x00, 0x08, 0x00, 0x00, 0x00],
            };
        }
        match effect {
            ChromaEffect::Off => vec![0x01, 0x00, 0x00],
            ChromaEffect::Static => vec![0x01, 0x00, 0x01, 0x00, 0x00, 0x01, r, g, b],
            ChromaEffect::Breathing => vec![0x01, 0x00, 0x02, 0x01, 0x00, 0x01, r, g, b],
            ChromaEffect::Spectrum => vec![0x01, 0x00, 0x03],
            ChromaEffect::Wave => vec![0x01, 0x00, 0x04, wave_dir, 0x28],
            ChromaEffect::Reactive => vec![0x01, 0x00, 0x05, 0x00, 0x02, 0x01, r, g, b],
        }
    }

    fn send_chroma_effect(&mut self, effect: ChromaEffect) {
        let targets = self.chroma_target_pids();
        if targets.is_empty() {
            self.leviathan_reactive = false;
            if !self.preview_active() {
                self.add_log("No connected RGB devices found for Chroma target.".to_string());
            }
            return;
        }

        let mut leviathan_targeted = false;
        let mut leviathan_mode_ok = false;
        for (name, pid) in targets {
            if pid == PID_LEVIATHAN_V2X {
                leviathan_targeted = true;
            }
            let args = self.chroma_effect_args(pid, effect);
            let result = self.exec_cmd(
                &format!("{name} Chroma {}", chroma_effect_label(effect)),
                pid,
                0,
                razer_feature_report_id(pid),
                0x0F,
                0x02,
                &args,
            );
            if pid == PID_LEVIATHAN_V2X {
                leviathan_mode_ok = result.is_some();
            }
        }

        self.leviathan_reactive = self.chroma_enabled
            && effect == ChromaEffect::Reactive
            && leviathan_targeted
            && leviathan_mode_ok;
        if self.leviathan_reactive {
            thread::sleep(Duration::from_millis(20));
            self.last_reactive_frame = Instant::now()
                .checked_sub(Duration::from_millis(40))
                .unwrap_or_else(Instant::now);
            self.tick_leviathan_reactive();
            self.add_log(
                "Leviathan V2 X Reactive follows the soundbar audio level.".to_string(),
            );
        }
    }

    fn tick_leviathan_reactive(&mut self) {
        if !self.leviathan_reactive || !self.chroma_enabled {
            self.leviathan_reactive = false;
            return;
        }
        if self.last_reactive_frame.elapsed() < Duration::from_millis(50) {
            return;
        }
        self.last_reactive_frame = Instant::now();

        let peak = win_audio::get_endpoint_peak("Leviathan V2 X", AudioFlow::Render).unwrap_or(0.0);
        let level = peak.sqrt().clamp(0.0, 1.0);
        let lit = ((level * 14.0).round() as usize).min(14);
        let [r, g, b] = self.chroma_color;
        let mut colors = [[0u8; 3]; 14];
        for slot in colors.iter_mut().take(lit) {
            *slot = [r, g, b];
        }
        if let Err(e) = send_leviathan_frame(&colors) {
            if self.last_reactive_peak_log.elapsed() >= Duration::from_secs(2) {
                self.last_reactive_peak_log = Instant::now();
                self.add_log(format!("Leviathan V2 X Reactive frame -> ERR: {e}"));
            }
        }
    }

    fn apply_chroma_brightness(&mut self) {
        let level = ((self.chroma_brightness as u16 * 255) / 100) as u8;
        let targets = self.chroma_target_pids();
        if targets.is_empty() {
            if !self.preview_active() {
                self.add_log("No connected RGB devices found for Chroma target.".to_string());
            }
            return;
        }
        for (name, pid) in targets {
            self.exec_cmd(
                &format!("{name} Brightness {}%", self.chroma_brightness),
                pid,
                0,
                razer_feature_report_id(pid),
                0x0F,
                0x04,
                &[0x01, 0x00, level],
            );
        }
    }

    fn apply_current_chroma(&mut self) {
        let effect = self.chroma_effect;
        self.send_chroma_effect(effect);
        if effect != ChromaEffect::Off {
            self.apply_chroma_brightness();
        }
    }

    fn ui_chroma(&mut self, ui: &mut egui::Ui) {
        let theme = self.theme;
        card(ui, theme, ICON_PALETTE, "Chroma RGB", |ui| {
        if check_item(
            ui,
            theme,
            &mut self.chroma_enabled,
            ICON_PALETTE,
            "Enable Chroma Control",
            "Turn optional Chroma lighting control on or off. The app remembers this choice.",
        ) {
            self.add_log(format!(
                "Chroma RGB control {}",
                if self.chroma_enabled {
                    "ENABLED"
                } else {
                    "DISABLED"
                }
            ));
            if self.chroma_enabled {
                self.apply_current_chroma();
            } else {
                self.leviathan_reactive = false;
                close_leviathan_hid();
            }
            self.save_cfg();
        }

        ui.add_space(8.0);
        ui.add_enabled_ui(self.chroma_enabled, |ui| {
            let previous_target = self.chroma_target;
            combo_box(
                ui,
                theme,
                "chroma_target",
                ICON_DEVICES,
                "Target Device",
                self.chroma_target.label(),
                "Choose which connected RGB device gets the lighting change.",
                |ui| {
                    for t in [
                        ChromaTarget::All,
                        ChromaTarget::BlackWidow,
                        ChromaTarget::Leviathan,
                        ChromaTarget::Kraken,
                        ChromaTarget::BaseStationV2,
                    ] {
                        if self.chroma_target_visible(t) || self.chroma_target == t {
                            ui.selectable_value(&mut self.chroma_target, t, t.label());
                        }
                    }
                },
            );
            if self.chroma_target != previous_target {
                self.save_cfg();
                self.apply_current_chroma();
            }
            if self.preview_active()
                && !match self.chroma_target {
                    ChromaTarget::All => self.status.chroma_any(),
                    ChromaTarget::BlackWidow => self.status.blackwidow,
                    ChromaTarget::Leviathan => self.status.leviathan,
                    ChromaTarget::Kraken => self.status.kraken,
                    ChromaTarget::BaseStationV2 => self.status.base_station_v2,
                }
            {
                note(
                    ui,
                    theme,
                    "This target is not connected. Lighting changes stay on this screen.",
                );
            }

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                icon(ui, ICON_BRIGHTNESS_6, 16.0, theme.muted);
                ui.label(egui::RichText::new("Brightness").size(13.0).color(theme.muted));
                let brightness = slider(
                    ui,
                    theme,
                    &mut self.chroma_brightness,
                    0..=100,
                    180.0,
                    "Set Chroma brightness from 0% to 100%.",
                );
                ui.label(format!("{}%", self.chroma_brightness));
                if brightness.changed() {
                    self.save_cfg();
                }
                // Send once the drag ends, or immediately for a click/typed value.
                if brightness.drag_stopped() || (brightness.changed() && !brightness.dragged()) {
                    self.apply_chroma_brightness();
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let previous_effect = self.chroma_effect;
                combo_box(
                    ui,
                    theme,
                    "chroma_effect",
                    ICON_WAVES,
                    "Effect",
                    chroma_effect_label(self.chroma_effect),
                    "Choose the Chroma lighting effect.",
                    |ui| {
                        for eff in [
                            ChromaEffect::Off,
                            ChromaEffect::Static,
                            ChromaEffect::Breathing,
                            ChromaEffect::Spectrum,
                            ChromaEffect::Wave,
                            ChromaEffect::Reactive,
                        ] {
                            if ui
                                .selectable_value(
                                    &mut self.chroma_effect,
                                    eff,
                                    chroma_effect_label(eff),
                                )
                                .changed()
                            {
                                self.save_cfg();
                            }
                        }
                    },
                );
                if self.chroma_effect != previous_effect {
                    self.apply_current_chroma();
                }
            });

            match self.chroma_effect {
                ChromaEffect::Static | ChromaEffect::Breathing | ChromaEffect::Reactive => {
                    ui.horizontal_wrapped(|ui| {
                        field_label(ui, theme, ICON_COLORIZE, "Color");
                        let color_resp = ui.color_edit_button_srgb(&mut self.chroma_color);
                        tip(color_resp.clone(), "Pick the Chroma effect color.");
                        if color_resp.changed() {
                            self.save_cfg();
                            self.apply_current_chroma();
                        }
                    });
                    if self.chroma_effect == ChromaEffect::Reactive
                        && self.status.leviathan
                        && matches!(
                            self.chroma_target,
                            ChromaTarget::All | ChromaTarget::Leviathan
                        )
                    {
                        note(
                            ui,
                            theme,
                            "On the Leviathan V2 X, Reactive lights the bar from the audio level.",
                        );
                    }
                }
                ChromaEffect::Wave => {
                    ui.horizontal_wrapped(|ui| {
                        field_label(ui, theme, ICON_WAVES, "Direction");
                        let previous_dir = self.chroma_wave_right;
                        if choice_button(
                            ui,
                            theme,
                            self.chroma_wave_right,
                            "Right",
                            "Run the wave effect toward the right.",
                        ) {
                            self.chroma_wave_right = true;
                        }
                        if choice_button(
                            ui,
                            theme,
                            !self.chroma_wave_right,
                            "Left",
                            "Run the wave effect toward the left.",
                        ) {
                            self.chroma_wave_right = false;
                        }
                        if self.chroma_wave_right != previous_dir {
                            self.save_cfg();
                            self.apply_current_chroma();
                        }
                    });
                }
                _ => {}
            }
        });
        });
    }

    fn apply_appearance(&mut self, ctx: &egui::Context) {
        self.save_cfg();
        self.theme = Theme::from_appearance(
            &self.theme_mode,
            &self.color_mode,
            &theme::accent_hex(self.custom_accent),
        );
        self.theme_watch = ThemeWatch::new(self.theme);
        self.theme.apply(ctx);
    }

    fn system_info_text(&self) -> String {
        let mut lines = Vec::new();
        lines.push(format!(
            "RazerControl {} ({})",
            env!("CARGO_PKG_VERSION"),
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        ));
        lines.push(format!("Commit: {}", self.about_commit_full));
        lines.push(format!("Windows: {}", windows_os_line()));
        lines.push(format!(
            "Executable: {}",
            std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "unknown".to_string())
        ));
        lines.push(format!(
            "Config: {}",
            config::config_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "unknown".to_string())
        ));

        lines.push(String::new());
        lines.push("App".to_string());
        lines.push(format!("  Start with Windows: {}", on_off(self.autostart)));
        lines.push(format!("  Close to tray: {}", on_off(self.close_to_tray)));
        lines.push(format!("  Theme: {}", self.theme_mode));
        lines.push(format!(
            "  Color: {}{}",
            self.color_mode,
            if self.color_mode == "custom" {
                format!(
                    " #{:02X}{:02X}{:02X}",
                    self.custom_accent[0], self.custom_accent[1], self.custom_accent[2]
                )
            } else {
                String::new()
            }
        ));
        if cfg!(debug_assertions) {
            lines.push(format!(
                "  Missing device preview: {}",
                on_off(self.preview_missing_devices)
            ));
        }

        lines.push(String::new());
        lines.push("Devices".to_string());
        lines.push(format!(
            "  BlackWidow V3 (1532:024E): {}",
            found_label(self.status.blackwidow)
        ));
        lines.push(format!(
            "  Leviathan V2 X (1532:054A): {}",
            found_label(self.status.leviathan)
        ));
        lines.push(format!(
            "  Kraken Ultimate (1532:0527): {}",
            found_label(self.status.kraken)
        ));
        lines.push(format!(
            "  Seiren V3 Mini (1532:056A): {}",
            found_label(self.status.seiren_v3_mini)
        ));
        lines.push(format!(
            "  Kiyo X (1532:0E06): {}",
            found_label(self.status.kiyo_x)
        ));
        lines.push(format!(
            "  Base Station V2 Chroma (1532:0F20): {}",
            found_label(self.status.base_station_v2)
        ));

        lines.push(String::new());
        lines.push("HID".to_string());
        lines.extend(razer_hid_lines());

        lines.push(String::new());
        lines.push("Keyboard".to_string());
        lines.push(format!("  Game Mode: {}", on_off(self.game_mode)));
        lines.push(format!("  Block Alt+Tab: {}", on_off(self.disable_alt_tab)));
        lines.push(format!("  Block Alt+F4: {}", on_off(self.disable_alt_f4)));
        lines.push(format!("  Polling: {}", polling_label(self.polling_rate)));

        lines.push(String::new());
        lines.push("Audio".to_string());
        lines.push(format!(
            "  Default playback: {}",
            self.default_playback_name.as_deref().unwrap_or("unknown")
        ));
        lines.push(audio_endpoint_line("Leviathan V2 X playback", &self.leviathan_audio));
        lines.push(audio_endpoint_line("Kraken Ultimate playback", &self.kraken_out_audio));
        lines.push(audio_endpoint_line("Kraken Ultimate mic", &self.kraken_mic_audio));
        lines.push(audio_endpoint_line(
            "Base Station V2 playback",
            &self.base_station_audio,
        ));
        lines.push(audio_endpoint_line("Seiren V3 Mini capture", &self.seiren_audio));
        lines.push(format!("  EQ: {}", eq_label(self.eq_preset)));
        if self.eq_preset == EqPreset::Custom {
            let bands: Vec<String> = EQ_BAND_LABELS
                .iter()
                .zip(self.custom_eq_db.iter())
                .map(|(label, db)| format!("{label} {db} dB"))
                .collect();
            lines.push(format!("  Custom EQ: {}", bands.join(", ")));
        }
        lines.push(format!("  Idle timeout: {} min", self.soundbar_idle_mins));
        lines.push(format!(
            "  Power saving: {}",
            on_off(self.soundbar_power_saving)
        ));

        lines.push(String::new());
        lines.push("Camera".to_string());
        if self.kiyo_x.found {
            let name = if self.kiyo_x.device_name.is_empty() {
                "Razer Kiyo X"
            } else {
                self.kiyo_x.device_name.as_str()
            };
            lines.push(format!("  Kiyo X: found as {name}"));
            for prop in &self.kiyo_x.props {
                let mode = if prop.is_auto { "auto" } else { "manual" };
                lines.push(format!("    {}: {} ({})", prop.label, prop.value, mode));
            }
        } else {
            lines.push("  Kiyo X: not found".to_string());
        }

        lines.push(String::new());
        lines.push("Chroma".to_string());
        lines.push(format!("  Enabled: {}", on_off(self.chroma_enabled)));
        lines.push(format!("  Target: {}", self.chroma_target.label()));
        lines.push(format!(
            "  Effect: {}",
            chroma_effect_label(self.chroma_effect)
        ));
        lines.push(format!(
            "  Color: #{:02X}{:02X}{:02X}",
            self.chroma_color[0], self.chroma_color[1], self.chroma_color[2]
        ));
        lines.push(format!("  Brightness: {}%", self.chroma_brightness));
        lines.push(format!(
            "  Wave direction: {}",
            if self.chroma_wave_right {
                "right"
            } else {
                "left"
            }
        ));

        lines.push(String::new());
        lines.push("Recent log".to_string());
        if self.log.is_empty() {
            lines.push("  (empty)".to_string());
        } else {
            let start = self.log.len().saturating_sub(20);
            for entry in &self.log[start..] {
                lines.push(format!("  {entry}"));
            }
        }

        lines.join("\n")
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let theme = self.theme;
        responsive_card_pair_min(ui, "settings_cards", 320.0, |col, left_card, min_height| {
            if !left_card {
                return card_height(col, theme, ICON_DESKTOP_WINDOWS, "Appearance", min_height, |ui| {
                    field_label(ui, theme, ICON_DESKTOP_WINDOWS, "Theme");
                    ui.horizontal_wrapped(|ui| {
                        if choice_button(
                            ui,
                            theme,
                            self.theme_mode == "light",
                            "Light",
                            "Use the light theme.",
                        ) {
                            self.theme_mode = "light".to_string();
                            self.apply_appearance(ctx);
                        }
                        if choice_button(
                            ui,
                            theme,
                            self.theme_mode == "dark",
                            "Dark",
                            "Use the dark theme.",
                        ) {
                            self.theme_mode = "dark".to_string();
                            self.apply_appearance(ctx);
                        }
                        if choice_button(
                            ui,
                            theme,
                            self.theme_mode == "system",
                            "System",
                            "Follow the Windows light or dark setting.",
                        ) {
                            self.theme_mode = "system".to_string();
                            self.apply_appearance(ctx);
                        }
                    });
                    ui.add_space(8.0);
                    field_label(ui, theme, ICON_VISIBILITY, "Color");
                    ui.horizontal_wrapped(|ui| {
                        if choice_button(
                            ui,
                            theme,
                            self.color_mode == "system",
                            "System",
                            "Use the Windows accent color.",
                        ) {
                            self.color_mode = "system".to_string();
                            self.apply_appearance(ctx);
                        }
                        if choice_button(
                            ui,
                            theme,
                            self.color_mode == "custom",
                            "Custom",
                            "Pick a custom accent color.",
                        ) {
                            self.color_mode = "custom".to_string();
                            self.apply_appearance(ctx);
                        }
                    });
                    if self.color_mode == "custom" {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            field_label(ui, theme, ICON_COLORIZE, "Custom color");
                            let color_resp = ui.color_edit_button_srgb(&mut self.custom_accent);
                            tip(color_resp.clone(), "Pick the custom accent color.");
                            if color_resp.changed() {
                                self.apply_appearance(ctx);
                            }
                            ui.label(
                                egui::RichText::new(theme::accent_hex(self.custom_accent))
                                    .size(13.0)
                                    .color(theme.muted),
                            );
                        });
                    }
                });
            }
            card_height(col, theme, ICON_SETTINGS, "App Settings", min_height, |ui| {
                if check_item(
                    ui,
                    theme,
                    &mut self.autostart,
                    ICON_WINDOW,
                    "Start RazerControl with Windows (minimized to tray)",
                    "Launch RazerControl with Windows and keep it in the tray.",
                ) {
                    match config::set_autostart(self.autostart) {
                        Ok(_) => self.add_log(format!(
                            "Start with Windows (minimized) {}",
                            if self.autostart { "enabled" } else { "disabled" }
                        )),
                        Err(e) => {
                            self.autostart = !self.autostart;
                            self.add_log(format!("Autostart error: {e}"));
                        }
                    }
                }
                ui.add_space(6.0);
                if check_item(
                    ui,
                    theme,
                    &mut self.close_to_tray,
                    ICON_DOCK_TO_BOTTOM,
                    "Closing the window keeps RazerControl in the tray",
                    "Hide to the tray when the window is closed, instead of quitting.",
                ) {
                    self.save_cfg();
                    self.add_log(format!(
                        "Close to tray {}",
                        if self.close_to_tray { "enabled" } else { "disabled" }
                    ));
                }
                if cfg!(debug_assertions) {
                    ui.add_space(6.0);
                    if check_item(
                        ui,
                        theme,
                        &mut self.preview_missing_devices,
                        ICON_VISIBILITY,
                        "Show pages for devices that are not connected",
                        "Open the other device pages so you can check the layout. Missing devices stay marked not found, and their controls do not talk to hardware.",
                    ) {
                        let previous_target = self.chroma_target;
                        self.sync_preview_camera();
                        self.ensure_visible_tab();
                                        if self.chroma_enabled && self.chroma_target != previous_target {
                            self.apply_current_chroma();
                        }
                        self.save_cfg();
                        self.add_log(format!(
                            "Missing device preview {}",
                            if self.preview_missing_devices { "on" } else { "off" }
                        ));
                    }
                }
            })
        });

        card_gap(ui);
        card(ui, theme, ICON_SAVE, "Configuration Backup", |ui| {
            note(
                ui,
                theme,
                "Back up your RazerControl settings so a fresh Windows install can restore them.",
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if secondary_button(
                    ui,
                    theme,
                    ICON_UPLOAD,
                    "Export Settings",
                    "Save a copy of the current settings to a file.",
                )
                .clicked()
                {
                    if let Some(path) = config::pick_config_file(true) {
                        self.save_cfg();
                        match config::config_path()
                            .ok_or_else(|| "Config path unavailable".to_string())
                            .and_then(|src| {
                                std::fs::copy(&src, &path)
                                    .map(|_| ())
                                    .map_err(|e| e.to_string())
                            }) {
                            Ok(_) => {
                                self.backup_status = format!("Exported to {}", path.display());
                                self.add_log(self.backup_status.clone());
                            }
                            Err(e) => {
                                self.backup_status = format!("Export failed: {e}");
                                self.add_log(self.backup_status.clone());
                            }
                        }
                    }
                }
                if secondary_button(
                    ui,
                    theme,
                    ICON_DOWNLOAD,
                    "Import Settings",
                    "Load settings from a previously exported file.",
                )
                .clicked()
                {
                    if let Some(path) = config::pick_config_file(false) {
                        match std::fs::read(&path)
                            .map_err(|e| e.to_string())
                            .and_then(|bytes| {
                                serde_json::from_slice::<AppConfig>(&bytes).map_err(|e| e.to_string())
                            }) {
                            Ok(mut cfg) => {
                                config::normalize_config(&mut cfg);
                                config::save_config(&cfg);
                                self.game_mode = cfg.game_mode;
                                self.disable_alt_tab = cfg.disable_alt_tab;
                                self.disable_alt_f4 = cfg.disable_alt_f4;
                                self.polling_rate = cfg.polling_rate;
                                self.eq_preset = cfg.eq_preset;
                                self.custom_eq_db = cfg.custom_eq_db;
                                self.eq_link_nearby = cfg.eq_link_nearby;
                                self.eq_custom_presets = cfg.eq_custom_presets;
                                self.new_eq_preset_name = selected_custom_preset_name(
                                    &self.eq_custom_presets,
                                    self.custom_eq_db,
                                );
                                self.soundbar_idle_mins = cfg.soundbar_idle_mins;
                                self.soundbar_power_saving = cfg.soundbar_power_saving;
                                self.kiyo_presets = cfg.kiyo_presets;
                                self.chroma_effect = cfg.chroma_effect;
                                self.chroma_color = cfg.chroma_color;
                                self.chroma_brightness = cfg.chroma_brightness;
                                self.chroma_wave_right = cfg.chroma_wave_right;
                                self.close_to_tray = cfg.close_to_tray;
                                self.preview_missing_devices = cfg.preview_missing_devices;
                                self.theme_mode = cfg.theme_mode;
                                self.color_mode = cfg.color_mode;
                                self.custom_accent = theme::parse_accent(&cfg.custom_accent);
                                self.chroma_enabled = cfg.chroma_enabled;
                                self.chroma_target = parse_chroma_target(&cfg.chroma_target);
                                self.log_collapsed = cfg.log_collapsed;
                                self.log_panel_height = clamp_log_panel_height(cfg.log_panel_height);
                                self.apply_saved_settings();
                                self.apply_appearance(ctx);
                                self.backup_status = format!("Imported from {}", path.display());
                                self.add_log(self.backup_status.clone());
                            }
                            Err(e) => {
                                self.backup_status = format!("Import failed: {e}");
                                self.add_log(self.backup_status.clone());
                            }
                        }
                    }
                }
            });
            if !self.backup_status.is_empty() {
                ui.add_space(6.0);
                note(ui, theme, &self.backup_status);
            }
        });
    }

    fn ensure_logo_texture(&mut self, ctx: &egui::Context) {
        if self.logo_tex.is_none() {
            self.logo_tex = Some(load_png_texture(
                ctx,
                "app-logo",
                include_bytes!("../assets/icon.png"),
            ));
        }
    }

    fn ensure_about_textures(&mut self, ctx: &egui::Context) {
        self.ensure_logo_texture(ctx);
        if self.github_tex.is_none() {
            self.github_tex = Some(load_png_texture(
                ctx,
                "about-github",
                include_bytes!("../assets/github.png"),
            ));
        }
        for person in ABOUT_CONTRIBUTORS {
            if self.about_avatars.contains_key(person.login) {
                continue;
            }
            let Some(path) = avatar_cache_path(person.login) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if let Some(tex) = try_load_image_texture(ctx, &format!("about-{}", person.login), &bytes)
            {
                self.about_avatars.insert(person.login.to_string(), tex);
            }
        }
    }

    fn about_sender(&mut self) -> Sender<AboutEvent> {
        if let Some(tx) = self.about_tx.clone() {
            return tx;
        }
        let (tx, rx) = mpsc::channel();
        self.about_tx = Some(tx.clone());
        self.about_rx = Some(rx);
        tx
    }

    fn start_about_fetch(&mut self) {
        if self.about_fetch_started {
            return;
        }
        self.about_fetch_started = true;
        let tx = self.about_sender();
        thread::spawn(move || {
            if let Some((sha, message, date)) = fetch_about_commit() {
                let _ = tx.send(AboutEvent::Repo { sha, message, date });
            }
        });
        for person in ABOUT_CONTRIBUTORS {
            let tx = self.about_sender();
            let login = person.login.to_string();
            thread::spawn(move || {
                if let Some(bytes) = fetch_github_avatar(&login) {
                    let _ = tx.send(AboutEvent::Avatar { login, bytes });
                }
            });
        }
    }

    fn poll_about_fetch(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.about_rx.as_ref() else {
            return;
        };
        while let Ok(event) = rx.try_recv() {
            match event {
                AboutEvent::Repo { sha, message, date } => {
                    self.about_commit_full = sha.clone();
                    self.about_commit_sha = sha.chars().take(7).collect();
                    self.about_commit_msg = message;
                    self.about_push_date = date;
                }
                AboutEvent::Avatar { login, bytes } => {
                    if let Some(tex) =
                        try_load_image_texture(ctx, &format!("about-{login}"), &bytes)
                    {
                        save_avatar_cache(&login, &bytes);
                        self.about_avatars.insert(login, tex);
                    }
                }
                AboutEvent::Release(status) => {
                    self.about_update_status = status;
                    self.about_checking_update = false;
                }
            }
            ctx.request_repaint();
        }
    }

    fn check_about_updates(&mut self, ctx: &egui::Context) {
        if self.about_checking_update {
            return;
        }
        self.about_checking_update = true;
        self.about_update_status = "Checking GitHub for a newer RazerControl".to_string();
        let tx = self.about_sender();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let status = match fetch_latest_release() {
                Ok(Some((tag, url))) => {
                    let latest = tag.trim_start_matches(['v', 'V']);
                    if version_newer(latest, env!("CARGO_PKG_VERSION")) {
                        let _ = Command::new("cmd").args(["/C", "start", "", &url]).spawn();
                        format!("RazerControl {latest} is available. Opening the GitHub release.")
                    } else {
                        format!(
                            "RazerControl {} is up to date.",
                            env!("CARGO_PKG_VERSION")
                        )
                    }
                }
                Ok(None) => "No GitHub release is published yet.".to_string(),
                Err(err) => err,
            };
            let _ = tx.send(AboutEvent::Release(status));
            ctx.request_repaint();
        });
    }

    fn ui_about(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.ensure_about_textures(ctx);
        self.start_about_fetch();
        let theme = self.theme;
        let logo = self.logo_tex.clone();
        let github = self.github_tex.clone();
        let avatars = self.about_avatars.clone();
        let clone_ssh = std::cell::Cell::new(self.about_clone_ssh);
        let show_icons = std::cell::Cell::new(self.about_show_icons);
        let commit_sha = self.about_commit_sha.clone();
        let commit_full = self.about_commit_full.clone();
        let commit_msg = self.about_commit_msg.clone();
        let push_date = self.about_push_date.clone();
        let update_status = self.about_update_status.clone();
        let checking_update = self.about_checking_update;
        let clone_url = if clone_ssh.get() {
            "git@github.com:JiveTurkey80/RazerControl.git"
        } else {
            "https://github.com/JiveTurkey80/RazerControl.git"
        };
        let check_updates = std::cell::Cell::new(false);
        let open_url = std::cell::RefCell::new(None::<(String, String)>);
        let copy_clone = std::cell::Cell::new(false);

        card_frame(theme).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (icon_rect, _) =
                    ui.allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::hover());
                if let Some(logo) = logo.as_ref() {
                    ui.painter().image(
                        logo.id(),
                        icon_rect,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                let actions_w = 168.0;
                let copy_w = (ui.available_width() - actions_w - 16.0).max(220.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(copy_w, 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_min_width(copy_w);
                        ui.label(
                            egui::RichText::new("RazerControl")
                                .font(egui::FontId::new(22.0, egui::FontFamily::Name("Bold".into())))
                                .color(theme.text),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            about_pill(
                                ui,
                                theme.accent_soft_strong,
                                theme.accent,
                                concat!("V", env!("CARGO_PKG_VERSION")),
                                concat!("RazerControl version ", env!("CARGO_PKG_VERSION"), "."),
                            );
                            about_pill(
                                ui,
                                theme.success_soft,
                                theme.success,
                                "MIT",
                                "RazerControl is released under the MIT license.",
                            );
                            about_pill(
                                ui,
                                theme.surface_hover,
                                theme.text,
                                "Rust · egui",
                                "The Windows app is Rust with an egui window.",
                            );
                        });
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(
                                "Native Windows utility for Razer peripheral controls without Synapse.",
                            )
                            .size(13.0)
                            .color(theme.muted),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(RAZER_NOTICE)
                                    .size(13.0)
                                    .color(theme.muted),
                            )
                            .wrap(),
                        );
                        if !update_status.is_empty() {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(&update_status)
                                    .size(13.0)
                                    .color(theme.text),
                            );
                        }
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(actions_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(actions_w);
                        ui.set_max_width(actions_w);
                        ui.spacing_mut().item_spacing.y = 8.0;
                        let update_label = if checking_update {
                            "Checking..."
                        } else {
                            "Check for Updates"
                        };
                        if ui
                            .add_enabled_ui(!checking_update, |ui| {
                                primary_button_wide(
                                    ui,
                                    theme,
                                    ICON_REFRESH,
                                    update_label,
                                    "Check GitHub for a newer RazerControl release.",
                                )
                            })
                            .inner
                            .clicked()
                        {
                            check_updates.set(true);
                        }
                        if let Some(texture) = github.as_ref() {
                            if secondary_button_texture(
                                ui,
                                theme,
                                texture,
                                "GitHub",
                                "Open the Git repository on GitHub.",
                                true,
                            )
                            .clicked()
                            {
                                open_url.replace(Some((
                                    REPO_URL.to_string(),
                                    "GitHub repository".to_string(),
                                )));
                            }
                        }
                        if secondary_button_wide(
                            ui,
                            theme,
                            ICON_BUG_REPORT,
                            "Report Issue",
                            "Open a new issue on GitHub.",
                        )
                        .clicked()
                        {
                            open_url.replace(Some((
                                format!("{REPO_URL}/issues/new"),
                                "GitHub issue".to_string(),
                            )));
                        }
                    },
                );
            });
        });

        card_gap(ui);
        responsive_card_pair(ui, "about_cards", |col, left, min_height| {
            if !left {
                return card_height_ex(
                    col,
                    theme,
                    CardMark::Glyph(ICON_DESCRIPTION),
                    "License",
                    min_height,
                    |ui| {
                        about_pill(
                            ui,
                            theme.success_soft,
                            theme.success,
                            "MIT",
                            "RazerControl is released under the MIT license.",
                        );
                    },
                    |ui| {
                        if about_link(
                            ui,
                            theme,
                            "LICENSE on GitHub",
                            "Open the MIT license file on GitHub.",
                        )
                        .clicked()
                        {
                            open_url.replace(Some((
                                format!("{REPO_URL}/blob/main/LICENSE"),
                                "GitHub license".to_string(),
                            )));
                        }
                    },
                    |ui| {
                        ui.label(
                            egui::RichText::new("Copyright (c) 2026 Ryan (JiveTurkey80)")
                                .size(13.0)
                                .color(theme.muted),
                        );
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(RAZER_NOTICE)
                                    .size(13.0)
                                    .color(theme.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(10.0);
                        egui::Frame::none()
                            .fill(theme.inset)
                            .stroke(egui::Stroke::new(1.0_f32, theme.border))
                            .rounding(8.0)
                            .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                            .show(ui, |ui| {
                                ui.set_min_height(180.0);
                                ui.set_max_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .max_height(280.0)
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(include_str!("../LICENSE"))
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(theme.muted),
                                            )
                                            .wrap(),
                                        );
                                    });
                            });
                    },
                );
            }
            card_height_ex(
                col,
                theme,
                github
                    .as_ref()
                    .map(CardMark::Texture)
                    .unwrap_or(CardMark::None),
                "Repository",
                min_height,
                |_| {},
                |ui| {
                    if small_secondary_button(
                        ui,
                        theme,
                        ICON_BUG_REPORT,
                        "Issues",
                        "Open the issue tracker on GitHub.",
                    )
                    .clicked()
                    {
                        open_url.replace(Some((
                            format!("{REPO_URL}/issues"),
                            "GitHub issues".to_string(),
                        )));
                    }
                    ui.add_space(8.0);
                    if small_secondary_button(
                        ui,
                        theme,
                        ICON_COMMIT,
                        "Commits",
                        "Open the commit history on GitHub.",
                    )
                    .clicked()
                    {
                        open_url.replace(Some((
                            format!("{REPO_URL}/commits/main"),
                            "GitHub commits".to_string(),
                        )));
                    }
                },
                |ui| {
                    let row_w = ui.available_width();
                    ui.horizontal_wrapped(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2((row_w - 150.0).clamp(120.0, row_w), 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                muted_caption(ui, theme, "Remote");
                                if about_link(
                                    ui,
                                    theme,
                                    REPO_SLUG,
                                    "Open the Git repository on GitHub.",
                                )
                                .clicked()
                                {
                                    open_url.replace(Some((
                                        REPO_URL.to_string(),
                                        "GitHub repository".to_string(),
                                    )));
                                }
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if about_pill_icon(
                                ui,
                                theme.surface_hover,
                                theme.text,
                                "main",
                                ICON_ACCOUNT_TREE,
                                "Open the main branch on GitHub.",
                            )
                            .clicked()
                            {
                                open_url.replace(Some((
                                    format!("{REPO_URL}/tree/main"),
                                    "GitHub main branch".to_string(),
                                )));
                            }
                            about_pill(
                                ui,
                                theme.accent_soft_strong,
                                theme.accent,
                                "Public",
                                "Anyone can clone this repository.",
                            );
                        });
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if chip(
                            ui,
                            theme,
                            !clone_ssh.get(),
                            "HTTPS",
                            "Show the HTTPS clone URL.",
                        ) {
                            clone_ssh.set(false);
                        }
                        if chip(
                            ui,
                            theme,
                            clone_ssh.get(),
                            "SSH",
                            "Show the SSH clone URL.",
                        ) {
                            clone_ssh.set(true);
                        }
                    });
                    ui.add_space(10.0);
                    let shown_clone = if clone_ssh.get() {
                        "git@github.com:JiveTurkey80/RazerControl.git"
                    } else {
                        "https://github.com/JiveTurkey80/RazerControl.git"
                    };
                    ui.horizontal(|ui| {
                        let copy_w = 78.0;
                        let url_slot = (ui.available_width() - copy_w - 8.0).max(40.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(url_slot, 28.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(url_slot);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(shown_clone)
                                            .monospace()
                                            .size(12.0)
                                            .color(theme.text),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                        if ghost_small_button(
                            ui,
                            theme,
                            ICON_CONTENT_COPY,
                            "Copy",
                            "Copy the clone URL.",
                        )
                        .clicked()
                        {
                            copy_clone.set(true);
                        }
                    });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        let push_w = 108.0;
                        ui.allocate_ui_with_layout(
                            egui::vec2((ui.available_width() - push_w - 12.0).max(80.0), 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                muted_caption(ui, theme, "Latest commit");
                                ui.horizontal(|ui| {
                                    if about_link(
                                        ui,
                                        theme,
                                        &commit_sha,
                                        "Open this commit on GitHub.",
                                    )
                                    .clicked()
                                    {
                                        open_url.replace(Some((
                                            format!("{REPO_URL}/commit/{commit_full}"),
                                            "GitHub commit".to_string(),
                                        )));
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&commit_msg)
                                                .size(13.0)
                                                .color(theme.muted),
                                        )
                                        .wrap(),
                                    );
                                });
                            },
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(push_w, 0.0),
                            egui::Layout::top_down(egui::Align::RIGHT),
                            |ui| {
                                muted_caption(ui, theme, "Last push");
                                ui.label(
                                    egui::RichText::new(&push_date)
                                        .size(13.0)
                                        .color(theme.text),
                                );
                            },
                        );
                    });
                    sub_heading(ui, theme, "Contributors");
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(16.0, 8.0);
                        for person in ABOUT_CONTRIBUTORS {
                            let avatar = avatars.get(person.login);
                            if person_link(
                                ui,
                                theme,
                                avatar,
                                person.name,
                                &format!("Open {}'s GitHub page.", person.name),
                            )
                            .clicked()
                            {
                                open_url.replace(Some((
                                    person.url.to_string(),
                                    person.name.to_string(),
                                )));
                            }
                        }
                    });
                },
            )
        });

        card_gap(ui);
        card_plain(ui, theme, "Open-Source Libraries", |ui| {
            let rust_count = ABOUT_LIBS.iter().filter(|lib| lib.4 == "rust").count();
            let icon_count = ABOUT_LIBS.iter().filter(|lib| lib.4 == "icons").count();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if chip(
                    ui,
                    theme,
                    !show_icons.get(),
                    &format!("Rust Crates ({rust_count})"),
                    "Show the Rust crates used by this app.",
                ) {
                    show_icons.set(false);
                }
                if chip(
                    ui,
                    theme,
                    show_icons.get(),
                    &format!("Icons ({icon_count})"),
                    "Show the icon font used by this app.",
                ) {
                    show_icons.set(true);
                }
            });
            ui.add_space(12.0);
            let kind = if show_icons.get() { "icons" } else { "rust" };
            egui::Frame::none()
                .stroke(egui::Stroke::new(1.0_f32, theme.border))
                .rounding(8.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_max_width(ui.available_width());
                    egui::Frame::none()
                        .fill(theme.inset)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            about_lib_row(ui, theme, None, "Library", "Version", "License", true);
                        });
                    for (name, version, license, url, lib_kind) in ABOUT_LIBS {
                        if *lib_kind != kind {
                            continue;
                        }
                        ui.painter().hline(
                            ui.max_rect().x_range(),
                            ui.cursor().top(),
                            egui::Stroke::new(1.0_f32, theme.border),
                        );
                        if about_lib_row(
                            ui,
                            theme,
                            Some((*name, *url)),
                            name,
                            version,
                            license,
                            false,
                        ) {
                            open_url.replace(Some((url.to_string(), name.to_string())));
                        }
                    }
                });
        });

        self.about_clone_ssh = clone_ssh.get();
        self.about_show_icons = show_icons.get();
        if copy_clone.get() {
            ctx.copy_text(clone_url.to_string());
            self.add_log("Copied clone URL.".to_string());
        }
        if check_updates.get() {
            self.check_about_updates(ctx);
        }
        if let Some((url, label)) = open_url.into_inner() {
            self.open_windows_uri(&url, &label);
        }
    }
}

fn page_icon(tab: Tab) -> char {
    match tab {
        Tab::Keyboard => ICON_KEYBOARD,
        Tab::Audio => ICON_SPEAKER,
        Tab::Mic => ICON_MIC,
        Tab::Webcam => ICON_VIDEOCAM,
        Tab::Chroma => ICON_PALETTE,
        Tab::Settings => ICON_SETTINGS,
        Tab::About => ICON_INFO,
    }
}

fn page_title(tab: Tab) -> &'static str {
    match tab {
        Tab::Keyboard => "BlackWidow V3",
        Tab::Audio => "Audio",
        Tab::Mic => "Seiren V3 Mini",
        Tab::Webcam => "Kiyo X",
        Tab::Chroma => "Chroma RGB",
        Tab::Settings => "Settings",
        Tab::About => "About RazerControl",
    }
}

fn page_subtitle(tab: Tab) -> &'static str {
    match tab {
        Tab::Keyboard => "Game Mode, polling rate, and Windows keyboard settings",
        Tab::Audio => "Leviathan V2 X, Kraken Ultimate, Base Station V2, and Windows output",
        Tab::Mic => "Gain, mute, and Windows recording settings",
        Tab::Webcam => "Hardware camera controls and saved profiles",
        Tab::Chroma => "Optional lighting control. The app remembers whether it was on or off",
        Tab::Settings => "Startup, tray, appearance, and backup",
        Tab::About => "Version, source repository, license, and open-source libraries",
    }
}

const ABOUT_CONTRIBUTORS: &[AboutContributorStatic] = &[
    AboutContributorStatic {
        login: "JiveTurkey80",
        name: "Ryan",
        url: "https://github.com/JiveTurkey80",
    },
    AboutContributorStatic {
        login: "joseamirandavelez",
        name: "José Miranda",
        url: "https://github.com/joseamirandavelez",
    },
];

struct AboutContributorStatic {
    login: &'static str,
    name: &'static str,
    url: &'static str,
}

const ABOUT_LIBS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "eframe",
        "0.29.1",
        "MIT OR Apache-2.0",
        "https://github.com/emilk/egui",
        "rust",
    ),
    (
        "egui",
        "0.29.1",
        "MIT OR Apache-2.0",
        "https://github.com/emilk/egui",
        "rust",
    ),
    (
        "hidapi",
        "2.6.7",
        "MIT",
        "https://github.com/ruabmbua/hidapi-rs",
        "rust",
    ),
    (
        "image",
        "0.25.10",
        "MIT OR Apache-2.0",
        "https://github.com/image-rs/image",
        "rust",
    ),
    (
        "serde",
        "1.0.229",
        "MIT OR Apache-2.0",
        "https://github.com/serde-rs/serde",
        "rust",
    ),
    (
        "serde_json",
        "1.0.157",
        "MIT OR Apache-2.0",
        "https://github.com/serde-rs/json",
        "rust",
    ),
    (
        "windows",
        "0.58.0",
        "MIT OR Apache-2.0",
        "https://github.com/microsoft/windows-rs",
        "rust",
    ),
    (
        "material-symbols",
        "Outlined",
        "Apache-2.0",
        "https://github.com/google/material-design-icons",
        "icons",
    ),
];

fn app_icon() -> egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("Could not read assets/icon.png")
        .into_rgba8();
    egui::IconData {
        rgba: image.as_raw().clone(),
        width: image.width(),
        height: image.height(),
    }
}

fn load_png_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> egui::TextureHandle {
    try_load_image_texture(ctx, name, bytes)
        .unwrap_or_else(|| panic!("Could not read {name}"))
}

fn try_load_image_texture(
    ctx: &egui::Context,
    name: &str,
    bytes: &[u8],
) -> Option<egui::TextureHandle> {
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

fn avatar_cache_path(login: &str) -> Option<PathBuf> {
    let dir = config::config_path()?.parent()?.join("avatars");
    Some(dir.join(login))
}

fn save_avatar_cache(login: &str, bytes: &[u8]) {
    let Some(path) = avatar_cache_path(login) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, bytes);
}

fn fetch_github_avatar(login: &str) -> Option<Vec<u8>> {
    github_get_bytes(&format!("https://github.com/{login}.png?size=96")).ok()
}

fn github_get(url: &str) -> Result<String, String> {
    let output = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--connect-timeout",
            "5",
            "--max-time",
            "12",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: RazerControl",
            url,
        ])
        .output()
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    if !output.status.success() {
        return Err("GitHub did not return a release.".to_string());
    }
    String::from_utf8(output.stdout).map_err(|e| format!("GitHub sent unreadable data: {e}"))
}

fn github_get_bytes(url: &str) -> Result<Vec<u8>, String> {
    let output = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--connect-timeout",
            "5",
            "--max-time",
            "12",
            "-H",
            "User-Agent: RazerControl",
            url,
        ])
        .output()
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("GitHub did not return an avatar.".to_string());
    }
    Ok(output.stdout)
}

fn fetch_about_commit() -> Option<(String, String, String)> {
    let body = github_get(&format!(
        "https://api.github.com/repos/{REPO_SLUG}/commits/main"
    ))
    .ok()?;
    let value: serde_json::Value = serde_json::from_str(&body).ok()?;
    let sha = value.get("sha")?.as_str()?.to_string();
    let message = value
        .pointer("/commit/message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    let date = value
        .pointer("/commit/committer/date")
        .and_then(|v| v.as_str())
        .map(format_github_date)
        .unwrap_or_else(|| "Dec 23, 2026".to_string());
    Some((sha, message, date))
}

fn fetch_latest_release() -> Result<Option<(String, String)>, String> {
    let output = Command::new("curl.exe")
        .args([
            "-sSL",
            "--connect-timeout",
            "5",
            "--max-time",
            "12",
            "-o",
            "-",
            "-w",
            "\n%{http_code}",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: RazerControl",
            &format!("https://api.github.com/repos/{REPO_SLUG}/releases/latest"),
        ])
        .output()
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, code) = text
        .rsplit_once('\n')
        .ok_or_else(|| "GitHub sent an empty release reply.".to_string())?;
    if code.trim() == "404" {
        return Ok(None);
    }
    if code.trim() != "200" {
        return Err(format!("GitHub returned {}.", code.trim()));
    }
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("GitHub sent a release RazerControl could not read: {e}"))?;
    let tag = value
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let url = value
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(&format!("{REPO_URL}/releases"))
        .to_string();
    if tag.is_empty() {
        Ok(None)
    } else {
        Ok(Some((tag, url)))
    }
}

fn format_github_date(iso: &str) -> String {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = iso.get(..10).unwrap_or(iso);
    let mut parts = date.split('-');
    let year = parts.next().unwrap_or("2026");
    let month = parts
        .next()
        .and_then(|m| m.parse::<usize>().ok())
        .and_then(|m| months.get(m.saturating_sub(1)))
        .copied()
        .unwrap_or("Dec");
    let day = parts.next().unwrap_or("23").trim_start_matches('0');
    format!("{month} {day}, {year}")
}

fn version_newer(latest: &str, current: &str) -> bool {
    let parse = |value: &str| {
        value
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    parse(latest) > parse(current)
}

fn about_lib_text_width(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.fonts(|fonts| {
        fonts
            .layout_no_wrap(
                text.to_string(),
                egui::FontId::new(size, egui::FontFamily::Proportional),
                egui::Color32::WHITE,
            )
            .size()
            .x
    })
}

fn about_lib_row(
    ui: &mut egui::Ui,
    theme: Theme,
    link_target: Option<(&str, &str)>,
    name: &str,
    version: &str,
    license: &str,
    header: bool,
) -> bool {
    let _ = link_target;
    let mut clicked = false;
    let width = ui.available_width().max(1.0);
    let height = if header { 32.0 } else { 38.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let pad = 16.0;
    let gap = 12.0;
    let version_col = about_lib_text_width(ui, "Version", 12.0)
        .max(about_lib_text_width(ui, "1.0.229", 12.0))
        .max(about_lib_text_width(ui, "Outlined", 12.0));
    let license_col = about_lib_text_width(ui, "License", 12.0)
        .max(about_lib_text_width(ui, "MIT OR Apache-2.0", 12.0));
    let license_x = (rect.right() - pad - license_col).max(rect.left() + pad);
    let version_x = (license_x - gap - version_col).max(rect.left() + pad);
    let name_x = rect.left() + pad;
    let name_max = (version_x - gap - name_x).max(24.0);
    let name_color = if header { theme.muted } else { theme.accent };
    let name_font = if header {
        egui::FontId::new(12.0, egui::FontFamily::Name("Semibold".into()))
    } else {
        egui::FontId::new(13.0, egui::FontFamily::Name("Semibold".into()))
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let name_galley = painter.layout_no_wrap(name.to_string(), name_font, name_color);
    let name_pos = egui::pos2(name_x, rect.center().y - name_galley.size().y / 2.0);
    let name_size = egui::vec2(name_galley.size().x.min(name_max), name_galley.size().y);
    painter.galley(name_pos, name_galley.clone(), name_color);
    if !header {
        let name_rect = egui::Rect::from_min_size(name_pos, name_size);
        let response = ui.interact(
            name_rect,
            ui.id().with(name),
            egui::Sense::click(),
        );
        if response.hovered() {
            painter.hline(
                name_rect.x_range(),
                name_rect.bottom() - 1.0,
                egui::Stroke::new(1.0_f32, theme.accent),
            );
        }
        let response = response.on_hover_text(format!("Open the {name} repository."));
        clicked = response.clicked();
    }
    painter.text(
        egui::pos2(version_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        version,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        theme.muted,
    );
    painter.text(
        egui::pos2(license_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        license,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        theme.muted,
    );
    clicked
}

fn claim_instance_mutex(name: PCWSTR) -> Result<HANDLE, bool> {
    unsafe {
        SetLastError(WIN32_ERROR(0));
        match CreateMutexW(None, true, name) {
            Ok(handle) if GetLastError() == ERROR_ALREADY_EXISTS => {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
                Err(true)
            }
            Ok(handle) => Ok(handle),
            Err(_) => Err(false),
        }
    }
}

fn activate_existing_instance() {
    unsafe {
        for (class_name, window_name) in [
            (w!("RazerControlTrayClass"), w!("RazerControlTray")),
            (w!("RazerFuncCtrlTrayClass"), w!("RazerFuncCtrlTray")),
        ] {
            if let Ok(tray_hwnd) = FindWindowW(class_name, window_name) {
                if !tray_hwnd.0.is_null() {
                    let _ = PostMessageW(
                        tray_hwnd,
                        WM_COMMAND,
                        WPARAM(tray::ID_TRAY_SHOW),
                        LPARAM(0),
                    );
                    return;
                }
            }
        }
        for title in [
            w!("RazerControl"),
            w!("Razer Functional Control (No RGB)"),
            w!("Razer Functional Control"),
        ] {
            if let Ok(hwnd) = FindWindowW(None, title) {
                if !hwnd.0.is_null() {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                    return;
                }
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    // Keep both names so a renamed build and the older exe cannot run together.
    let _instance_mutexes = {
        let mut claimed = Vec::new();
        let mut already_running = false;
        for name in [
            w!("Local\\RazerControlSingleInstanceMutex"),
            w!("Local\\RazerFuncCtrlSingleInstanceMutex"),
        ] {
            match claim_instance_mutex(name) {
                Ok(handle) => claimed.push(handle),
                Err(_) => already_running = true,
            }
        }
        if already_running {
            activate_existing_instance();
            return Ok(());
        }
        claimed
    };

    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open("crash.log")
        {
            let _ = writeln!(file, "PANIC: {info}");
        }
    }));

    let start_minimized = std::env::args().any(|a| a == "--minimized");

    // Initialize devices, apply saved HID/audio/camera/game-mode settings, and start the tray
    // BEFORE creating any OpenGL/eframe window. When launched with --minimized, we park at 0% CPU
    // and ~5 MB RAM until the user actually opens the window from the tray.
    let app = RazerControlApp::default();
    tray::init_tray();
    if start_minimized {
        tray::wait_until_open_requested();
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 760.0])
            .with_min_inner_size([780.0, 520.0])
            .with_icon(app_icon())
            .with_visible(true),
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| {
            app.theme.apply(&cc.egui_ctx);
            tray::attach_egui_ctx(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}
