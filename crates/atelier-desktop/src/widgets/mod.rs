pub mod crop_canvas;
pub mod field_editor;
pub mod foil_modal;
pub mod voice_panel;

use atelier_core::cards::{SlotDescriptor, SlotKind};
use eframe::egui::{self, vec2, Rect, Ui};

pub fn aspect(s: &SlotDescriptor) -> f32 {
    match s.kind {
        SlotKind::Header => 5.,
        SlotKind::Face => 848. / 1024.,
        _ => s.size.map_or(1., |(w, h)| w as f32 / h as f32),
    }
}
pub fn fit(rect: Rect, ratio: f32) -> Rect {
    let w = rect.width().min(rect.height() * ratio);
    Rect::from_center_size(rect.center(), vec2(w, w / ratio))
}
pub fn checker(ui: &Ui, r: Rect) {
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    p.rect_filled(r, 0, ui.visuals().faint_bg_color);
    let step = 12.;
    for row in 0..(r.height() / step).ceil() as usize {
        for col in (row % 2..(r.width() / step).ceil() as usize).step_by(2) {
            let origin = r.min + vec2(col as f32, row as f32) * step;
            p.rect_filled(
                Rect::from_min_size(origin, egui::Vec2::splat(step)),
                0,
                ui.visuals().extreme_bg_color,
            );
        }
    }
}
