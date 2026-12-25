use crate::motion::{hover_t, lerp_color, press_t};
use eframe::egui::{
    self, vec2, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Response,
    Sense, Stroke, StrokeKind, TextStyle, Ui, Visuals,
};

pub const CONTROL_H: f32 = 34.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
pub const DANGER: Color32 = rgb(0xc93642);

pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode) {
    let dark = mode == ThemeMode::Dark;
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let color = |light, dark_hex| rgb(if dark { dark_hex } else { light });
    let blue = color(0x244aff, 0x4c6fff);
    let text = color(0x101319, 0xf5f7ff);
    let border = color(0xd5dbe5, 0x2d3648);
    v.panel_fill = color(0xffffff, 0x12161f);
    v.window_fill = color(0xffffff, 0x1a202d);
    v.window_stroke = Stroke::new(1_f32, border);
    v.window_corner_radius = CornerRadius::same(14);
    v.faint_bg_color = color(0xfafbfd, 0x1a202d);
    v.extreme_bg_color = color(0xeef1f6, 0x232c3b);
    v.text_edit_bg_color = Some(v.panel_fill);
    v.weak_text_color = Some(color(0x596174, 0xb9c4da));
    v.hyperlink_color = blue;
    v.selection.bg_fill = blue;
    v.selection.stroke = Stroke::new(1_f32, Color32::WHITE);
    for (w, fill, edge) in [
        (&mut v.widgets.noninteractive, v.window_fill, border),
        (
            &mut v.widgets.inactive,
            v.window_fill,
            color(0xc6cbd3, 0x39455e),
        ),
        (&mut v.widgets.hovered, color(0xeff2ff, 0x263457), blue),
        (&mut v.widgets.active, color(0xdfe6ff, 0x314478), blue),
        (&mut v.widgets.open, v.extreme_bg_color, blue),
    ] {
        w.weak_bg_fill = fill;
        w.bg_fill = fill;
        w.bg_stroke = Stroke::new(1_f32, edge);
        w.fg_stroke = Stroke::new(1.5_f32, text);
        w.corner_radius = CornerRadius::same(8);
        w.expansion = 0.;
    }
    let theme = if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme);
    ctx.style_mut_of(theme, |s| {
        s.visuals = v;
        s.spacing.item_spacing = vec2(10., 10.);
        s.spacing.button_padding = vec2(14., 6.);
        s.spacing.interact_size.y = CONTROL_H;
        s.spacing.window_margin = Margin::same(22);
        for (style, size) in [
            (TextStyle::Body, 15.),
            (TextStyle::Button, 15.),
            (TextStyle::Heading, 24.),
        ] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
    });
}

pub fn gradient(p: &egui::Painter, rect: egui::Rect, radius: f32, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    let steps = if radius > 0. { 32 } else { 1 };
    for i in 0..=steps {
        let t = (1. - (std::f32::consts::PI * i as f32 / steps as f32).cos()) * 0.5;
        let y = rect.height() * t;
        let d = (radius - y.min(rect.height() - y)).max(0.);
        let inset = radius - (radius * radius - d * d).max(0.).sqrt();
        for x in [rect.left() + inset, rect.right() - inset] {
            mesh.colored_vertex(egui::pos2(x, rect.top() + y), top.lerp_to_gamma(bottom, t));
        }
        if i > 0 {
            let j = 2 * i;
            mesh.add_triangle(j - 2, j - 1, j);
            mesh.add_triangle(j, j - 1, j + 1);
        }
    }
    p.add(mesh);
}

// The CJK fallback is a regular face. Overstrike slightly for bold captions.
pub fn bold_text(
    p: &egui::Painter,
    pos: egui::Pos2,
    align: Align2,
    text: &str,
    size: f32,
    color: Color32,
) {
    let galley = p.layout_no_wrap(text.to_owned(), FontId::proportional(size), color);
    let origin = align.anchor_size(pos, galley.size()).min;
    p.galley(origin, galley.clone(), color);
    p.galley(origin + vec2((size / 26.).max(0.65), 0.), galley, color);
}

pub fn accent(ui: &Ui) -> Color32 {
    ui.visuals().selection.bg_fill
}
pub fn toolbar_row<R>(ui: &mut Ui, height: f32, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_height(height);
            add_contents(ui)
        },
    )
    .inner
}
pub fn split_row(
    ui: &mut Ui,
    height: f32,
    left: impl FnOnce(&mut Ui),
    right: impl FnOnce(&mut Ui),
) {
    toolbar_row(ui, height, |ui| {
        left(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
}
pub fn action_separator(ui: &mut Ui) {
    ui.add_space(6.);
    ui.separator();
    ui.add_space(6.);
}
pub fn action_row_right(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    action_separator(ui);
    split_row(ui, CONTROL_H, |_| {}, add_contents);
}
pub fn page_container(ui: &mut Ui, max_width: f32, add_contents: impl FnOnce(&mut Ui)) {
    let area = ui.available_rect_before_wrap();
    let pad = ((area.width() - max_width) / 2.).max(24.);
    let rect = area.shrink2(vec2(pad, 20.));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_width(rect.width());
        add_contents(ui);
    });
    ui.add_space(20.);
}
pub fn fixed_label(ui: &mut Ui, width: f32, label: &str) {
    row_label(ui, width, label, 15.);
}
pub fn row_label(ui: &mut Ui, width: f32, label: &str, size: f32) {
    let galley = egui::WidgetText::from(egui::RichText::new(label).size(size)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width,
        TextStyle::Body,
    );
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, CONTROL_H.max(galley.size().y)), Sense::hover());
    if galley.elided {
        response.on_hover_text(label);
    }
    ui.painter().galley(
        rect.left_center() - vec2(0., galley.size().y / 2.),
        galley,
        ui.visuals().text_color(),
    );
}
pub fn styled_text_edit(ui: &mut Ui, text: &mut String, width: f32, hint: &str) -> Response {
    let bg = ui.painter().add(egui::Shape::Noop);
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .frame(false)
            .margin(Margin::symmetric(10, 0))
            .vertical_align(Align::Center)
            .min_size(vec2(0., CONTROL_H))
            .desired_width((width - 20.).max(0.))
            .hint_text(hint),
    );
    let t = hover_t(ui, r.id, r.has_focus());
    let edge = lerp_color(ui.visuals().widgets.inactive.bg_stroke.color, accent(ui), t);
    ui.painter().set(
        bg,
        egui::Shape::rect_filled(r.rect, 9, ui.visuals().panel_fill),
    );
    ui.painter()
        .rect_stroke(r.rect, 9, (1. + t, edge), StrokeKind::Inside);
    r
}
pub fn pill_width(ui: &Ui, label: &str) -> f32 {
    let text = ui.painter().layout_no_wrap(
        label.into(),
        TextStyle::Button.resolve(ui.style()),
        Color32::WHITE,
    );
    (text.size().x + 2. * ui.spacing().button_padding.x)
        .ceil()
        .max(68.)
}
fn pill(ui: &mut Ui, label: &str, fill: Option<Color32>) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(pill_width(ui, label), CONTROL_H), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let t = hover_t(ui, response.id, response.hovered() || response.has_focus());
    let down = press_t(ui, response.id, response.is_pointer_button_down_on());
    let rect = rect.shrink(down).translate(vec2(0., down));
    let widgets = &ui.visuals().widgets;
    let (bg, edge, text) = if let Some(base) = fill {
        (
            lerp_color(base, Color32::BLACK, 0.10 * t + 0.08 * down),
            lerp_color(base, Color32::BLACK, 0.22 * t),
            Color32::WHITE,
        )
    } else {
        (
            lerp_color(widgets.inactive.bg_fill, widgets.hovered.bg_fill, t),
            lerp_color(widgets.inactive.bg_stroke.color, accent(ui), t),
            ui.visuals().strong_text_color(),
        )
    };
    ui.painter()
        .rect(rect, 17, bg, (1., edge), StrokeKind::Inside);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        TextStyle::Button.resolve(ui.style()),
        text,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
pub fn pill_button(ui: &mut Ui, label: &str) -> Response {
    pill(ui, label, None)
}
pub fn primary_pill_button(ui: &mut Ui, label: &str) -> Response {
    pill(ui, label, Some(accent(ui)))
}
pub fn danger_pill_button(ui: &mut Ui, label: &str) -> Response {
    pill(ui, label, Some(DANGER))
}
pub fn card_frame(ui: &Ui) -> Frame {
    Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().window_stroke)
        .corner_radius(10)
        .inner_margin(16)
}
pub fn modal_frame(ctx: &egui::Context) -> Frame {
    Frame::window(&ctx.style()).corner_radius(14)
}
pub fn badge(ui: &mut Ui, label: &str) {
    let color = if ui.visuals().dark_mode {
        rgb(0xb7c8ff)
    } else {
        accent(ui)
    };
    let text = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::proportional(14.), color);
    let (rect, _) = ui.allocate_exact_size(vec2(text.size().x + 20., 26.), Sense::hover());
    ui.painter()
        .rect_filled(rect, 13, ui.visuals().widgets.hovered.bg_fill);
    ui.painter()
        .galley(rect.center() - text.size() / 2., text, color);
}

#[test]
fn toolbar_controls_share_a_center_and_do_not_expand_the_row() {
    let ctx = egui::Context::default();
    apply_theme(&ctx, ThemeMode::Light);
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let top = ui.cursor().top();
                let right = ui.available_rect_before_wrap().right();
                split_row(
                    ui,
                    38.,
                    |ui| {
                        let rect = styled_text_edit(ui, &mut String::new(), 210., "search").rect;
                        assert_eq!(rect.size(), vec2(210., CONTROL_H));
                        assert_eq!(rect.center().y, top + 19.);
                        badge(ui, "count");
                    },
                    |ui| {
                        let rect = pill_button(ui, "next").rect;
                        assert_eq!(rect.height(), CONTROL_H);
                        assert_eq!(rect.right(), right);
                        assert_eq!(rect.center().y, top + 19.);
                    },
                );
                assert_eq!(ui.cursor().top(), top + 38. + ui.spacing().item_spacing.y);
            });
        });
    });
}

#[test]
fn gallery_and_studio_palettes() {
    let ctx = egui::Context::default();
    for (mode, bg, accent) in [
        (ThemeMode::Light, 0xffffff, 0x244aff),
        (ThemeMode::Dark, 0x12161f, 0x4c6fff),
    ] {
        apply_theme(&ctx, mode);
        let style = ctx.style();
        assert_eq!(style.visuals.panel_fill, rgb(bg));
        assert_eq!(style.visuals.selection.bg_fill, rgb(accent));
        assert_eq!(style.visuals.widgets.hovered.bg_stroke.color, rgb(accent));
    }
}
