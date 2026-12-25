use crate::{theme::*, views::card_editor::CardEditor};
use atelier_core::cards::{CropEdit, SlotKind};
use atelier_master::battle_field::Coordinates;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Ui, Vec2};

fn edit(before: Coordinates, after: Coordinates) -> Option<CropEdit> {
    let states: Vec<_> = (0..3)
        .filter(|i| before[4 * i..4 * i + 4] != after[4 * i..4 * i + 4])
        .collect();
    (!states.is_empty()).then_some(CropEdit {
        before,
        after,
        states: Some(states),
        compatible: None,
    })
}
fn window(state: usize) -> [f32; 4] {
    if state == 2 {
        [0.012, 0.348, 0.974, 0.594]
    } else {
        [0.065, 0.075, 0.868, 0.86]
    }
}
fn viewport(uv: &[f32], state: usize) -> Rect {
    let [left, bottom, w, h] = window(state);
    Rect::from_min_size(
        pos2(uv[2] + uv[0] * left, 1. - uv[3] - uv[1] * (bottom + h)),
        vec2(uv[0] * w, uv[1] * h),
    )
}
fn adjust(uv: &mut [f32], state: usize, pan: Vec2, scale: f32) {
    let [left, bottom, w, h] = window(state);
    let height = if uv[0] > 0. {
        uv[1] * scale / uv[0]
    } else {
        scale
    };
    uv[2] -= pan.x * uv[0] * w + (scale - uv[0]) * (left + w / 2.);
    uv[3] += pan.y * uv[1] * h - (height - uv[1]) * (bottom + h / 2.);
    uv[0] = scale;
    uv[1] = height;
}
fn aperture(rect: Rect, state: usize) -> Rect {
    let [x, y, w, h] = if state == 2 {
        [29., 52., 198., 149.]
    } else {
        [64., 49., 128., 154.]
    };
    Rect::from_min_size(
        rect.min + vec2(x, y) * rect.width() / 256.,
        vec2(w, h) * rect.width() / 256.,
    )
}

pub struct FieldEditor {
    group: u32,
    before: Coordinates,
    defaults: Coordinates,
    value: Coordinates,
    status: &'static str,
}
impl FieldEditor {
    pub fn new(editor: &CardEditor, group: u32) -> Option<Self> {
        let &(before, defaults) = editor.data.fields.get(&group)?.as_ref().ok()?;
        let pending = if group == 0 {
            editor.draft.field.as_ref()
        } else {
            editor.draft.variant_fields.get(&group)
        };
        Some(Self {
            group,
            before: pending.map_or(before, |p| p.before),
            defaults,
            value: pending.map_or(before, |p| p.after),
            status: "拖动卡面调整位置",
        })
    }
    fn save(&mut self, editor: &mut CardEditor) {
        let patch = edit(self.before, self.value);
        if self.group == 0 {
            editor.draft.field = patch;
            if editor.draft.field.is_none() {
                editor.draft.source_variant = None;
            }
        } else if let Some(patch) = patch {
            editor.draft.variant_fields.insert(self.group, patch);
        } else {
            editor.draft.variant_fields.remove(&self.group);
        }
        self.status = "取景已保存，点击“备份并替换”写入游戏。";
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut CardEditor,
        index: usize,
        live: Option<(egui::TextureId, Rect)>,
    ) {
        ui.heading("战场取景");
        ui.columns(3, |cols| {
            for (state, col) in cols.iter_mut().enumerate() {
                col.strong(["常态", "进化", "超进化"][state]);
                let size = col.available_width().min(256.);
                let (rect, response) = col.allocate_exact_size(Vec2::splat(size), Sense::drag());
                let bg = col.visuals().extreme_bg_color;
                col.painter().rect_filled(rect, 0, bg);
                let Some(face) = editor.data.slots.iter().position(|s| {
                    s.kind == SlotKind::Face
                        && s.variant == self.group
                        && s.state == u8::from(state != 0)
                }) else {
                    col.weak("无对应卡面");
                    continue;
                };
                let target = aperture(rect, state);
                let range = state * 4..state * 4 + 4;
                let uv = &mut self.value[range.clone()];
                let mut scale = uv[0];
                col.label("取景范围");
                col.spacing_mut().slider_width = size;
                let changed = col
                    .add(
                        egui::Slider::new(&mut scale, 0.1..=1.5)
                            .clamping(egui::SliderClamping::Edits)
                            .step_by(0.001)
                            .show_value(false),
                    )
                    .changed();
                if response.dragged() || changed {
                    adjust(uv, state, response.drag_delta() / target.size(), scale);
                    self.status = "取景已调整，点击保存取景。";
                }
                response.on_hover_cursor(egui::CursorIcon::Grab);
                if pill_button(col, "恢复默认位置").clicked() {
                    uv.copy_from_slice(&self.defaults[range]);
                    self.status = "取景已调整，点击保存取景。";
                }
                let unit = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
                let (id, draw) = live
                    .filter(|_| face == index)
                    .unwrap_or((editor.texture(face).id(), unit));
                let source = viewport(uv, state);
                let visible = source.intersect(unit).intersect(draw);
                if visible.is_positive() {
                    let dst =
                        egui::emath::RectTransform::from_to(source, target).transform_rect(visible);
                    let tex =
                        egui::emath::RectTransform::from_to(draw, unit).transform_rect(visible);
                    col.painter().image(id, dst, tex, egui::Color32::WHITE);
                }
                if let Some((frame, outside)) = editor.frames.get(&state) {
                    col.painter().image(outside.id(), rect, unit, bg);
                    egui::Image::new(frame).paint_at(col, rect);
                } else {
                    col.weak("边框未下载");
                }
            }
        });
        if primary_pill_button(ui, "保存取景").clicked() {
            self.save(editor);
        }
        ui.colored_label(accent(ui), self.status);
    }
}

pub fn restore(editor: &mut CardEditor, index: usize) {
    let s = &editor.data.slots[index];
    if let Some(mut fields) = FieldEditor::new(editor, s.variant) {
        let range = if s.state == 0 { 0..4 } else { 4..12 };
        fields.value[range.clone()].copy_from_slice(&fields.defaults[range]);
        fields.save(editor);
    }
}

#[test]
fn independent_states_centered_zoom_and_reset() {
    let before = [1., 1., 0., 0., 1., 1., 0., 0., 1., 1., 0., 0.];
    let mut after = before;
    for state in 0..3 {
        let uv = &mut after[state * 4..state * 4 + 4];
        let center = viewport(uv, state).center();
        adjust(uv, state, Vec2::ZERO, 0.5);
        assert!(viewport(uv, state).center().distance(center) < 1e-5);
        adjust(uv, state, vec2(0.2, -0.1), 0.5);
        assert!(viewport(uv, state).center().x < center.x);
    }
    let patch = edit(before, after).unwrap();
    assert_eq!(patch.after, after);
    assert_eq!(patch.states.unwrap(), [0, 1, 2]);
    after[..8].copy_from_slice(&before[..8]);
    assert_eq!(edit(before, after).unwrap().states.unwrap(), [2]);
    assert!(edit(before, before).is_none());
}
