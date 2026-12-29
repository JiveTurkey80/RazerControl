use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle,
    Vec2,
};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::GetSysColor;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_BINARY,
    REG_DWORD, REG_VALUE_TYPE,
};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

const APP_TITLE: PCWSTR = w!("RazerControl");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub high_contrast: bool,
    pub bg: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub inset: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
    pub accent_soft_strong: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub success_soft: Color32,
    pub warn_soft: Color32,
    pub danger_soft: Color32,
}

impl Theme {
    pub fn current() -> Self {
        let cfg = crate::config::load_config();
        Self::from_appearance(&cfg.theme_mode, &cfg.color_mode, &cfg.custom_accent)
    }

    pub fn from_appearance(theme_mode: &str, color_mode: &str, custom_accent: &str) -> Self {
        let high_contrast = high_contrast_enabled();
        let dark = if high_contrast {
            luma(sys_color(5)) < 140.0
        } else {
            match theme_mode {
                "light" => false,
                "dark" => true,
                _ => !apps_use_light_theme(),
            }
        };

        if high_contrast {
            let bg = sys_color32(5);
            let text = sys_color32(8);
            let accent = sys_color32(13);
            let accent_text = sys_color32(14);
            let surface = sys_color32(15);
            return Self::from_parts(
                dark,
                true,
                bg,
                surface,
                surface,
                bg,
                text,
                text,
                text,
                sys_color32(17),
                accent,
                accent_text,
                text,
                text,
                text,
            );
        }

        let accent = resolve_accent(dark, color_mode, custom_accent);
        let accent_text = contrast_text(accent);
        if dark {
            Self::from_parts(
                true,
                false,
                rgb(0x20, 0x20, 0x20),
                rgb(0x2b, 0x2b, 0x2b),
                rgb(0x32, 0x32, 0x32),
                rgb(0x1a, 0x1a, 0x1a),
                rgb(0x3a, 0x3a, 0x3a),
                rgb(0x5a, 0x5a, 0x5a),
                rgb(0xff, 0xff, 0xff),
                rgb(0xc5, 0xc5, 0xc5),
                accent,
                accent_text,
                rgb(0x6c, 0xcb, 0x5f),
                rgb(0xfc, 0xe1, 0x00),
                rgb(0xff, 0x99, 0xa4),
            )
        } else {
            Self::from_parts(
                false,
                false,
                rgb(0xf3, 0xf3, 0xf3),
                rgb(0xfb, 0xfb, 0xfb),
                rgb(0xf0, 0xf0, 0xf0),
                rgb(0xff, 0xff, 0xff),
                rgb(0xe5, 0xe5, 0xe5),
                rgb(0xc8, 0xc8, 0xc8),
                rgb(0x1a, 0x1a, 0x1a),
                rgb(0x5d, 0x5d, 0x5d),
                accent,
                accent_text,
                rgb(0x0f, 0x7b, 0x0f),
                rgb(0x9d, 0x5d, 0x00),
                rgb(0xc4, 0x2b, 0x1c),
            )
        }
    }

    fn from_parts(
        dark: bool,
        high_contrast: bool,
        bg: Color32,
        surface: Color32,
        surface_hover: Color32,
        inset: Color32,
        border: Color32,
        border_strong: Color32,
        text: Color32,
        muted: Color32,
        accent: Color32,
        accent_text: Color32,
        success: Color32,
        warn: Color32,
        danger: Color32,
    ) -> Self {
        Self {
            dark,
            high_contrast,
            bg,
            surface,
            surface_hover,
            inset,
            border,
            border_strong,
            text,
            muted,
            accent,
            accent_text,
            accent_soft: mix(accent, bg, 0.16),
            accent_soft_strong: mix(accent, bg, 0.28),
            success,
            warn,
            danger,
            success_soft: mix(success, bg, 0.18),
            warn_soft: mix(warn, bg, 0.18),
            danger_soft: mix(danger, bg, 0.18),
        }
    }

    pub fn fingerprint(self) -> u64 {
        let mut hash = 0u64;
        for color in [
            self.bg,
            self.surface,
            self.inset,
            self.border,
            self.text,
            self.accent,
            self.success,
        ] {
            hash = hash
                .wrapping_mul(16777619)
                .wrapping_add(color.r() as u64)
                .wrapping_mul(16777619)
                .wrapping_add(color.g() as u64)
                .wrapping_mul(16777619)
                .wrapping_add(color.b() as u64);
        }
        hash.wrapping_add(self.dark as u64)
            .wrapping_add((self.high_contrast as u64) << 1)
    }

    pub fn apply(self, ctx: &egui::Context) {
        install_fonts(ctx);

        let mut visuals = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };

        visuals.dark_mode = self.dark;
        visuals.window_fill = self.surface;
        visuals.panel_fill = self.bg;
        visuals.faint_bg_color = self.surface;
        visuals.extreme_bg_color = self.inset;
        visuals.code_bg_color = self.inset;
        visuals.override_text_color = Some(self.text);
        visuals.hyperlink_color = self.accent;
        visuals.warn_fg_color = self.warn;
        visuals.error_fg_color = self.danger;
        visuals.window_rounding = Rounding::same(8.0);
        visuals.menu_rounding = Rounding::same(8.0);
        visuals.window_stroke = Stroke::new(1.0_f32, self.border);
        visuals.selection.bg_fill = self.accent_soft_strong;
        visuals.selection.stroke = Stroke::new(1.0_f32, self.accent);
        visuals.widgets.noninteractive.bg_fill = self.surface;
        visuals.widgets.noninteractive.weak_bg_fill = self.surface;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, self.text);
        visuals.widgets.noninteractive.rounding = Rounding::same(4.0);
        visuals.widgets.inactive.bg_fill = self.inset;
        visuals.widgets.inactive.weak_bg_fill = self.inset;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, self.border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, self.text);
        visuals.widgets.inactive.rounding = Rounding::same(4.0);
        visuals.widgets.hovered.bg_fill = self.surface_hover;
        visuals.widgets.hovered.weak_bg_fill = self.surface_hover;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, self.border_strong);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, self.text);
        visuals.widgets.hovered.rounding = Rounding::same(4.0);
        visuals.widgets.active.bg_fill = self.accent;
        visuals.widgets.active.weak_bg_fill = self.accent_soft;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, self.accent);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, self.accent_text);
        visuals.widgets.active.rounding = Rounding::same(4.0);
        visuals.widgets.open.bg_fill = self.surface_hover;
        visuals.widgets.open.weak_bg_fill = self.surface_hover;
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, self.accent);
        visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, self.text);
        visuals.widgets.open.rounding = Rounding::same(4.0);
        visuals.slider_trailing_fill = true;

        ctx.set_visuals(visuals);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.interact_size = Vec2::new(32.0, 32.0);
        style.spacing.indent = 18.0;
        style.spacing.window_margin = Margin::same(12.0);
        style.spacing.menu_margin = Margin::same(6.0);
        style.spacing.combo_width = 220.0;
        style.spacing.slider_width = 180.0;
        style.spacing.text_edit_width = 220.0;
        style.spacing.icon_width = 18.0;
        style.spacing.icon_width_inner = 12.0;
        style.spacing.icon_spacing = 8.0;
        style.spacing.scroll.floating = false;
        style.spacing.scroll.bar_width = 8.0;
        style.visuals = ctx.style().visuals.clone();
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(12.0, FontFamily::Proportional),
        );
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(28.0, FontFamily::Name("Semibold".into())),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        );
        ctx.set_style(style);

        self.apply_titlebar();
    }

    pub fn apply_titlebar(self) {
        apply_titlebar(self);
    }
}

pub struct ThemeWatch {
    last: u64,
    checked_at: Instant,
}

impl ThemeWatch {
    pub fn new(theme: Theme) -> Self {
        Self {
            last: theme.fingerprint(),
            checked_at: Instant::now(),
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context, theme: &mut Theme) {
        if self.checked_at.elapsed() < Duration::from_millis(700) {
            return;
        }
        self.checked_at = Instant::now();
        let next = Theme::current();
        let fingerprint = next.fingerprint();
        if fingerprint != self.last {
            self.last = fingerprint;
            *theme = next;
            theme.apply(ctx);
        }
        ctx.request_repaint_after(Duration::from_millis(700));
    }
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".into(), FontData::from_owned(bytes));
        if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
            family.insert(0, "segoe".into());
        }
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeuib.ttf") {
        fonts
            .font_data
            .insert("segoe-bold".into(), FontData::from_owned(bytes));
        fonts.families.insert(
            FontFamily::Name("Bold".into()),
            vec!["segoe-bold".into(), "segoe".into()],
        );
    } else {
        fonts.families.insert(
            FontFamily::Name("Bold".into()),
            fonts
                .families
                .get(&FontFamily::Proportional)
                .cloned()
                .unwrap_or_default(),
        );
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeuisb.ttf") {
        fonts
            .font_data
            .insert("segoe-semibold".into(), FontData::from_owned(bytes));
        fonts.families.insert(
            FontFamily::Name("Semibold".into()),
            vec!["segoe-semibold".into(), "segoe".into()],
        );
    } else {
        fonts.families.insert(
            FontFamily::Name("Semibold".into()),
            fonts
                .families
                .get(&FontFamily::Name("Bold".into()))
                .cloned()
                .unwrap_or_default(),
        );
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consolas".into(), FontData::from_owned(bytes));
        if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
            family.insert(0, "consolas".into());
        }
    }
    fonts.font_data.insert(
        "icons".into(),
        FontData::from_owned(include_bytes!("../assets/MaterialSymbolsOutlined.ttf").to_vec()),
    );
    fonts.families.insert(
        FontFamily::Name("Icons".into()),
        vec!["icons".into()],
    );
    ctx.set_fonts(fonts);
}

fn apply_titlebar(theme: Theme) {
    let Ok(hwnd) = (unsafe { FindWindowW(None, APP_TITLE) }) else {
        return;
    };
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        set_dwm_bool(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, theme.dark);
        set_dwm_color(hwnd, DWMWA_CAPTION_COLOR, theme.bg);
        set_dwm_color(hwnd, DWMWA_TEXT_COLOR, theme.text);
        set_dwm_color(hwnd, DWMWA_BORDER_COLOR, theme.bg);
    }
}

unsafe fn set_dwm_bool(hwnd: HWND, attr: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, value: bool) {
    let flag = BOOL(if value { 1 } else { 0 });
    let _ = DwmSetWindowAttribute(
        hwnd,
        attr,
        &flag as *const _ as *const core::ffi::c_void,
        std::mem::size_of_val(&flag) as u32,
    );
}

unsafe fn set_dwm_color(
    hwnd: HWND,
    attr: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
    color: Color32,
) {
    let value = COLORREF((color.b() as u32) << 16 | (color.g() as u32) << 8 | color.r() as u32);
    let _ = DwmSetWindowAttribute(
        hwnd,
        attr,
        &value as *const _ as *const core::ffi::c_void,
        std::mem::size_of_val(&value) as u32,
    );
}

fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn mix(fg: Color32, bg: Color32, amount: f32) -> Color32 {
    let t = amount.clamp(0.0, 1.0);
    let ch = |a: u8, b: u8| ((a as f32) * t + (b as f32) * (1.0 - t)).round() as u8;
    Color32::from_rgb(ch(fg.r(), bg.r()), ch(fg.g(), bg.g()), ch(fg.b(), bg.b()))
}

fn luma(color: [u8; 3]) -> f32 {
    0.2126 * color[0] as f32 + 0.7152 * color[1] as f32 + 0.0722 * color[2] as f32
}

fn contrast_text(color: Color32) -> Color32 {
    if relative_luminance(color) > 0.45 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

fn relative_luminance(color: Color32) -> f32 {
    fn channel(value: u8) -> f32 {
        let c = value as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn apps_use_light_theme() -> bool {
    read_hkcu_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("AppsUseLightTheme"),
    )
    .map(|value| value != 0)
    .unwrap_or(false)
}

fn resolve_accent(dark: bool, color_mode: &str, custom_accent: &str) -> Color32 {
    if color_mode == "custom" {
        if let Some([r, g, b]) = parse_hex_rgb(custom_accent) {
            return Color32::from_rgb(r, g, b);
        }
    }
    windows_accent(dark)
}

fn windows_accent(dark: bool) -> Color32 {
    let palette = accent_palette();
    let rgb = if dark { palette[0] } else { palette[3] };
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn parse_hex_rgb(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

pub fn accent_hex(color: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

pub fn parse_accent(value: &str) -> [u8; 3] {
    parse_hex_rgb(value).unwrap_or([0, 120, 212])
}

fn accent_palette() -> [[u8; 3]; 7] {
    if let Some(bytes) = read_hkcu_binary(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent"),
        w!("AccentPalette"),
    ) {
        if bytes.len() >= 28 {
            let mut palette = [[0u8; 3]; 7];
            for (i, slot) in palette.iter_mut().enumerate() {
                let o = i * 4;
                *slot = [bytes[o], bytes[o + 1], bytes[o + 2]];
            }
            return palette;
        }
    }
    let accent = dwm_accent().unwrap_or([0, 120, 215]);
    [accent; 7]
}

fn dwm_accent() -> Option<[u8; 3]> {
    let value = read_hkcu_dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor"))?;
    Some([
        (value & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        ((value >> 16) & 0xFF) as u8,
    ])
}

fn high_contrast_enabled() -> bool {
    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        flags: u32,
        default_scheme: *mut u16,
    }

    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            param: u32,
            pv: *mut HighContrastW,
            win_ini: u32,
        ) -> i32;
    }

    const SPI_GETHIGHCONTRAST: u32 = 0x0042;
    const HCF_HIGHCONTRASTON: u32 = 0x0001;

    let mut info = HighContrastW {
        cb_size: std::mem::size_of::<HighContrastW>() as u32,
        flags: 0,
        default_scheme: std::ptr::null_mut(),
    };
    let ok = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, info.cb_size, &mut info, 0) };
    ok != 0 && (info.flags & HCF_HIGHCONTRASTON) != 0
}

fn sys_color(index: i32) -> [u8; 3] {
    let value = unsafe { GetSysColor(windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX(index)) };
    [
        (value & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        ((value >> 16) & 0xFF) as u8,
    ]
}

fn sys_color32(index: i32) -> Color32 {
    let [r, g, b] = sys_color(index);
    Color32::from_rgb(r, g, b)
}

fn read_hkcu_dword(subkey: PCWSTR, name: PCWSTR) -> Option<u32> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut data = 0u32;
        let mut size = 4u32;
        let mut kind = REG_VALUE_TYPE::default();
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

fn read_hkcu_binary(subkey: PCWSTR, name: PCWSTR) -> Option<Vec<u8>> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut size = 0u32;
        let mut kind = REG_VALUE_TYPE::default();
        if RegQueryValueExW(hkey, name, None, Some(&mut kind), None, Some(&mut size)).is_err()
            || size == 0
        {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let ok = RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok && kind == REG_BINARY {
            buf.truncate(size as usize);
            Some(buf)
        } else {
            None
        }
    }
}
