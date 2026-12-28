use serde::{Deserialize, Serialize};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

static CONFIG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PollingRate {
    Hz125,
    Hz500,
    Hz1000,
}

impl Default for PollingRate {
    fn default() -> Self {
        Self::Hz1000
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EqPreset {
    Flat,
    Game,
    Movie,
    Music,
    Custom,
}

impl Default for EqPreset {
    fn default() -> Self {
        Self::Game
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChromaEffect {
    Off,
    Static,
    Breathing,
    Spectrum,
    Wave,
    Reactive,
}

impl Default for ChromaEffect {
    fn default() -> Self {
        Self::Static
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedCameraProp {
    pub label: String,
    pub value: i32,
    pub is_auto: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct KiyoPreset {
    pub name: String,
    pub props: Vec<SavedCameraProp>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EqCustomPreset {
    pub name: String,
    pub bands: [i8; 10],
}

pub const EQ_DB_MIN: i8 = -10;
pub const EQ_DB_MAX: i8 = 10;

/// Leviathan V2 X custom EQ is -10 dB to +10 dB. Flat is hardware level 5.
pub fn clamp_eq_db(db: i8) -> i8 {
    db.clamp(EQ_DB_MIN, EQ_DB_MAX)
}

pub fn eq_level(db: i8) -> u8 {
    ((clamp_eq_db(db) as i16 + 10) / 2) as u8
}

pub fn clamp_eq_bands(bands: &mut [i8; 10]) {
    for band in bands {
        *band = clamp_eq_db(*band);
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub game_mode: bool,
    pub disable_alt_tab: bool,
    pub disable_alt_f4: bool,
    pub polling_rate: PollingRate,

    pub eq_preset: EqPreset,
    pub custom_eq_db: [i8; 10],
    pub eq_link_nearby: bool,
    pub eq_custom_presets: Vec<EqCustomPreset>,
    pub soundbar_idle_mins: u16,
    pub soundbar_power_saving: bool,

    pub kiyo_presets: Vec<KiyoPreset>,

    pub chroma_enabled: bool,
    pub chroma_target: String,
    pub chroma_effect: ChromaEffect,
    pub chroma_color: [u8; 3],
    pub chroma_brightness: u8,
    pub chroma_wave_right: bool,

    pub close_to_tray: bool,
    pub preview_missing_devices: bool,
    pub theme_mode: String,
    pub color_mode: String,
    pub custom_accent: String,

    pub log_collapsed: bool,
    pub log_panel_height: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            game_mode: false,
            disable_alt_tab: false,
            disable_alt_f4: false,
            polling_rate: PollingRate::Hz1000,
            eq_preset: EqPreset::Game,
            custom_eq_db: [0; 10],
            eq_link_nearby: false,
            eq_custom_presets: Vec::new(),
            soundbar_idle_mins: 15,
            soundbar_power_saving: true,
            kiyo_presets: Vec::new(),
            chroma_enabled: false,
            chroma_target: "all".to_string(),
            chroma_effect: ChromaEffect::Static,
            chroma_color: [68, 214, 44],
            chroma_brightness: 100,
            chroma_wave_right: true,
            close_to_tray: true,
            preview_missing_devices: false,
            theme_mode: "system".to_string(),
            color_mode: "system".to_string(),
            custom_accent: "#0078d4".to_string(),
            log_collapsed: false,
            log_panel_height: 148.0,
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("RazerControl").join("config.json"))
}

fn legacy_config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("razer-func-ctrl").join("config.json"))
}

pub fn normalize_config(cfg: &mut AppConfig) {
    clamp_eq_bands(&mut cfg.custom_eq_db);
    for preset in &mut cfg.eq_custom_presets {
        clamp_eq_bands(&mut preset.bands);
    }
    cfg.chroma_brightness = cfg.chroma_brightness.min(100);
    if cfg.chroma_target.trim().is_empty() {
        cfg.chroma_target = "all".to_string();
    }
    if !cfg.log_panel_height.is_finite() {
        cfg.log_panel_height = 148.0;
    }
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_file_name("config.json.bak")
}

fn temp_path(path: &Path) -> PathBuf {
    path.with_file_name("config.json.tmp")
}

fn parse_config_bytes(bytes: &[u8]) -> Option<AppConfig> {
    let mut cfg: AppConfig = serde_json::from_slice(bytes).ok()?;
    normalize_config(&mut cfg);
    Some(cfg)
}

fn read_config_file(path: &Path) -> Option<AppConfig> {
    let bytes = fs::read(path).ok()?;
    parse_config_bytes(&bytes)
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

fn replace_file(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    let tmp_w = wide_path(tmp);
    let dest_w = wide_path(dest);
    unsafe {
        MoveFileExW(
            PCWSTR(tmp_w.as_ptr()),
            PCWSTR(dest_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }
}

pub fn load_config() -> AppConfig {
    let (cfg, migrated) = {
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(path) = config_path() else {
            return AppConfig::default();
        };
        if let Some(cfg) = read_config_file(&path) {
            (cfg, false)
        } else if let Some(cfg) = read_config_file(&backup_path(&path)) {
            (cfg, false)
        } else if let Some(legacy) = legacy_config_path() {
            if let Some(cfg) = read_config_file(&legacy) {
                (cfg, true)
            } else if let Some(cfg) = read_config_file(&backup_path(&legacy)) {
                (cfg, true)
            } else {
                (AppConfig::default(), false)
            }
        } else {
            (AppConfig::default(), false)
        }
    };
    if migrated {
        save_config(&cfg);
    }
    cfg
}

pub fn save_config(cfg: &AppConfig) {
    let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(path) = config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut cfg = cfg.clone();
    normalize_config(&mut cfg);
    let Ok(json) = serde_json::to_string_pretty(&cfg) else {
        return;
    };
    let tmp = temp_path(&path);
    if fs::write(&tmp, json).is_err() {
        return;
    }
    if path.exists() {
        let _ = fs::copy(&path, backup_path(&path));
    }
    if replace_file(&tmp, &path).is_err() {
        if let Ok(bytes) = fs::read(&tmp) {
            let _ = fs::write(&path, bytes);
        }
        let _ = fs::remove_file(&tmp);
    }
}

const RUN_SUBKEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: windows::core::PCWSTR = w!("RazerControl");
const LEGACY_RUN_VALUE_NAME: windows::core::PCWSTR = w!("RazerFuncCtrl");

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let exists = RegQueryValueExW(hkey, RUN_VALUE_NAME, None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_WRITE, &mut hkey)
            .ok()
            .map_err(|e| format!("Registry open failed: {e}"))?;

        let _ = RegDeleteValueW(hkey, LEGACY_RUN_VALUE_NAME);
        let res = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("current_exe failed: {e}"))?;
            let cmd = format!("\"{}\" --minimized", exe.display());
            let mut wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let byte_slice = std::slice::from_raw_parts(
                wide.as_mut_ptr() as *const u8,
                wide.len() * std::mem::size_of::<u16>(),
            );
            RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(byte_slice))
                .ok()
                .map_err(|e| format!("Registry write failed: {e}"))
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            Ok(())
        };

        let _ = RegCloseKey(hkey);
        res
    }
}

pub fn pick_config_file(save: bool) -> Option<PathBuf> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OPENFILENAMEW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
        OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    };

    let mut file = vec![0u16; 1024];
    let default_name: Vec<u16> = "razer-func-ctrl-config.json"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    if save {
        file[..default_name.len()].copy_from_slice(&default_name);
    }
    let filter: Vec<u16> = "JSON files\0*.json\0All files\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = if save {
        "Export Settings\0"
    } else {
        "Import Settings\0"
    }
    .encode_utf16()
    .collect();
    let def_ext: Vec<u16> = "json\0".encode_utf16().collect();

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        Flags: if save {
            OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST
        } else {
            OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST
        },
        ..Default::default()
    };

    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn).as_bool()
        } else {
            GetOpenFileNameW(&mut ofn).as_bool()
        }
    };
    if !ok {
        return None;
    }
    let len = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    if len == 0 {
        None
    } else {
        Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
    }
}
