//! SaveDeck 다크 테마와 공통 위젯 (파이썬 v2 디자인을 따름).
use eframe::egui::{self, vec2, Color32, CornerRadius, FontFamily, FontId, Sense, Stroke, StrokeKind, TextStyle};

pub const BG: Color32 = Color32::from_rgb(0x10, 0x12, 0x18);
pub const CARD: Color32 = Color32::from_rgb(0x18, 0x1b, 0x23);
pub const CARD_ALT: Color32 = Color32::from_rgb(0x1f, 0x23, 0x2d);
pub const HOVER: Color32 = Color32::from_rgb(0x26, 0x2b, 0x37);
pub const SEL_BG: Color32 = Color32::from_rgb(0x24, 0x32, 0x56);
pub const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x3c);
pub const TEXT: Color32 = Color32::from_rgb(0xe8, 0xea, 0xf0);
pub const MUTED: Color32 = Color32::from_rgb(0x8a, 0x91, 0xa5);
pub const ACCENT: Color32 = Color32::from_rgb(0x5b, 0x8c, 0xff);
pub const GREEN: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x97);
pub const GREEN_DIM: Color32 = Color32::from_rgb(0x24, 0x5c, 0x47);
pub const RED: Color32 = Color32::from_rgb(0xff, 0x5d, 0x6c);
pub const YELLOW: Color32 = Color32::from_rgb(0xff, 0xc8, 0x57);
pub const YELLOW_DIM: Color32 = Color32::from_rgb(0x5c, 0x4a, 0x1f);
pub const LOG_BG: Color32 = Color32::from_rgb(0x0c, 0x0e, 0x13);
pub const LOG_TEXT: Color32 = Color32::from_rgb(0xb9, 0xc0, 0xd4);
pub const LOG_TIME: Color32 = Color32::from_rgb(0x5a, 0x60, 0x72);

/// 위쪽 칩과 버튼의 공통 높이
pub const H: f32 = 34.0;

pub fn apply(ctx: &egui::Context) {
    // 윈도우/리눅스가 밝은 테마여도 항상 다크 테마를 쓴다
    ctx.options_mut(|o| {
        o.theme_preference = egui::ThemePreference::Dark;
        // 화면 배율은 창 크기에 맞춰 자동으로 정한다 (app.rs fit_scale)
        o.zoom_with_keyboard = false;
        // 제목 표시줄 테마는 창을 만들 때 직접 지정한다 (titlebar.rs)
        o.sync_window_theme = false;
    });
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.window_corner_radius = CornerRadius::same(14);
    v.extreme_bg_color = LOG_BG;
    v.faint_bg_color = CARD_ALT;
    v.selection.bg_fill = SEL_BG;
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.hyperlink_color = ACCENT;
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, CARD, BORDER),
        (&mut v.widgets.inactive, CARD_ALT, BORDER),
        (&mut v.widgets.hovered, HOVER, Color32::from_rgb(0x3a, 0x41, 0x52)),
        (&mut v.widgets.active, Color32::from_rgb(0x1a, 0x1d, 0x26), ACCENT),
        (&mut v.widgets.open, CARD_ALT, ACCENT),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, stroke);
        w.fg_stroke = Stroke::new(1.0_f32, TEXT);
        w.corner_radius = CornerRadius::same(9);
    }
    ctx.set_visuals(v);

    ctx.all_styles_mut(|style| {
    style.text_styles = [
        (TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(14.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    });
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Normal,
    Danger,
}

fn styled(text: &str, kind: Kind) -> egui::Button<'static> {
    let (fill, color, stroke) = match kind {
        Kind::Primary => (ACCENT, Color32::WHITE, Stroke::NONE),
        Kind::Normal => (CARD_ALT, TEXT, Stroke::new(1.0_f32, BORDER)),
        Kind::Danger => (CARD_ALT, RED, Stroke::new(1.0_f32, BORDER)),
    };
    egui::Button::new(egui::RichText::new(text.to_owned()).color(color).size(13.5))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(9)
}

/// 높이 H 의 버튼
pub fn button(ui: &mut egui::Ui, text: &str, kind: Kind, enabled: bool) -> bool {
    ui.add_enabled(enabled, styled(text, kind).min_size(vec2(0.0, H))).clicked()
}

/// 너비를 지정한 높이 H 의 버튼
pub fn wide_button(ui: &mut egui::Ui, text: &str, kind: Kind, enabled: bool, width: f32) -> bool {
    ui.add_enabled(enabled, styled(text, kind).min_size(vec2(width, H))).clicked()
}

/// 상태 표시 칩 (버튼과 같은 높이)
pub fn chip(ui: &mut egui::Ui, text: &str, color: Color32, border: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(13.0), color);
    let size = vec2(galley.size().x + 32.0, H);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(rect, 9, CARD_ALT, Stroke::new(1.0_f32, border), StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
}

const CARD_MARGIN: f32 = 12.0;

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(14)
        .inner_margin(egui::Margin::same(CARD_MARGIN as i8))
}

/// 둥근 카드 영역 (높이는 내용에 맞춤)
pub fn card<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(egui::RichText::new(title).size(12.0).strong().color(MUTED));
            }
            add(ui)
        })
        .inner
}

/// 바깥 높이를 height 로 고정한 카드. 안쪽 내용은 ui.available_height() 로 남은 높이를 알 수 있다.
pub fn card_fixed<R>(ui: &mut egui::Ui, title: &str, height: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let inner = (height - 2.0 * CARD_MARGIN - 2.0).max(30.0);
    card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(inner);
            ui.set_max_height(inner);
            if !title.is_empty() {
                ui.label(egui::RichText::new(title).size(12.0).strong().color(MUTED));
            }
            add(ui)
        })
        .inner
}
