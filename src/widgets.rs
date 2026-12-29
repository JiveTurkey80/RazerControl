use crate::theme::Theme;
use eframe::egui::{
    self, popup::PopupCloseBehavior, Align2, Color32, FontFamily, FontId, Pos2, Rect, Response,
    load::SizedTexture, Sense, Stroke, TextureHandle, Ui, Vec2,
};

pub const ICON_SETTINGS: char = '\u{e8b8}';
pub const ICON_INFO: char = '\u{e88e}';
pub const ICON_REFRESH: char = '\u{e5d5}';
pub const ICON_KEYBOARD: char = '\u{e312}';
pub const ICON_MIC: char = '\u{e029}';
pub const ICON_VIDEOCAM: char = '\u{e04b}';
pub const ICON_VOLUME_UP: char = '\u{e050}';
pub const ICON_PALETTE: char = '\u{e3b7}';
pub const ICON_SAVE: char = '\u{e161}';
pub const ICON_UPLOAD: char = '\u{e2c6}';
pub const ICON_DOWNLOAD: char = '\u{e171}';
pub const ICON_WINDOW: char = '\u{f088}';
pub const ICON_DOCK_TO_BOTTOM: char = '\u{f7e6}';
pub const ICON_DESKTOP_WINDOWS: char = '\u{e30c}';
pub const ICON_VISIBILITY: char = '\u{e417}';
pub const ICON_SPEAKER: char = '\u{e32d}';
pub const ICON_HEADSET_MIC: char = '\u{e311}';
pub const ICON_PHOTO_CAMERA: char = '\u{e3b0}';
pub const ICON_SPEED: char = '\u{e9e4}';
pub const ICON_SPORTS_ESPORTS: char = '\u{e6ec}';
pub const ICON_GRAPHIC_EQ: char = '\u{e1b8}';
pub const ICON_POWER: char = '\u{e63c}';
pub const ICON_TUNE: char = '\u{e429}';
pub const ICON_OPEN_IN_NEW: char = '\u{e895}';
pub const ICON_CONTENT_COPY: char = '\u{e14d}';
pub const ICON_BUG_REPORT: char = '\u{e868}';
pub const ICON_COMMIT: char = '\u{eaf5}';
pub const ICON_DESCRIPTION: char = '\u{e873}';
pub const ICON_CODE: char = '\u{e86f}';
pub const ICON_CLOSE: char = '\u{e14c}';
pub const ICON_VOLUME_OFF: char = '\u{e04f}';
pub const ICON_RESTART_ALT: char = '\u{f053}';
pub const ICON_TAB: char = '\u{e8d8}';
pub const ICON_BLOCK: char = '\u{e033}';
pub const ICON_RADIO: char = '\u{e03e}';
pub const ICON_HEADPHONES: char = '\u{e310}';
pub const ICON_EQUALIZER: char = '\u{e01d}';
pub const ICON_SEARCH: char = '\u{e8b6}';
pub const ICON_ACCOUNT_TREE: char = '\u{e97a}';
pub const ICON_PERSON: char = '\u{e7fd}';
pub const ICON_LIST: char = '\u{e896}';
pub const ICON_BRIGHTNESS_6: char = '\u{e3ab}';
pub const ICON_WAVES: char = '\u{e176}';
pub const ICON_DELETE: char = '\u{e872}';
pub const ICON_DEVICES: char = '\u{e1b1}';
pub const ICON_TIMER: char = '\u{e425}';
pub const ICON_BEDTIME: char = '\u{e1f9}';
pub const ICON_FOLDER_OPEN: char = '\u{e2c8}';
pub const ICON_CHECK_CIRCLE: char = '\u{e86c}';
pub const ICON_LINK: char = '\u{e157}';
pub const ICON_PUBLIC: char = '\u{e80b}';
pub const ICON_COLORIZE: char = '\u{e3b8}';
pub const ICON_SAVE_AS: char = '\u{eb60}';
pub const ICON_SURROUND_SOUND: char = '\u{e049}';
pub const ICON_HISTORY: char = '\u{e28e}';
pub const ICON_ADD: char = '\u{e145}';
pub const ICON_AUTORENEW: char = '\u{e028}';
pub const ICON_EXPAND_MORE: char = '\u{e5cf}';
pub const ICON_EXPAND_LESS: char = '\u{e5ce}';

pub const CARD_GAP: f32 = 14.0;

fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Icons".into()))
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Semibold".into()))
}

pub fn icon(ui: &mut Ui, glyph: char, size: f32, color: Color32) {
    ui.label(
        egui::RichText::new(glyph.to_string())
            .font(icon_font(size))
            .color(color),
    );
}

pub fn tip(response: Response, text: &str) -> Response {
    response.on_hover_text(text)
}

pub fn brand_mark(ui: &mut Ui, texture: &TextureHandle, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().image(
        texture.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

pub fn page_header(ui: &mut Ui, theme: Theme, glyph: char, title: &str, subtitle: &str) {
    ui.horizontal(|ui| {
        icon(ui, glyph, 22.0, theme.text);
        ui.label(
            egui::RichText::new(title)
                .font(semibold(28.0))
                .color(theme.text),
        );
    });
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(egui::RichText::new(subtitle).size(13.0).color(theme.muted)).wrap(),
    );
}

/// Keep a control inside the row when the window is narrow.
pub fn fitted_width(ui: &Ui, preferred: f32) -> f32 {
    ui.available_width().clamp(96.0, preferred)
}

pub fn field_label(ui: &mut Ui, theme: Theme, glyph: char, text: &str) {
    ui.horizontal(|ui| {
        icon(ui, glyph, 14.0, theme.muted);
        ui.label(
            egui::RichText::new(text)
                .size(12.0)
                .color(theme.muted)
                .strong(),
        );
    });
}

pub fn nav_item(
    ui: &mut Ui,
    theme: Theme,
    selected: bool,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let fill = if selected || response.hovered() {
        theme.surface
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    ui.painter().text(
        Pos2::new(rect.left() + 20.0, rect.center().y),
        Align2::CENTER_CENTER,
        glyph.to_string(),
        icon_font(16.0),
        theme.accent,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 40.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(14.0, FontFamily::Proportional),
        theme.text,
    );
    tip(response, tooltip).clicked()
}

pub fn card_frame(theme: Theme) -> egui::Frame {
    egui::Frame::none()
        .fill(theme.surface)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .rounding(8.0)
        .inner_margin(egui::Margin::symmetric(18.0, 16.0))
}

pub fn log_frame(theme: Theme) -> egui::Frame {
    egui::Frame::none()
        .fill(theme.inset)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .rounding(8.0)
        .inner_margin(egui::Margin::same(12.0))
}

pub enum CardMark<'a> {
    Glyph(char),
    Texture(&'a TextureHandle),
    None,
}

pub fn card(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    title: &str,
    add_contents: impl FnOnce(&mut Ui),
) {
    let _ = card_height(ui, theme, glyph, title, 0.0, add_contents);
}

pub fn card_plain(ui: &mut Ui, theme: Theme, title: &str, add_contents: impl FnOnce(&mut Ui)) {
    let _ = card_height_ex(
        ui,
        theme,
        CardMark::None,
        title,
        0.0,
        |_| {},
        |_| {},
        add_contents,
    );
}

pub fn card_height(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    title: &str,
    min_height: f32,
    add_contents: impl FnOnce(&mut Ui),
) -> f32 {
    card_height_ex(
        ui,
        theme,
        CardMark::Glyph(glyph),
        title,
        min_height,
        |_| {},
        |_| {},
        add_contents,
    )
}

pub fn card_height_ex(
    ui: &mut Ui,
    theme: Theme,
    mark: CardMark<'_>,
    title: &str,
    min_height: f32,
    title_extra: impl FnOnce(&mut Ui),
    header_actions: impl FnOnce(&mut Ui),
    add_contents: impl FnOnce(&mut Ui),
) -> f32 {
    let frame = card_frame(theme);
    let chrome = frame.total_margin().sum().y + 2.0;
    let response = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if min_height > 0.0 {
            ui.set_min_height((min_height - chrome).max(0.0));
        }
        ui.horizontal(|ui| {
            match mark {
                CardMark::Glyph(glyph) => icon(ui, glyph, 16.0, theme.text),
                CardMark::Texture(texture) => {
                    let size = Vec2::splat(16.0);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    egui::Image::from_texture(SizedTexture::from_handle(texture))
                        .tint(theme.text)
                        .paint_at(ui, rect);
                }
                CardMark::None => {}
            }
            ui.label(
                egui::RichText::new(title)
                    .font(semibold(14.0))
                    .color(theme.text),
            );
            title_extra(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                header_actions(ui);
            });
        });
        ui.add_space(14.0);
        add_contents(ui);
    });
    response.response.rect.height()
}

pub fn equal_height_row(
    ui: &mut Ui,
    id: &str,
    add_contents: impl FnOnce(&mut [Ui], f32) -> (f32, f32),
) {
    let key = ui.make_persistent_id(id);
    let min_height = ui.ctx().data(|data| data.get_temp::<f32>(key)).unwrap_or(0.0);
    let mut heights = (0.0, 0.0);
    let previous_spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = CARD_GAP;
    ui.columns(2, |cols| {
        heights = add_contents(cols, min_height);
    });
    ui.spacing_mut().item_spacing.x = previous_spacing;
    let row_height = heights.0.max(heights.1);
    if (row_height - min_height).abs() > 0.5 {
        ui.ctx().data_mut(|data| data.insert_temp(key, row_height));
        ui.ctx().request_repaint();
    }
}

/// Stack the About cards when two columns cannot hold the repository URL and Copy button.
const MIN_COLUMN: f32 = 520.0;

pub fn responsive_card_pair(
    ui: &mut Ui,
    id: &str,
    draw: impl FnMut(&mut Ui, bool, f32) -> f32,
) {
    responsive_card_pair_min(ui, id, MIN_COLUMN, draw);
}

/// Stack a pair of cards when each column would be narrower than `min_column`.
pub fn responsive_card_pair_min(
    ui: &mut Ui,
    id: &str,
    min_column: f32,
    mut draw: impl FnMut(&mut Ui, bool, f32) -> f32,
) {
    if ui.available_width() < min_column * 2.0 + CARD_GAP {
        let _ = draw(ui, true, 0.0);
        card_gap(ui);
        let _ = draw(ui, false, 0.0);
        return;
    }
    equal_height_row(ui, id, |cols, min_height| {
        let left = draw(&mut cols[0], true, min_height);
        let right = draw(&mut cols[1], false, min_height);
        (left, right)
    });
}

pub fn inset_group(ui: &mut Ui, theme: Theme, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::none()
        .fill(theme.inset)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .rounding(8.0)
        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            add_contents(ui);
        });
}

pub fn note(ui: &mut Ui, theme: Theme, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(theme.muted)).wrap());
}

pub fn check_item(
    ui: &mut Ui,
    theme: Theme,
    checked: &mut bool,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> bool {
    let enabled = ui.is_enabled();
    let text_color = if enabled { theme.text } else { theme.muted };
    let chrome = 18.0 + 8.0 + 14.0 + 6.0;
    let text_width = (ui.available_width() - chrome).max(40.0);
    let label_galley = ui.painter().layout(
        label.to_string(),
        FontId::new(13.0, FontFamily::Proportional),
        text_color,
        text_width,
    );
    let width = (chrome + label_galley.size().x).min(ui.available_width());
    let height = 22.0_f32.max(label_galley.size().y);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let response = tip(response, tooltip);
    let mut changed = false;
    if enabled && response.clicked() {
        *checked = !*checked;
        changed = true;
    }

    let box_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 9.0, rect.center().y),
        Vec2::splat(18.0),
    );
    let (fill, stroke) = if *checked {
        (theme.accent, theme.accent)
    } else {
        (theme.inset, theme.border)
    };
    ui.painter()
        .rect(box_rect, 2.0, fill, Stroke::new(2.0_f32, stroke));
    if *checked {
        let p1 = Pos2::new(box_rect.left() + 4.0, box_rect.center().y + 0.5);
        let p2 = Pos2::new(box_rect.left() + 7.5, box_rect.bottom() - 5.0);
        let p3 = Pos2::new(box_rect.right() - 3.5, box_rect.top() + 4.5);
        ui.painter()
            .line_segment([p1, p2], Stroke::new(2.0_f32, theme.accent_text));
        ui.painter()
            .line_segment([p2, p3], Stroke::new(2.0_f32, theme.accent_text));
    }

    let icon_color = if enabled {
        theme.muted
    } else {
        theme.border_strong
    };
    ui.painter().text(
        Pos2::new(rect.left() + 18.0 + 8.0 + 7.0, rect.center().y),
        Align2::CENTER_CENTER,
        glyph.to_string(),
        icon_font(14.0),
        icon_color,
    );
    ui.painter().galley(
        Pos2::new(
            rect.left() + 18.0 + 8.0 + 14.0 + 6.0,
            rect.center().y - label_galley.size().y / 2.0,
        ),
        label_galley,
        text_color,
    );
    changed
}

fn paint_button(
    ui: &mut Ui,
    theme: Theme,
    primary: bool,
    glyph: Option<char>,
    label: &str,
    tooltip: &str,
    min_width: f32,
) -> Response {
    paint_button_sized(
        ui, theme, primary, glyph, label, tooltip, min_width, 32.0, 14.0,
    )
}

fn paint_button_sized(
    ui: &mut Ui,
    theme: Theme,
    primary: bool,
    glyph: Option<char>,
    label: &str,
    tooltip: &str,
    min_width: f32,
    height: f32,
    font_size: f32,
) -> Response {
    let enabled = ui.is_enabled();
    let text_color = if primary {
        theme.accent_text
    } else {
        theme.text
    };
    let text_galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(font_size, FontFamily::Proportional),
        text_color,
    );
    let icon_w = if glyph.is_some() { 24.0 } else { 0.0 };
    let width = (24.0 + icon_w + text_galley.size().x).max(min_width);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = enabled && response.hovered();
    let (fill, stroke, fg) = if primary {
        (theme.accent, Stroke::NONE, theme.accent_text)
    } else if hovered {
        (
            theme.surface_hover,
            Stroke::new(1.0_f32, theme.border_strong),
            theme.text,
        )
    } else {
        (
            theme.surface,
            Stroke::new(1.0_f32, theme.border),
            theme.text,
        )
    };
    let fill = if enabled {
        fill
    } else {
        fill.gamma_multiply(0.7)
    };
    ui.painter().rect(rect, 4.0, fill, stroke);
    let mut x = rect.left() + 12.0;
    if let Some(glyph) = glyph {
        ui.painter().text(
            Pos2::new(x + 8.0, rect.center().y),
            Align2::CENTER_CENTER,
            glyph.to_string(),
            icon_font(16.0),
            fg,
        );
        x += 24.0;
    }
    ui.painter().galley(
        Pos2::new(x, rect.center().y - text_galley.size().y / 2.0),
        text_galley,
        fg,
    );
    tip(response, tooltip)
}

fn paint_texture_button(
    ui: &mut Ui,
    theme: Theme,
    texture: &TextureHandle,
    label: &str,
    tooltip: &str,
    wide: bool,
    height: f32,
    font_size: f32,
) -> Response {
    let enabled = ui.is_enabled();
    let text_galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(font_size, FontFamily::Proportional),
        theme.text,
    );
    let min_width = if wide { ui.available_width() } else { 0.0 };
    let width = (48.0 + text_galley.size().x).max(min_width);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = enabled && response.hovered();
    let (fill, stroke, fg) = if hovered {
        (
            theme.surface_hover,
            Stroke::new(1.0_f32, theme.border_strong),
            theme.text,
        )
    } else {
        (
            theme.surface,
            Stroke::new(1.0_f32, theme.border),
            theme.text,
        )
    };
    ui.painter().rect(rect, 4.0, fill, stroke);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 20.0, rect.center().y),
        Vec2::splat(16.0),
    );
    egui::Image::from_texture(SizedTexture::from_handle(texture))
        .tint(fg)
        .paint_at(ui, icon_rect);
    ui.painter().galley(
        Pos2::new(
            rect.left() + 36.0,
            rect.center().y - text_galley.size().y / 2.0,
        ),
        text_galley,
        fg,
    );
    tip(response, tooltip)
}

fn paint_ghost_button(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> Response {
    let enabled = ui.is_enabled();
    let text_galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(13.0, FontFamily::Proportional),
        theme.muted,
    );
    let width = 44.0 + text_galley.size().x;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    let hovered = enabled && response.hovered();
    let fg = if hovered { theme.text } else { theme.muted };
    if hovered {
        ui.painter()
            .rect_filled(rect, 4.0, theme.surface_hover);
    }
    ui.painter().text(
        Pos2::new(rect.left() + 16.0, rect.center().y),
        Align2::CENTER_CENTER,
        glyph.to_string(),
        icon_font(16.0),
        fg,
    );
    ui.painter().galley(
        Pos2::new(
            rect.left() + 30.0,
            rect.center().y - text_galley.size().y / 2.0,
        ),
        text_galley,
        fg,
    );
    tip(response, tooltip)
}

pub fn primary_button(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> Response {
    paint_button(ui, theme, true, Some(glyph), label, tooltip, 0.0)
}

pub fn secondary_button(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> Response {
    paint_button(ui, theme, false, Some(glyph), label, tooltip, 0.0)
}

pub fn preset_button(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
    selected: bool,
) -> Response {
    paint_button(ui, theme, selected, Some(glyph), label, tooltip, 0.0)
}

pub fn primary_button_wide(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> Response {
    paint_button(
        ui,
        theme,
        true,
        Some(glyph),
        label,
        tooltip,
        ui.available_width(),
    )
}

pub fn secondary_button_wide(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> Response {
    paint_button(
        ui,
        theme,
        false,
        Some(glyph),
        label,
        tooltip,
        ui.available_width(),
    )
}

pub fn secondary_button_texture(
    ui: &mut Ui,
    theme: Theme,
    texture: &TextureHandle,
    label: &str,
    tooltip: &str,
    wide: bool,
) -> Response {
    paint_texture_button(ui, theme, texture, label, tooltip, wide, 32.0, 14.0)
}

pub fn small_secondary_button(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> Response {
    paint_button_sized(ui, theme, false, Some(glyph), label, tooltip, 0.0, 28.0, 13.0)
}

pub fn ghost_small_button(
    ui: &mut Ui,
    theme: Theme,
    glyph: char,
    label: &str,
    tooltip: &str,
) -> Response {
    paint_ghost_button(ui, theme, glyph, label, tooltip)
}

pub fn chip(ui: &mut Ui, theme: Theme, active: bool, label: &str, tooltip: &str) -> bool {
    let enabled = ui.is_enabled();
    let text_color = if active { theme.accent } else { theme.muted };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(13.0, FontFamily::Proportional),
        text_color,
    );
    let width = galley.size().x + 24.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = enabled && response.hovered();
    let (fill, stroke, fg) = if active {
        (theme.accent_soft, theme.accent, theme.accent)
    } else if hovered {
        (theme.surface_hover, theme.border_strong, theme.text)
    } else {
        (theme.surface, theme.border, theme.muted)
    };
    ui.painter()
        .rect(rect, 4.0, fill, Stroke::new(1.0_f32, stroke));
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        fg,
    );
    tip(response, tooltip).clicked() && enabled
}

pub fn choice_button(
    ui: &mut Ui,
    theme: Theme,
    active: bool,
    label: &str,
    tooltip: &str,
) -> bool {
    let enabled = ui.is_enabled();
    let text_color = if active { theme.accent_text } else { theme.muted };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(12.0, FontFamily::Proportional),
        text_color,
    );
    let width = (galley.size().x + 20.0).max(72.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = enabled && response.hovered();
    let (fill, stroke, fg) = if active {
        (theme.accent, theme.accent, theme.accent_text)
    } else if hovered {
        (theme.inset, theme.border_strong, theme.text)
    } else {
        (theme.inset, theme.border, theme.muted)
    };
    ui.painter()
        .rect(rect, 4.0, fill, Stroke::new(1.0_f32, stroke));
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        fg,
    );
    tip(response, tooltip).clicked() && enabled
}

pub fn icon_button(ui: &mut Ui, theme: Theme, glyph: char, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let fill = if response.hovered() {
        theme.surface_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph.to_string(),
        icon_font(16.0),
        theme.muted,
    );
    tip(response, tooltip)
}

pub fn select_box<R>(
    ui: &mut Ui,
    theme: Theme,
    id: &str,
    selected: &str,
    tooltip: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let popup_id = ui.make_persistent_id(id);
    let open = ui.memory(|mem| mem.is_popup_open(popup_id));
    let width = fitted_width(ui, 220.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = ui.is_enabled() && response.hovered();
    let stroke = if open {
        Stroke::new(1.0_f32, theme.accent)
    } else if hovered {
        Stroke::new(1.0_f32, theme.border_strong)
    } else {
        Stroke::new(1.0_f32, theme.border)
    };
    ui.painter().rect(rect, 4.0, theme.inset, stroke);
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        selected,
        FontId::new(14.0, FontFamily::Proportional),
        theme.text,
    );
    ui.painter().text(
        Pos2::new(rect.right() - 16.0, rect.center().y),
        Align2::CENTER_CENTER,
        ICON_EXPAND_MORE.to_string(),
        icon_font(18.0),
        theme.muted,
    );
    let response = tip(response, tooltip);
    if ui.is_enabled() && response.clicked() {
        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
    }

    let mut result = None;
    egui::popup::popup_below_widget(
        ui,
        popup_id,
        &response,
        PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(width);
            ui.set_max_height(240.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                result = Some(add_contents(ui));
            });
        },
    );
    result
}

pub fn combo_box<R>(
    ui: &mut Ui,
    theme: Theme,
    id: &str,
    glyph: char,
    label: &str,
    selected: &str,
    tooltip: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let mut result = None;
    ui.horizontal_wrapped(|ui| {
        icon(ui, glyph, 16.0, theme.muted);
        ui.label(egui::RichText::new(label).size(13.0).color(theme.muted));
        result = select_box(ui, theme, id, selected, tooltip, add_contents);
    });
    result
}

pub fn slider<Num: egui::emath::Numeric>(
    ui: &mut Ui,
    theme: Theme,
    value: &mut Num,
    range: std::ops::RangeInclusive<Num>,
    width: f32,
    tooltip: &str,
) -> Response {
    let min = range.start().to_f64();
    let max = range.end().to_f64();
    let mut current = (*value).to_f64();
    let width = if ui.available_width() < 48.0 {
        width
    } else {
        width.min(ui.available_width())
    };
    let (rect, mut response) =
        ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click_and_drag());
    let track_left = rect.left() + 8.0;
    let track_right = rect.right() - 8.0;
    let track_width = (track_right - track_left).max(1.0);
    if ui.is_enabled() && (response.dragged() || response.clicked()) {
        if let Some(pos) = response.interact_pointer_pos() {
            let t = ((pos.x - track_left) / track_width).clamp(0.0, 1.0) as f64;
            current = min + (max - min) * t;
            *value = Num::from_f64(current);
            response.mark_changed();
        }
    }
    let t = if max > min {
        ((current - min) / (max - min)).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let track = Rect::from_center_size(
        Pos2::new((track_left + track_right) * 0.5, rect.center().y),
        Vec2::new(track_width, 4.0),
    );
    ui.painter().rect_filled(track, 999.0, theme.border);
    let fill = Rect::from_min_max(
        track.left_top(),
        Pos2::new(track.left() + track.width() * t, track.bottom()),
    );
    ui.painter().rect_filled(fill, 999.0, theme.accent);
    let thumb = Pos2::new(track.left() + track.width() * t, track.center().y);
    ui.painter()
        .circle(thumb, 8.0, theme.accent, Stroke::new(2.0_f32, theme.surface));
    tip(response, tooltip)
}

pub fn slider_committed(response: &Response) -> bool {
    response.drag_stopped() || (response.changed() && !response.dragged())
}

#[derive(Clone)]
struct EqDrag {
    band: usize,
    start: Vec<i8>,
}

fn eq_from_y(y: f32, track_top: f32, track_h: f32) -> i8 {
    let t = (1.0 - ((y - track_top) / track_h.max(1.0))).clamp(0.0, 1.0);
    let db = ((t * 20.0) - 10.0).round().clamp(-10.0, 10.0) as i8;
    crate::config::clamp_eq_db(db)
}

fn nearby_weight(dist: usize) -> f32 {
    match dist {
        0 => 1.0,
        1 => 0.55,
        2 => 0.25,
        _ => 0.0,
    }
}

fn short_eq_label(label: &str) -> String {
    label
        .replace(" kHz", "k")
        .replace(" Hz", "")
}

/// One edit of the graphic equalizer.
#[derive(Clone, Copy, Default)]
pub struct EqEdit {
    /// A band value changed on this frame.
    pub changed: bool,
    /// The drag or click that changed the curve has ended.
    pub finished: bool,
}

/// Horizontal graphic EQ: one vertical fader per band, with a dB scale.
pub fn graphic_eq(
    ui: &mut Ui,
    theme: Theme,
    id: &str,
    bands: &mut [i8],
    labels: &[&str],
    link_nearby: bool,
) -> EqEdit {
    let count = bands.len().min(labels.len());
    if count == 0 {
        return EqEdit::default();
    }

    let width = ui.available_width().max(160.0);
    let scale_w = 52.0;
    let track_pad = 8.0;
    let track_h = 168.0;
    let label_h = 36.0;
    let height = track_pad + track_h + label_h;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());

    let track_top = rect.top() + track_pad;
    let track_bottom = track_top + track_h;
    let bands_left = rect.left() + scale_w;
    let bands_right = rect.right() - 8.0;
    let bands_width = (bands_right - bands_left).max(1.0);
    let band_w = bands_width / count as f32;
    let use_short = band_w < 44.0;

    let painter = ui.painter();
    for (db, text) in [(10, "+10"), (5, "+5"), (0, "0"), (-5, "-5"), (-10, "-10")] {
        let t = (10 - db) as f32 / 20.0;
        let y = track_top + track_h * t;
        let galley = painter.layout_no_wrap(
            format!("{text} dB"),
            FontId::new(10.0, FontFamily::Proportional),
            theme.muted,
        );
        painter.galley(
            Pos2::new(rect.left(), y - galley.size().y * 0.5),
            galley,
            theme.muted,
        );
        painter.hline(
            bands_left..=bands_right,
            y,
            Stroke::new(1.0_f32, theme.border),
        );
    }

    let drag_id = ui.id().with(id).with("drag");
    let mut edit = EqEdit::default();
    let mut drag = ui.data(|d| d.get_temp::<EqDrag>(drag_id));
    let before = bands[..count].to_vec();

    for i in 0..count {
        let cx = bands_left + band_w * (i as f32 + 0.5);
        let hit = Rect::from_center_size(
            Pos2::new(cx, (track_top + track_bottom) * 0.5),
            Vec2::new(band_w.max(18.0), track_h + 8.0),
        );
        let response = ui.interact(hit, ui.id().with(id).with(i), Sense::click_and_drag());

        if response.double_clicked() {
            bands[i] = 0;
            edit.finished = true;
        } else if response.drag_started() {
            drag = Some(EqDrag {
                band: i,
                start: bands.to_vec(),
            });
        }

        if (response.dragged() || response.clicked()) && !response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let next = eq_from_y(pos.y, track_top, track_h);
                if link_nearby && response.dragged() {
                    let start = drag
                        .as_ref()
                        .filter(|d| d.band == i)
                        .map(|d| d.start.clone())
                        .unwrap_or_else(|| bands.to_vec());
                    let delta = next as i16 - start.get(i).copied().unwrap_or(bands[i]) as i16;
                    for (j, band) in bands.iter_mut().enumerate().take(count) {
                        let dist = j.abs_diff(i);
                        let weight = nearby_weight(dist);
                        if weight == 0.0 {
                            continue;
                        }
                        let base = start.get(j).copied().unwrap_or(*band) as f32;
                        *band = crate::config::clamp_eq_db(
                            (base + delta as f32 * weight).round().clamp(-10.0, 10.0) as i8,
                        );
                    }
                } else {
                    bands[i] = next;
                }
            }
        }

        if response.drag_stopped() || (response.clicked() && !response.dragged()) {
            edit.finished = true;
        }

        let db = crate::config::clamp_eq_db(bands[i]);
        let t = (10 - db) as f32 / 20.0;
        let thumb_y = track_top + track_h * t;
        let zero_y = track_top + track_h * 0.5;
        let track = Rect::from_center_size(Pos2::new(cx, (track_top + track_bottom) * 0.5), Vec2::new(3.0, track_h));
        ui.painter().rect_filled(track, 999.0, theme.border);
        let fill_top = thumb_y.min(zero_y);
        let fill_bottom = thumb_y.max(zero_y);
        if (fill_bottom - fill_top) > 0.5 {
            let fill = Rect::from_min_max(
                Pos2::new(cx - 1.5, fill_top),
                Pos2::new(cx + 1.5, fill_bottom),
            );
            ui.painter().rect_filled(fill, 999.0, theme.accent);
        }
        let thumb_r = if response.hovered() || response.dragged() { 8.0 } else { 7.0 };
        ui.painter().circle(
            Pos2::new(cx, thumb_y),
            thumb_r,
            theme.accent,
            Stroke::new(2.0_f32, theme.surface),
        );

        let freq = if use_short {
            short_eq_label(labels[i])
        } else {
            labels[i].to_string()
        };
        let freq_galley = ui.painter().layout_no_wrap(
            freq,
            FontId::new(10.0, FontFamily::Proportional),
            theme.muted,
        );
        ui.painter().galley(
            Pos2::new(cx - freq_galley.size().x * 0.5, track_bottom + 6.0),
            freq_galley,
            theme.muted,
        );

        let value_text = if db > 0 {
            format!("+{db} dB")
        } else {
            format!("{db} dB")
        };
        let value_galley = ui.painter().layout_no_wrap(
            value_text,
            FontId::new(10.0, FontFamily::Proportional),
            theme.text,
        );
        ui.painter().galley(
            Pos2::new(
                cx - value_galley.size().x * 0.5,
                track_bottom + 18.0,
            ),
            value_galley,
            theme.text,
        );

        let _ = tip(
            response,
            &format!(
                "Set the {} band from -10 dB to +10 dB. Double-click to return it to 0 dB.",
                labels[i]
            ),
        );
    }

    if let Some(state) = drag {
        ui.data_mut(|d| d.insert_temp(drag_id, state));
    }
    edit.changed = bands[..count] != before;
    if edit.finished {
        ui.data_mut(|d| d.remove::<EqDrag>(drag_id));
    }

    edit
}

pub fn text_field(ui: &mut Ui, text: &mut String, hint: &str, tooltip: &str) -> Response {
    let width = fitted_width(ui, 220.0);
    let response = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(width)
            .min_size(Vec2::new(width, 32.0))
            .margin(egui::Margin::symmetric(12.0, 6.0)),
    );
    tip(response, tooltip)
}

pub fn about_pill(ui: &mut Ui, fill: Color32, text: Color32, label: &str, tooltip: &str) {
    let _ = about_pill_ex(ui, fill, text, label, None, tooltip, false);
}

pub fn about_pill_icon(
    ui: &mut Ui,
    fill: Color32,
    text: Color32,
    label: &str,
    glyph: char,
    tooltip: &str,
) -> Response {
    about_pill_ex(ui, fill, text, label, Some(glyph), tooltip, true)
}

fn about_pill_ex(
    ui: &mut Ui,
    fill: Color32,
    text: Color32,
    label: &str,
    glyph: Option<char>,
    tooltip: &str,
    clickable: bool,
) -> Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(11.0, FontFamily::Name("Semibold".into())),
        text,
    );
    let extra = if glyph.is_some() { 16.0 } else { 0.0 };
    let size = Vec2::new(galley.size().x + 16.0 + extra, 20.0);
    let sense = if clickable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    ui.painter().rect_filled(rect, 999.0, fill);
    ui.painter().galley(
        Pos2::new(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0),
        galley,
        text,
    );
    if let Some(glyph) = glyph {
        ui.painter().text(
            Pos2::new(rect.right() - 12.0, rect.center().y),
            Align2::CENTER_CENTER,
            glyph.to_string(),
            icon_font(12.0),
            text,
        );
    }
    tip(response, tooltip)
}

pub fn muted_caption(ui: &mut Ui, theme: Theme, text: &str) {
    ui.label(egui::RichText::new(text).size(12.0).color(theme.muted));
}

pub fn sub_heading(ui: &mut Ui, theme: Theme, text: &str) {
    ui.add_space(12.0);
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .font(FontId::new(12.0, FontFamily::Name("Bold".into())))
            .color(theme.muted),
    );
    ui.add_space(6.0);
}

pub fn person_link(
    ui: &mut Ui,
    theme: Theme,
    avatar: Option<&TextureHandle>,
    name: &str,
    tooltip: &str,
) -> Response {
    let galley = ui.painter().layout_no_wrap(
        name.to_string(),
        FontId::new(13.0, FontFamily::Proportional),
        theme.text,
    );
    let size = Vec2::new(28.0 + 8.0 + galley.size().x, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let color = if response.hovered() {
        theme.accent
    } else {
        theme.text
    };
    let avatar_rect = Rect::from_min_size(rect.left_top(), Vec2::splat(28.0));
    if let Some(avatar) = avatar {
        egui::Image::from_texture(SizedTexture::from_handle(avatar))
            .rounding(14.0)
            .paint_at(ui, avatar_rect);
    } else {
        ui.painter()
            .circle_filled(avatar_rect.center(), 14.0, theme.surface_hover);
        ui.painter().text(
            avatar_rect.center(),
            Align2::CENTER_CENTER,
            ICON_PERSON,
            icon_font(18.0),
            theme.muted,
        );
    }
    ui.painter().galley(
        Pos2::new(
            rect.left() + 36.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    tip(response, tooltip)
}

pub fn status_row(ui: &mut Ui, theme: Theme, glyph: char, name: &str, connected: bool) {
    let (fill, text, label) = if connected {
        (theme.success_soft, theme.success, "Connected")
    } else {
        (theme.surface_hover, theme.muted, "Not found")
    };
    ui.horizontal(|ui| {
        icon(ui, glyph, 14.0, theme.muted);
        ui.label(egui::RichText::new(name).size(12.0).color(theme.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            about_pill(
                ui,
                fill,
                text,
                label,
                if connected {
                    "This device is connected."
                } else {
                    "This device is not connected."
                },
            );
        });
    })
    .response
    .on_hover_text(if connected {
        format!("{name} is connected.")
    } else {
        format!("{name} is not connected.")
    });
}

pub fn card_gap(ui: &mut Ui) {
    let extra = (CARD_GAP - ui.spacing().item_spacing.y).max(0.0);
    ui.add_space(extra);
}

pub fn link(ui: &mut Ui, label: &str, tooltip: &str) -> Response {
    tip(ui.link(label), tooltip)
}

pub fn about_link(ui: &mut Ui, theme: Theme, label: &str, tooltip: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(13.0, FontFamily::Proportional),
        theme.accent,
    );
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::click());
    ui.painter().galley(rect.left_top(), galley, theme.accent);
    if response.hovered() {
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 1.0,
            Stroke::new(1.0_f32, theme.accent),
        );
    }
    tip(response, tooltip)
}
