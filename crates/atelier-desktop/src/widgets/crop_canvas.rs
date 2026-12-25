use super::field_editor::FieldEditor;
use crate::{theme::*, views::card_editor::CardEditor, worker::WorkerCommand};
use atelier_core::cards::SlotKind;
use eframe::egui::{self, vec2, Rect, Sense, TextureHandle, Ui, Vec2};
use image::RgbaImage;
use std::sync::Arc;

pub enum CropSource {
    Current,
    Png(Vec<u8>),
    Pixels(Arc<RgbaImage>),
}
fn unit() -> Rect {
    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.))
}
// Use the same normalized destination rectangle for the canvas, live field
// texture coordinates and full-resolution worker render.
#[derive(Clone, Copy)]
pub struct CropView {
    offset: Vec2,
    zoom: f32,
    extent: Vec2,
    anchor: Vec2,
    center: Vec2,
}
impl Default for CropView {
    fn default() -> Self {
        Self {
            offset: Vec2::ZERO,
            zoom: 1.,
            extent: Vec2::splat(1.),
            anchor: Vec2::splat(0.5),
            center: Vec2::splat(0.5),
        }
    }
}
impl CropView {
    fn cover(ratio: f32, canvas: f32, bounds: Rect) -> Self {
        let scale = ratio / (canvas * bounds.aspect_ratio());
        Self {
            extent: bounds.size() * vec2(scale.max(1.), (1. / scale).max(1.)),
            anchor: bounds.center().to_vec2(),
            center: bounds.center().to_vec2(),
            ..Default::default()
        }
    }
    fn rect(self, canvas: Rect) -> Rect {
        let center = self.anchor + (self.center - self.anchor) * self.zoom + self.offset;
        Rect::from_center_size(
            canvas.min + center * canvas.size(),
            canvas.size() * self.extent * self.zoom,
        )
    }
    fn clamp_face(&mut self) {
        let limit = ((self.extent * self.zoom - Vec2::splat(1.)) * 0.5).max(Vec2::ZERO);
        self.offset = self.offset.clamp(-limit, limit);
    }
    pub fn render(
        self,
        src: &RgbaImage,
        (w, h): (u32, u32),
        mask: Option<&RgbaImage>,
    ) -> anyhow::Result<Vec<u8>> {
        let canvas = Rect::from_min_size(egui::Pos2::ZERO, vec2(w as f32, h as f32));
        let draw = self.rect(canvas);
        let clip = draw.intersect(canvas);
        let start = clip.min.round();
        let end = clip.max.round();
        let (width, height) = ((end.x - start.x) as u32, (end.y - start.y) as u32);
        anyhow::ensure!(width > 0 && height > 0, "图片已移出画布，请重置位置");
        let dims = vec2(src.width() as f32, src.height() as f32);
        let a = ((clip.min - draw.min) / draw.size() * dims).max(Vec2::ZERO);
        let b = ((clip.max - draw.min) / draw.size() * dims).min(dims);
        let mut output = if draw == canvas && src.dimensions() == (w, h) {
            src.clone()
        } else {
            let crop = atelier_tex::crop_lanczos3(
                src,
                width,
                height,
                [a.x.into(), a.y.into(), b.x.into(), b.y.into()],
            )?;
            let mut result = RgbaImage::new(w, h);
            image::imageops::replace(&mut result, &crop, start.x as i64, start.y as i64);
            result
        };
        if let Some(mask) = mask {
            anyhow::ensure!(mask.dimensions() == (w, h), "原始蒙版尺寸不符");
            for (p, m) in output.pixels_mut().zip(mask.pixels()) {
                p[3] = p[3].min(m[3]);
            }
        }
        Ok(atelier_tex::write_png(&output)?)
    }
}

pub struct CropCanvas {
    index: usize,
    view: CropView,
    image: Option<(Arc<RgbaImage>, TextureHandle)>,
    ratio: f32,
    bounds: Rect,
    field: Option<FieldEditor>,
    confirm_restore: bool,
    choose_face: bool,
    from_face: bool,
}
impl CropCanvas {
    pub fn new(editor: &CardEditor, index: usize) -> Self {
        let s = &editor.data.slots[index];
        let bounds = editor.textures[&index].bounds;
        Self {
            index,
            view: CropView {
                anchor: bounds.center().to_vec2(),
                ..Default::default()
            },
            image: None,
            ratio: super::aspect(s),
            bounds,
            field: FieldEditor::new(editor, s.variant),
            confirm_restore: false,
            choose_face: false,
            from_face: false,
        }
    }
    pub fn width(&self, editor: &CardEditor) -> f32 {
        if editor.data.slots[self.index].kind == SlotKind::Face && editor.data.card.typ == 1 {
            1460.
        } else {
            840.
        }
    }
    pub fn set(&mut self, image: Arc<RgbaImage>, texture: TextureHandle, aligned: bool) {
        self.view = if aligned {
            CropView {
                anchor: self.bounds.center().to_vec2(),
                ..Default::default()
            }
        } else {
            let ratio = if self.from_face {
                848. / 1024.
            } else {
                image.width() as f32 / image.height() as f32
            };
            CropView::cover(ratio, self.ratio, self.bounds)
        };
        self.from_face = false;
        self.image = Some((image, texture));
    }
    fn draw(
        &mut self,
        ui: &mut Ui,
        editor: &CardEditor,
        rect: Rect,
        response: egui::Response,
        face: bool,
    ) {
        if response.dragged() {
            self.view.offset += response.drag_delta() / rect.size();
        }
        if response.hovered() {
            let wheel = ui.input_mut(|input| std::mem::take(&mut input.smooth_scroll_delta.y));
            self.view.zoom =
                (self.view.zoom * (wheel * 0.003).exp()).clamp(if face { 1. } else { 0.25 }, 5.);
        }
        if face {
            self.view.clamp_face();
        }
        response.on_hover_cursor(egui::CursorIcon::Grab);
        let texture = self
            .image
            .as_ref()
            .map(|(_, t)| t)
            .unwrap_or_else(|| editor.texture(self.index));
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if editor.textures[&self.index].mask.is_some() {
            p.rect_filled(rect, 0, egui::Color32::BLACK);
        } else {
            super::checker(ui, rect);
        }
        p.image(
            texture.id(),
            self.view.rect(rect),
            unit(),
            egui::Color32::WHITE,
        );
        if let Some(mask) = &editor.textures[&self.index].mask {
            egui::Image::new(mask).paint_at(ui, rect);
        }
    }
    fn render(&self, editor: &CardEditor) -> WorkerCommand {
        let slot = &editor.data.slots[self.index];
        let source = if let Some((image, _)) = &self.image {
            CropSource::Pixels(image.clone())
        } else if let Some(edit) = editor.draft.images.get(&slot.asset) {
            CropSource::Png(edit.png.clone())
        } else {
            CropSource::Current
        };
        WorkerCommand::RenderCrop {
            card_id: editor.data.card.id,
            slot_index: self.index,
            source,
            view: self.view,
        }
    }
    fn tools(&mut self, ui: &mut Ui, face: bool) {
        toolbar_row(ui, CONTROL_H, |ui| {
            ui.label("缩放");
            ui.spacing_mut().slider_width = (ui.available_width() - 200.).clamp(60., 340.);
            ui.add(
                egui::Slider::new(&mut self.view.zoom, (if face { 1. } else { 0.25 })..=5.)
                    .step_by(0.01)
                    .suffix("×"),
            );
            if face {
                self.view.clamp_face();
            }
            if pill_button(ui, "重置位置").clicked() {
                self.view.offset = Vec2::ZERO;
                self.view.zoom = 1.;
            }
        });
    }
    fn compare(
        &mut self,
        ui: &mut Ui,
        editor: &CardEditor,
        close: &mut bool,
    ) -> Option<WorkerCommand> {
        let mut cmd = None;
        let i = self.index;
        ui.columns(3, |cols| {
            for (n, col) in cols.iter_mut().enumerate() {
                col.strong(["原卡图", "当前卡图", "新卡图"][n]);
                let width = col.available_width().min(360. * self.ratio);
                let empty = n == 2 && self.image.is_none();
                let sense = if empty {
                    Sense::click()
                } else if n == 2 {
                    Sense::drag()
                } else {
                    Sense::hover()
                };
                let (rect, response) =
                    col.allocate_exact_size(vec2(width, width / self.ratio), sense);
                if empty {
                    let color = accent(col);
                    col.painter()
                        .rect_filled(rect, 8, col.visuals().faint_bg_color);
                    let points = [
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                        rect.left_top(),
                    ];
                    col.painter()
                        .extend(egui::Shape::dashed_line(&points, (1.5, color), 7., 5.));
                    col.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "＋",
                        egui::FontId::proportional(48.),
                        color,
                    );
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("添加新卡图")
                        .clicked()
                    {
                        cmd = Some(WorkerCommand::PickImage);
                    }
                } else if n == 2 {
                    self.draw(col, editor, rect, response, true);
                } else {
                    let texture = if n == 0 {
                        &editor.textures[&i].original
                    } else {
                        editor.texture(i)
                    };
                    egui::Image::new(texture)
                        .corner_radius(5)
                        .paint_at(col, rect);
                    if n == 1 && pill_button(col, "恢复原卡图").clicked() {
                        self.confirm_restore = true;
                    }
                }
            }
        });
        if self.confirm_restore {
            let follower = editor.data.card.typ == 1;
            ui.label(if follower {
                "恢复原卡图和横幅将重置对应状态的战场取景。确认恢复？"
            } else {
                "确认恢复原卡图和横幅？"
            });
            let available = !follower || self.field.is_some();
            action_row_right(ui, |ui| {
                if ui
                    .add_enabled_ui(available, |ui| danger_pill_button(ui, "确认恢复"))
                    .inner
                    .clicked()
                {
                    cmd = Some(WorkerCommand::RestoreFace {
                        card_id: editor.data.card.id,
                        slot_index: i,
                    });
                }
                if pill_button(ui, "取消").clicked() {
                    self.confirm_restore = false;
                }
            });
        } else {
            if self.image.is_some() {
                self.tools(ui, true);
            }
            action_row_right(ui, |ui| {
                if self.image.is_some() {
                    if primary_pill_button(ui, "确定裁切").clicked() {
                        cmd = Some(self.render(editor));
                    }
                    if pill_button(ui, "选择图片").clicked() {
                        cmd = Some(WorkerCommand::PickImage);
                    }
                }
                if pill_button(ui, "取消").clicked() {
                    *close = true;
                }
            });
        }
        cmd
    }
    fn field(&mut self, ui: &mut Ui, editor: &mut CardEditor) {
        let live = self
            .image
            .as_ref()
            .map(|(_, tex)| (tex.id(), self.view.rect(unit())));
        if let Some(field) = &mut self.field {
            field.show(ui, editor, self.index, live);
        } else {
            let group = editor.data.slots[self.index].variant;
            let err = editor
                .data
                .fields
                .get(&group)
                .and_then(|r| r.as_ref().err());
            ui.colored_label(DANGER, err.map_or("无法读取战场取景", String::as_str));
        }
    }
    fn position(
        &mut self,
        ui: &mut Ui,
        editor: &CardEditor,
        close: &mut bool,
    ) -> Option<WorkerCommand> {
        let mut cmd = None;
        let slot_index = self.index;
        let card_id = editor.data.card.id;
        let s = &editor.data.slots[slot_index];
        let width = ui.available_width().min(740.).min(360. * self.ratio);
        let (rect, response) = ui
            .vertical_centered(|ui| {
                ui.allocate_exact_size(vec2(width, width / self.ratio), Sense::drag())
            })
            .inner;
        self.draw(ui, editor, rect, response, false);
        self.tools(ui, false);
        let header = s.kind == SlotKind::Header;
        let faces: Vec<_> = editor
            .data
            .slots
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                f.kind == SlotKind::Face
                    && f.variant == s.variant
                    && (if header {
                        f.art == s.art && f.state == s.state
                    } else {
                        s.kind == SlotKind::Crest && (f.state == 0 || editor.data.card.typ == 1)
                    })
            })
            .collect();
        if self.choose_face {
            ui.strong("选择卡面");
            toolbar_row(ui, CONTROL_H, |ui| {
                for &(index, face) in &faces {
                    let pending = || editor.draft.images.get(&face.asset).map(|e| e.png.clone());
                    if header && pill_button(ui, "自动生成横幅").clicked() {
                        cmd = Some(WorkerCommand::GenerateHeader {
                            card_id,
                            face_art: face.art.clone(),
                            replacement_png: pending(),
                        });
                        self.choose_face = false;
                    }
                    if pill_button(
                        ui,
                        if header {
                            "完整卡面手动定位"
                        } else if face.state == 0 {
                            "进化前"
                        } else {
                            "进化后"
                        },
                    )
                    .clicked()
                    {
                        self.from_face = true;
                        cmd = Some(WorkerCommand::LoadFace {
                            card_id,
                            slot_index: index,
                            pending: pending(),
                        });
                        self.choose_face = false;
                    }
                }
                if pill_button(ui, "取消").clicked() {
                    self.choose_face = false;
                }
            });
            return cmd;
        }
        action_separator(ui);
        let mut confirm = false;
        split_row(
            ui,
            CONTROL_H,
            |ui| {
                if pill_button(ui, "选择图片").clicked() {
                    self.from_face = false;
                    cmd = Some(WorkerCommand::PickImage);
                }
                if !faces.is_empty() && pill_button(ui, "使用卡面").clicked() {
                    if !header && faces.len() == 1 {
                        let (index, face) = faces[0];
                        self.from_face = true;
                        cmd = Some(WorkerCommand::LoadFace {
                            card_id,
                            slot_index: index,
                            pending: editor.draft.images.get(&face.asset).map(|p| p.png.clone()),
                        });
                    } else {
                        self.choose_face = true;
                    }
                }
                if pill_button(ui, "恢复原图").clicked() {
                    cmd = Some(WorkerCommand::LoadSlotOriginal {
                        card_id,
                        slot_index,
                    });
                }
            },
            |ui| {
                confirm = primary_pill_button(ui, "确定").clicked();
                if pill_button(ui, "取消").clicked() {
                    *close = true;
                }
            },
        );
        if confirm {
            cmd = Some(self.render(editor));
        }
        cmd
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut CardEditor,
        close: &mut bool,
    ) -> Option<WorkerCommand> {
        let s = &editor.data.slots[self.index];
        let (w, h) = s.size?;
        ui.heading(&s.label);
        ui.weak(format!("{w} × {h}   ·   拖动图片定位，滚轮缩放"));
        if s.kind != SlotKind::Face {
            return self.position(ui, editor, close);
        }
        let follower = editor.data.card.typ == 1;
        if follower && ui.available_width() >= 1040. {
            let mut cmd = None;
            ui.columns(2, |cols| {
                cmd = self.compare(&mut cols[0], editor, close);
                self.field(&mut cols[1], editor);
            });
            cmd
        } else {
            let cmd = self.compare(ui, editor, close);
            if follower {
                ui.separator();
                self.field(ui, editor);
            }
            cmd
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cover_pan_zoom_and_mask() -> anyhow::Result<()> {
        let mut view = CropView::cover(2., 1., unit());
        let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(100.));
        assert_eq!(view.rect(canvas).left(), -50.);
        view.offset.x = 0.5;
        assert_eq!(view.rect(canvas).left(), 0.);
        let img = RgbaImage::from_pixel(32, 16, image::Rgba([255, 32, 40, 255]));
        let mask = RgbaImage::from_fn(10, 8, |x, _| {
            image::Rgba([0, 0, 0, if x == 0 { 64 } else { 255 }])
        });
        let out = atelier_tex::read_png(&view.render(&img, (10, 8), Some(&mask))?)?;
        assert_eq!(out.dimensions(), (10, 8));
        assert_eq!(out[(0, 2)][3], 64);
        view.zoom = 0.5;
        view.offset = Vec2::ZERO;
        let out = atelier_tex::read_png(&view.render(&img, (10, 8), None)?)?;
        assert_eq!(out[(1, 0)][3], 0);
        assert_eq!(out[(1, 3)][3], 255);
        Ok(())
    }
    #[test]
    fn identity_preserves_transparent_pixels() {
        let img = RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 0]));
        assert_eq!(
            atelier_tex::read_png(&CropView::default().render(&img, (8, 8), None).unwrap())
                .unwrap(),
            img
        );
    }
}
