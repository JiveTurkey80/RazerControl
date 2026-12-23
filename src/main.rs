#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod game_mode_hook;
mod tray;
mod win_audio;
mod win_camera;

use config::{AppConfig, ChromaEffect, EqPreset, KiyoPreset, PollingRate, SavedCameraProp};
use eframe::egui;
use hidapi::HidApi;
use std::fs::OpenOptions;
use std::io::Write;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use win_audio::{AudioEndpointState, AudioFlow};
use win_camera::KiyoXState;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW, WM_COMMAND,
};
use windows::core::w;

// Vendor & Product IDs
const RAZER_VID: u16 = 0x1532;
const PID_BLACKWIDOW_V3: u16 = 0x024E;
const PID_KRAKEN_ULTIMATE: u16 = 0x0527;
const PID_LEVIATHAN_V2X: u16 = 0x054A;
const PID_SEIREN_V3_MINI: u16 = 0x056A;
const PID_KIYO_X: u16 = 0x0E06;
const PID_BASE_STATION_V2: u16 = 0x0F20;

const TXID: u8 = 0x1F;
const APP_TITLE: &str = "Razer Functional Control (No RGB)";

const EQ_BAND_LABELS: [&str; 10] = [
    "31 Hz", "63 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz", "16 kHz",
];

// Single persistent HidApi instance protected by a global Mutex
static HID_API: OnceLock<Mutex<Result<HidApi, String>>> = OnceLock::new();

fn hid_api() -> &'static Mutex<Result<HidApi, String>> {
    HID_API.get_or_init(|| Mutex::new(HidApi::new().map_err(|e| format!("HID init error: {e}"))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Keyboard,
    Audio,
    Mic,
    Webcam,
    Chroma,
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

fn eq_byte(p: EqPreset) -> u8 {
    match p {
        EqPreset::Flat => 0x00,
        EqPreset::Game => 0x01,
        EqPreset::Movie => 0x02,
        EqPreset::Music => 0x03,
        EqPreset::Custom => 0x06,
    }
}

#[derive(Default)]
struct DeviceStatus {
    blackwidow: bool,
    leviathan: bool,
    kraken: bool,
    seiren_v3_mini: bool,
    kiyo_x: bool,
    base_station_v2: bool,
}

struct RazerControlApp {
    active_tab: Tab,
    status: DeviceStatus,
    log: Vec<String>,
    autostart: bool,

    // BlackWidow V3 state
    game_mode: bool,
    disable_alt_tab: bool,
    disable_alt_f4: bool,
    polling_rate: PollingRate,

    // Leviathan V2 X state
    leviathan_audio: AudioEndpointState,
    eq_preset: EqPreset,
    custom_eq_db: [i8; 10],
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

    // Chroma RGB state (always disabled on startup)
    chroma_enabled: bool,
    chroma_target: ChromaTarget,
    chroma_effect: ChromaEffect,
    chroma_color: [u8; 3],
    chroma_brightness: u8,
    chroma_wave_right: bool,
}

impl Default for RazerControlApp {
    fn default() -> Self {
        let cfg = config::load_config();
        let mut app = Self {
            active_tab: Tab::Keyboard,
            status: DeviceStatus::default(),
            log: vec!["Ready. Chroma RGB starts disabled on launch.".to_string()],
            autostart: config::is_autostart_enabled(),

            game_mode: cfg.game_mode,
            disable_alt_tab: cfg.disable_alt_tab,
            disable_alt_f4: cfg.disable_alt_f4,
            polling_rate: cfg.polling_rate,

            leviathan_audio: AudioEndpointState::default(),
            eq_preset: cfg.eq_preset,
            custom_eq_db: cfg.custom_eq_db,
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

            chroma_enabled: false,
            chroma_target: ChromaTarget::All,
            chroma_effect: cfg.chroma_effect,
            chroma_color: cfg.chroma_color,
            chroma_brightness: cfg.chroma_brightness,
            chroma_wave_right: cfg.chroma_wave_right,
        };
        app.refresh_devices();
        app.apply_saved_settings();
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

fn send_razer_command(
    pid: u16,
    preferred_interface: i32,
    report_id: u8,
    cmd_class: u8,
    cmd_id: u8,
    args: &[u8],
) -> Result<[u8; 91], String> {
    let mut guard = hid_api()
        .lock()
        .map_err(|_| "HID lock poisoned".to_string())?;
    let api = guard.as_mut().map_err(|e| e.clone())?;

    let _ = api.refresh_devices();
    let packet = build_razer_packet(report_id, cmd_class, cmd_id, args);

    let mut candidates: Vec<_> = api
        .device_list()
        .filter(|d| d.vendor_id() == RAZER_VID && d.product_id() == pid)
        .collect();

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
                    if let Err(e) = device.send_feature_report(&packet) {
                        last_err =
                            format!("Write failed (if {}): {e}", dev_info.interface_number());
                        break;
                    }

                    let mut resp = [0u8; 91];
                    let mut got_response = false;

                    for _poll in 0..6 {
                        thread::sleep(Duration::from_millis(45));
                        resp = [0u8; 91];
                        resp[0] = report_id;

                        match device.get_feature_report(&mut resp) {
                            Ok(_) => {
                                got_response = true;
                                if resp[1] != 0x01 && resp[1] != 0x00 {
                                    return Ok(resp);
                                }
                            }
                            Err(e) => {
                                last_err = format!(
                                    "Read failed (if {}): {e}",
                                    dev_info.interface_number()
                                );
                                got_response = false;
                                break;
                            }
                        }
                    }

                    if got_response && resp[1] == 0x02 {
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
            soundbar_idle_mins: self.soundbar_idle_mins,
            soundbar_power_saving: self.soundbar_power_saving,
            kiyo_presets: self.kiyo_presets.clone(),
            chroma_effect: self.chroma_effect,
            chroma_color: self.chroma_color,
            chroma_brightness: self.chroma_brightness,
            chroma_wave_right: self.chroma_wave_right,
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
                    args[1 + i] = (db + 12).clamp(0, 24) as u8;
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
    }

    fn add_log(&mut self, msg: String) {
        self.log.push(msg);
        if self.log.len() > 80 {
            self.log.remove(0);
        }
    }

    fn refresh_audio_endpoints(&mut self) {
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
        match win_camera::query_kiyo_x() {
            Ok(st) => self.kiyo_x = st,
            Err(e) => self.add_log(format!("Kiyo X query error: {e}")),
        }
    }

    fn refresh_devices(&mut self) {
        let mut s = DeviceStatus::default();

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
                Err(e) => self.add_log(format!("USB scan error: {e}")),
            },
            Err(_) => self.add_log("HID lock error.".to_string()),
        }

        self.refresh_audio_endpoints();
        self.refresh_camera();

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

        self.status = s;
        self.add_log("Scanned USB, Audio, and UVC Camera devices.".to_string());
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

    fn ui_audio_controls(
        &mut self,
        ui: &mut egui::Ui,
        device_match: &str,
        flow: AudioFlow,
        label: &str,
        state: &mut AudioEndpointState,
    ) {
        if !state.found {
            ui.label(format!(
                "{label}: Windows audio endpoint not currently active."
            ));
            return;
        }

        ui.horizontal(|ui| {
            let vol_resp = ui.add(
                egui::Slider::new(&mut state.volume_pct, 0.0..=100.0)
                    .step_by(1.0)
                    .suffix("%")
                    .text(label),
            );
            if vol_resp.changed() {
                if let Err(e) = win_audio::set_endpoint_volume(device_match, flow, state.volume_pct)
                {
                    self.add_log(format!("{label} volume error: {e}"));
                }
            }

            if ui.checkbox(&mut state.muted, "Mute").changed() {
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

        egui::TopBottomPanel::top("top_panel").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Razer Functional Control");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Refresh Devices").clicked() {
                        self.refresh_devices();
                    }
                    if ui
                        .checkbox(&mut self.autostart, "Start with Windows")
                        .changed()
                    {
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
                });
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let badge = |ui: &mut egui::Ui, name: &str, connected: bool| {
                    let color = if connected {
                        egui::Color32::from_rgb(68, 214, 44)
                    } else {
                        egui::Color32::GRAY
                    };
                    ui.colored_label(color, format!("● {name}"));
                };
                badge(ui, "BlackWidow V3", self.status.blackwidow);
                badge(ui, "Leviathan V2 X", self.status.leviathan);
                badge(ui, "Kraken Ultimate", self.status.kraken);
                badge(ui, "Seiren V3 Mini", self.status.seiren_v3_mini);
                badge(ui, "Kiyo X", self.status.kiyo_x);
                badge(ui, "Base Station V2", self.status.base_station_v2);
            });

            ui.add_space(6.0);
            let prev_tab = self.active_tab;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.active_tab, Tab::Keyboard, "BlackWidow V3");
                ui.selectable_value(
                    &mut self.active_tab,
                    Tab::Audio,
                    "Leviathan V2 X & Kraken",
                );
                ui.selectable_value(&mut self.active_tab, Tab::Mic, "Seiren V3 Mini");
                ui.selectable_value(&mut self.active_tab, Tab::Webcam, "Kiyo X");
                ui.selectable_value(&mut self.active_tab, Tab::Chroma, "Chroma RGB");
            });
            if self.active_tab != prev_tab
                && (self.active_tab == Tab::Audio || self.active_tab == Tab::Mic)
            {
                self.refresh_audio_endpoints();
            }
            ui.add_space(4.0);
        });

        egui::TopBottomPanel::bottom("log_panel")
            .resizable(true)
            .default_height(120.0)
            .show(ctx, |ui| {
                let status_str = if self.chroma_enabled {
                    "Chroma Enabled"
                } else {
                    "Chroma Disabled on Startup"
                };
                ui.label(format!("HID & Device Status Log ({status_str}):"));
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.log {
                            ui.monospace(line);
                        }
                    });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.active_tab {
                Tab::Keyboard => self.ui_keyboard(ui),
                Tab::Audio => self.ui_audio(ui),
                Tab::Mic => self.ui_mic(ui),
                Tab::Webcam => self.ui_webcam(ui),
                Tab::Chroma => self.ui_chroma(ui),
            });
        });
    }
}

impl RazerControlApp {
    fn ui_keyboard(&mut self, ui: &mut egui::Ui) {
        ui.heading("BlackWidow V3");
        ui.separator();

        if ui
            .checkbox(&mut self.game_mode, "Game Mode (Disable Windows Key)")
            .changed()
        {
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
            game_mode_hook::sync_hook(self.game_mode, self.disable_alt_tab, self.disable_alt_f4);
            self.save_cfg();
        }

        ui.indent("game_mode_opts", |ui| {
            ui.add_enabled_ui(self.game_mode, |ui| {
                if ui
                    .checkbox(&mut self.disable_alt_tab, "Disable Alt + Tab")
                    .changed()
                {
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
                if ui
                    .checkbox(&mut self.disable_alt_f4, "Disable Alt + F4")
                    .changed()
                {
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

        ui.add_space(10.0);
        ui.heading("Performance");
        ui.separator();

        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Polling Rate")
                .selected_text(polling_label(self.polling_rate))
                .show_ui(ui, |ui| {
                    for r in [PollingRate::Hz125, PollingRate::Hz500, PollingRate::Hz1000] {
                        ui.selectable_value(&mut self.polling_rate, r, polling_label(r));
                    }
                });

            if ui.button("Apply Polling Rate").clicked() {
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
                self.save_cfg();
            }
        });

        ui.add_space(8.0);
        if ui.button("Windows Keyboard Properties").clicked() {
            self.launch_cmd("control", &["keyboard"], "Windows Keyboard Properties");
        }

        ui.add_space(8.0);
        ui.label("Note: Keyboard lighting remains 100% controlled by RGBJunkie.");
    }

    fn ui_audio(&mut self, ui: &mut egui::Ui) {
        ui.heading("Default Playback Output Switcher");
        ui.separator();
        let current_out = self
            .default_playback_name
            .as_deref()
            .unwrap_or("Unknown");
        let is_lev = current_out.to_ascii_lowercase().contains("leviathan v2 x");
        let is_krk = current_out.to_ascii_lowercase().contains("kraken ultimate");
        ui.label(format!("Current Default Output: {current_out}"));
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(is_lev, "Use Leviathan V2 X")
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
            if ui
                .selectable_label(is_krk, "Use Kraken Ultimate")
                .clicked()
            {
                match win_audio::set_default_playback_device("Kraken Ultimate") {
                    Ok(name) => {
                        self.add_log(format!("Default output -> {name}"));
                        self.refresh_audio_endpoints();
                    }
                    Err(e) => self.add_log(format!("Switch output error: {e}")),
                }
            }
        });

        ui.add_space(10.0);
        ui.heading("Leviathan V2 X (USB HID Audio & Power)");
        ui.separator();

        let mut lev_state = self.leviathan_audio.clone();
        self.ui_audio_controls(
            ui,
            "Leviathan V2 X",
            AudioFlow::Render,
            "Output Volume",
            &mut lev_state,
        );
        self.leviathan_audio = lev_state;

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Hardware EQ Preset")
                .selected_text(eq_label(self.eq_preset))
                .show_ui(ui, |ui| {
                    for p in [
                        EqPreset::Flat,
                        EqPreset::Game,
                        EqPreset::Movie,
                        EqPreset::Music,
                        EqPreset::Custom,
                    ] {
                        ui.selectable_value(&mut self.eq_preset, p, eq_label(p));
                    }
                });

            if ui.button("Apply EQ Preset").clicked() {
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
                self.save_cfg();
            }
        });

        if self.eq_preset == EqPreset::Custom {
            ui.add_space(6.0);
            ui.group(|ui| {
                ui.label("Custom 10-Band Equalizer (-12 dB to +12 dB)");
                egui::Grid::new("leviathan_10band_eq")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        for (i, label) in EQ_BAND_LABELS.iter().enumerate() {
                            ui.label(*label);
                            ui.add(
                                egui::Slider::new(&mut self.custom_eq_db[i], -12..=12)
                                    .suffix(" dB"),
                            );
                            ui.end_row();
                        }
                    });
                ui.horizontal(|ui| {
                    if ui.button("Apply Custom 10-Band EQ").clicked() {
                        let mut args = [0u8; 11];
                        args[0] = 0x00;
                        for (i, &db) in self.custom_eq_db.iter().enumerate() {
                            args[1 + i] = (db + 12).clamp(0, 24) as u8;
                        }
                        self.exec_cmd(
                            "Leviathan Custom 10-Band EQ",
                            PID_LEVIATHAN_V2X,
                            0,
                            0x07,
                            0x08,
                            0x04,
                            &args,
                        );
                        self.save_cfg();
                    }
                    if ui.button("Reset Flat (0 dB)").clicked() {
                        self.custom_eq_db = [0; 10];
                        self.save_cfg();
                    }
                });
            });
        }

        ui.add_space(6.0);
        ui.add(
            egui::Slider::new(&mut self.soundbar_idle_mins, 0..=60)
                .text("Idle Timeout (min, 0 = Never)"),
        );
        ui.checkbox(&mut self.soundbar_power_saving, "Power Saving Mode");

        if ui.button("Apply Soundbar Power").clicked() {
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

        ui.add_space(12.0);
        ui.heading("Kraken Ultimate & Windows Audio");
        ui.separator();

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
            if ui.button("Windows Sound / Output Switcher").clicked() {
                self.open_windows_uri("ms-settings:sound", "Windows Sound Settings");
            }
            if ui.button("Volume Mixer").clicked() {
                self.open_windows_uri("ms-settings:apps-volume", "Volume Mixer");
            }
            if ui.button("Sound Control Panel (Spatial/Props)").clicked() {
                self.launch_cmd("control", &["mmsys.cpl"], "Sound Control Panel");
            }
        });

        ui.add_space(4.0);
        ui.small(
            "Note: THX Spatial Audio, Bass Boost, Voice Clarity, and Mic ANC EQ in Synapse \
             are Synapse software APO effects rather than USB HID hardware settings.",
        );

        ui.add_space(12.0);
        ui.heading("Base Station V2 Chroma (3.5mm DAC)");
        ui.separator();
        let mut bs_audio = self.base_station_audio.clone();
        self.ui_audio_controls(
            ui,
            "Base Station V2",
            AudioFlow::Render,
            "3.5mm DAC Volume",
            &mut bs_audio,
        );
        self.base_station_audio = bs_audio;
    }

    fn ui_mic(&mut self, ui: &mut egui::Ui) {
        ui.heading("Razer Seiren V3 Mini");
        ui.separator();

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
            if ui.button("Refresh Mic State").clicked() {
                self.refresh_audio_endpoints();
                self.add_log("Refreshed Seiren V3 Mini Windows audio state.".to_string());
            }
            if ui
                .button("Recording Properties (Sample Rate / Low-Freq Filter)")
                .clicked()
            {
                self.launch_cmd(
                    "control",
                    &["mmsys.cpl,,1"],
                    "Windows Sound Recording Properties",
                );
            }
            if ui.button("Windows Sound Settings").clicked() {
                self.open_windows_uri("ms-settings:sound", "Windows Sound Settings");
            }
        });

        ui.add_space(8.0);
        ui.small(
            "Note: The top Tap-to-Mute capacitive sensor toggles Windows mute directly on the \
             microphone. Sample/bit rate (up to 96 kHz / 24-bit) and Low Frequency Protection are \
             configured in Recording Properties. Stream Mix is a Synapse software mixer feature.",
        );
    }

    fn ui_webcam(&mut self, ui: &mut egui::Ui) {
        ui.heading("Razer Kiyo X (UVC Hardware Controls)");
        ui.separator();

        if !self.kiyo_x.found {
            ui.label("Razer Kiyo X not detected via Windows DirectShow video capture.");
            if ui.button("Rescan Camera").clicked() {
                self.refresh_camera();
            }
            return;
        }

        ui.horizontal(|ui| {
            ui.label(format!("Device: {}", self.kiyo_x.device_name));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Reset to Defaults").clicked() {
                    let mut props = self.kiyo_x.props.clone();
                    match win_camera::reset_kiyo_x_defaults(&mut props) {
                        Ok(_) => {
                            self.kiyo_x.props = props;
                            self.add_log("Reset Kiyo X settings to hardware defaults.".to_string());
                        }
                        Err(e) => self.add_log(format!("Kiyo X reset error: {e}")),
                    }
                }
                if ui.button("Refresh from Camera").clicked() {
                    self.refresh_camera();
                    self.add_log("Refreshed Kiyo X settings from hardware.".to_string());
                }
            });
        });

        ui.add_space(6.0);
        ui.group(|ui| {
            ui.label("Quick Camera Profiles");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_kiyo_preset_name)
                        .hint_text("Profile name (e.g. Daylight)"),
                );
                if ui.button("Save Current as Profile").clicked() {
                    let name = self.new_kiyo_preset_name.trim().to_string();
                    if !name.is_empty() {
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
                        if ui.button(&preset.name).clicked() {
                            apply_idx = Some(i);
                        }
                        if ui.small_button("×").on_hover_text("Delete profile").clicked() {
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
                            let _ = win_camera::set_kiyo_x_prop(prop);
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

        egui::Grid::new("kiyo_x_props_grid")
            .num_columns(3)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for (idx, prop) in self.kiyo_x.props.iter_mut().enumerate() {
                    ui.label(prop.label);

                    let slider_resp = ui.add_enabled(
                        !prop.is_auto,
                        egui::Slider::new(&mut prop.value, prop.min..=prop.max)
                            .step_by(prop.step as f64),
                    );
                    if slider_resp.changed() {
                        changed_idx = Some(idx);
                    }

                    if prop.supports_auto {
                        if ui.checkbox(&mut prop.is_auto, "Auto").changed() {
                            changed_idx = Some(idx);
                        }
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
            });

        if let Some(idx) = changed_idx {
            let prop = self.kiyo_x.props[idx].clone();
            if let Err(e) = win_camera::set_kiyo_x_prop(&prop) {
                self.add_log(format!("Kiyo X {} error: {e}", prop.label));
            }
        }

        ui.add_space(8.0);
        if ui.button("Windows Camera Settings").clicked() {
            self.open_windows_uri("ms-settings:camera", "Windows Camera Settings");
        }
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
            ChromaTarget::BlackWidow => out.push(("BlackWidow V3", PID_BLACKWIDOW_V3)),
            ChromaTarget::Leviathan => out.push(("Leviathan V2 X", PID_LEVIATHAN_V2X)),
            ChromaTarget::Kraken => out.push(("Kraken Ultimate", PID_KRAKEN_ULTIMATE)),
            ChromaTarget::BaseStationV2 => {
                out.push(("Base Station V2 Chroma", PID_BASE_STATION_V2))
            }
        }
        out
    }

    fn send_chroma_effect(&mut self, effect: ChromaEffect) {
        let [r, g, b] = self.chroma_color;
        let wave_dir = if self.chroma_wave_right { 0x01 } else { 0x02 };
        let args: Vec<u8> = match effect {
            ChromaEffect::Off => vec![0x01, 0x00, 0x00],
            ChromaEffect::Static => vec![0x01, 0x00, 0x01, 0x00, 0x00, 0x01, r, g, b],
            ChromaEffect::Breathing => vec![0x01, 0x00, 0x02, 0x01, 0x00, 0x01, r, g, b],
            ChromaEffect::Spectrum => vec![0x01, 0x00, 0x03],
            ChromaEffect::Wave => vec![0x01, 0x00, 0x04, wave_dir, 0x28],
            ChromaEffect::Reactive => vec![0x01, 0x00, 0x05, 0x00, 0x02, 0x01, r, g, b],
        };

        let targets = self.chroma_target_pids();
        if targets.is_empty() {
            self.add_log("No connected RGB devices found for Chroma target.".to_string());
            return;
        }
        for (name, pid) in targets {
            self.exec_cmd(
                &format!("{name} Chroma {}", chroma_effect_label(effect)),
                pid,
                0,
                0x00,
                0x0F,
                0x02,
                &args,
            );
        }
    }

    fn ui_chroma(&mut self, ui: &mut egui::Ui) {
        ui.heading("Razer Chroma RGB Control");
        ui.separator();

        if ui
            .checkbox(
                &mut self.chroma_enabled,
                "Enable Chroma Control (Starts disabled on launch to avoid RGBJunkie conflicts)",
            )
            .changed()
        {
            self.add_log(format!(
                "Chroma RGB control {}",
                if self.chroma_enabled {
                    "ENABLED"
                } else {
                    "DISABLED"
                }
            ));
        }

        ui.add_space(8.0);
        ui.add_enabled_ui(self.chroma_enabled, |ui| {
            egui::ComboBox::from_label("Target Device")
                .selected_text(self.chroma_target.label())
                .show_ui(ui, |ui| {
                    for t in [
                        ChromaTarget::All,
                        ChromaTarget::BlackWidow,
                        ChromaTarget::Leviathan,
                        ChromaTarget::Kraken,
                        ChromaTarget::BaseStationV2,
                    ] {
                        ui.selectable_value(&mut self.chroma_target, t, t.label());
                    }
                });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut self.chroma_brightness, 0..=100)
                            .suffix("%")
                            .text("Brightness"),
                    )
                    .changed()
                {
                    self.save_cfg();
                }
                if ui.button("Apply Brightness").clicked() {
                    let level = ((self.chroma_brightness as u16 * 255) / 100) as u8;
                    let targets = self.chroma_target_pids();
                    for (name, pid) in targets {
                        self.exec_cmd(
                            &format!("{name} Brightness {}%", self.chroma_brightness),
                            pid,
                            0,
                            0x00,
                            0x0F,
                            0x04,
                            &[0x01, 0x00, level],
                        );
                    }
                }
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                egui::ComboBox::from_label("Effect")
                    .selected_text(chroma_effect_label(self.chroma_effect))
                    .show_ui(ui, |ui| {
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
                    });
            });

            match self.chroma_effect {
                ChromaEffect::Static | ChromaEffect::Breathing | ChromaEffect::Reactive => {
                    ui.horizontal(|ui| {
                        ui.label("Color:");
                        if ui.color_edit_button_srgb(&mut self.chroma_color).changed() {
                            self.save_cfg();
                        }
                    });
                }
                ChromaEffect::Wave => {
                    ui.horizontal(|ui| {
                        ui.label("Direction:");
                        if ui
                            .selectable_value(&mut self.chroma_wave_right, true, "Right")
                            .changed()
                            || ui
                                .selectable_value(&mut self.chroma_wave_right, false, "Left")
                                .changed()
                        {
                            self.save_cfg();
                        }
                    });
                }
                _ => {}
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Apply Chroma Effect").clicked() {
                    let eff = self.chroma_effect;
                    self.send_chroma_effect(eff);
                }
                if ui.button("Turn RGB Off").clicked() {
                    self.send_chroma_effect(ChromaEffect::Off);
                }
            });
        });

        ui.add_space(8.0);
        ui.small(
            "Note: Chroma control always resets to disabled when the app starts, so it never \
             interferes with RGBJunkie unless you explicitly enable it here.",
        );
    }
}

fn apply_razer_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();

    let bg_dark = egui::Color32::from_rgb(14, 18, 16);
    let bg_panel = egui::Color32::from_rgb(20, 26, 22);
    let bg_widget = egui::Color32::from_rgb(28, 43, 33);
    let bg_hover = egui::Color32::from_rgb(38, 66, 46);
    let bg_active = egui::Color32::from_rgb(48, 92, 60);
    let border_dim = egui::Color32::from_rgb(46, 89, 57);
    let razer_green = egui::Color32::from_rgb(68, 214, 44);
    let selection_bg = egui::Color32::from_rgb(34, 118, 42);
    let text_bright = egui::Color32::from_rgb(232, 245, 236);

    visuals.window_fill = bg_dark;
    visuals.panel_fill = bg_dark;
    visuals.faint_bg_color = bg_panel;
    visuals.extreme_bg_color = egui::Color32::from_rgb(10, 13, 11);
    visuals.override_text_color = Some(text_bright);

    visuals.selection.bg_fill = selection_bg;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, razer_green);

    visuals.widgets.noninteractive.bg_fill = bg_panel;
    visuals.widgets.noninteractive.weak_bg_fill = bg_panel;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, border_dim);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, text_bright);

    visuals.widgets.inactive.bg_fill = bg_widget;
    visuals.widgets.inactive.weak_bg_fill = bg_widget;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border_dim);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, text_bright);

    visuals.widgets.hovered.bg_fill = bg_hover;
    visuals.widgets.hovered.weak_bg_fill = bg_hover;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, razer_green);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.5_f32, text_bright);

    visuals.widgets.active.bg_fill = bg_active;
    visuals.widgets.active.weak_bg_fill = bg_active;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5_f32, razer_green);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.5_f32, text_bright);

    visuals.widgets.open.bg_fill = bg_hover;
    visuals.widgets.open.weak_bg_fill = bg_hover;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, razer_green);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, text_bright);

    ctx.set_visuals(visuals);
}

fn main() -> eframe::Result<()> {
    let _single_instance_mutex = unsafe {
        let handle = CreateMutexW(None, true, w!("Local\\RazerFuncCtrlSingleInstanceMutex"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(tray_hwnd) =
                FindWindowW(w!("RazerFuncCtrlTrayClass"), w!("RazerFuncCtrlTray"))
            {
                if !tray_hwnd.0.is_null() {
                    let _ = PostMessageW(
                        tray_hwnd,
                        WM_COMMAND,
                        WPARAM(tray::ID_TRAY_SHOW),
                        LPARAM(0),
                    );
                    return Ok(());
                }
            }
            if let Ok(hwnd) = FindWindowW(
                None,
                w!("Razer Functional Control (No RGB)"),
            ) {
                if !hwnd.0.is_null() {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            return Ok(());
        }
        handle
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
            .with_inner_size([660.0, 600.0])
            .with_min_inner_size([520.0, 440.0])
            .with_visible(true),
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| {
            apply_razer_theme(&cc.egui_ctx);
            tray::attach_egui_ctx(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}
