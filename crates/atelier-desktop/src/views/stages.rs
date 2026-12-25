use super::gallery::{apply_bar, grid, Tile};
use crate::{
    app::AtelierApp,
    motion::{segmented_control, toggle_switch},
    theme::*,
    worker::*,
};
use atelier_core::stages::{StageRecipe, StageStatus};
use eframe::egui::{self, vec2, Color32, Rect, RichText, Sense, Slider, TextureHandle, Ui, Vec2};

#[derive(Default)]
pub struct Stages {
    pub entries: Vec<StageStatus>,
    pub editor: StageEditor,
}

#[derive(Default)]
pub struct StageEditor {
    status: StageStatus,
    original: Option<(u32, u32)>,
    current: Option<(u32, u32)>,
    auto_fix: bool,
    texture: Option<(Vec2, TextureHandle)>,
    recipe: StageRecipe,
    pub dirty: bool,
}

fn extent(canvas: Vec2, image: Vec2, zoom: f64) -> Vec2 {
    let ratio = canvas / image;
    image * ratio.x.max(ratio.y) * zoom as f32
}
fn preview(canvas: Rect, image: Vec2, recipe: &StageRecipe) -> (Rect, Color32) {
    let size = extent(canvas.size(), image, recipe.zoom);
    let start = canvas.min + (canvas.size() - size) * vec2(recipe.x as f32, recipe.y as f32);
    let opacity = (recipe.white * 255. / 100.).round() as u8;
    (
        Rect::from_min_size(start, size),
        Color32::from_white_alpha(opacity),
    )
}
fn pan(r: &mut StageRecipe, canvas: Vec2, image: Vec2, delta: Vec2) {
    if r.zoom == 1. {
        r.zoom = 1.15;
    }
    let overflow = extent(canvas, image, r.zoom) - canvas;
    let shift = delta / overflow.max(Vec2::splat(1.));
    r.x = (r.x - f64::from(shift.x)).clamp(0., 1.);
    r.y = (r.y - f64::from(shift.y)).clamp(0., 1.);
}
fn dimensions(size: Option<(u32, u32)>) -> String {
    size.map_or_else(|| "未下载".into(), |(w, h)| format!("{w} × {h}"))
}
impl StageEditor {
    pub fn new(ctx: &egui::Context, data: OpenedStage) -> Self {
        let mut recipe = data.recipe.unwrap_or_default();
        recipe.neutral_post |= data.auto_fix;
        recipe.post_exposure = recipe.post_exposure.clamp(-2., 2.);
        Self {
            status: data.status,
            original: data.original,
            current: data.current,
            auto_fix: data.auto_fix,
            texture: data.source.map(|src| Self::upload(ctx, src)),
            recipe,
            dirty: false,
        }
    }
    fn upload(ctx: &egui::Context, src: StageImage) -> (Vec2, TextureHandle) {
        (
            vec2(src.size.0 as f32, src.size.1 as f32),
            ctx.load_texture("stage-source", src.pixels, egui::TextureOptions::LINEAR),
        )
    }
    pub fn set_image(&mut self, ctx: &egui::Context, src: StageImage) {
        self.texture = Some(Self::upload(ctx, src));
        self.reset();
    }
    fn reset(&mut self) {
        self.recipe.zoom = 1.;
        self.recipe.x = 0.5;
        self.recipe.y = 0.5;
        self.recipe.white = 0.;
        self.dirty = true;
    }
    fn canvas(&mut self, ui: &mut Ui) {
        ui.heading("构图预览");
        ui.weak(format!(
            "FieldLow   原始 {}   ·   当前 {}",
            dimensions(self.original),
            dimensions(self.current)
        ));
        let Some((size, tex)) = &self.texture else {
            ui.weak("未找到模板，请选择图片。将按源图比例投影。");
            return;
        };
        let aspect = self
            .original
            .map_or(size.x / size.y, |(w, h)| w as f32 / h as f32);
        let w = ui
            .available_width()
            .min(aspect * (ui.available_height() - 110.).max(145.));
        let (rect, response) = ui.allocate_exact_size(vec2(w, w / aspect), Sense::drag());
        if response.dragged() {
            pan(&mut self.recipe, rect.size(), *size, response.drag_delta());
            self.dirty = true;
        }
        if response.hovered() && ui.is_enabled() {
            let delta = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
            if delta != 0. {
                self.recipe.zoom =
                    (self.recipe.zoom * (f64::from(delta) * 0.003).exp()).clamp(1., 5.);
                self.dirty = true;
            }
        }
        response.on_hover_cursor(egui::CursorIcon::Grab);
        let (draw, tint) = preview(rect, *size, &self.recipe);
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.image(
            tex.id(),
            draw,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            Color32::WHITE,
        );
        p.rect_filled(rect, 0, tint);
        ui.weak("拖动画面调整位置，滚轮缩放。写入时按对局相机视角投影到天空盒的六个面。");
    }
    fn controls(&mut self, ui: &mut Ui) {
        let label_width = 84.;
        let value_width = 72.;
        let gap = ui.spacing().item_spacing.x;
        ui.spacing_mut().slider_width =
            (ui.available_width() - label_width - value_width - 2. * gap).max(70.);
        let grid = |id| {
            egui::Grid::new(id)
                .num_columns(2)
                .min_row_height(CONTROL_H)
                .spacing(vec2(gap, 6.))
        };
        ui.strong("构图与白化");
        let r = &mut self.recipe;
        grid("composition").show(ui, |ui| {
            for (label, slider) in [
                (
                    "缩放",
                    Slider::new(&mut r.zoom, 1.0..=5.0)
                        .suffix("×")
                        .fixed_decimals(2),
                ),
                (
                    "水平构图",
                    Slider::new(&mut r.x, 0.0..=1.0).fixed_decimals(2),
                ),
                (
                    "垂直构图",
                    Slider::new(&mut r.y, 0.0..=1.0).fixed_decimals(2),
                ),
                (
                    "白化程度",
                    Slider::new(&mut r.white, 0.0..=100.0).integer().suffix("%"),
                ),
            ] {
                fixed_label(ui, label_width, label);
                self.dirty |= ui.add(slider).changed();
                ui.end_row();
            }
            fixed_label(ui, label_width, "兼容模式");
            self.dirty |= toggle_switch(ui, &mut r.compatibility, "").changed();
            ui.end_row();
            if r.compatibility {
                fixed_label(ui, label_width, "分辨率");
                let mut selected = usize::from(r.compatibility_size == 2048);
                if segmented_control(ui, &mut selected, &["1024", "2048"]).changed() {
                    r.compatibility_size = [1024, 2048][selected];
                    self.dirty = true;
                }
                ui.end_row();
            }
        });
        if r.compatibility {
            ui.weak("RGBA32 非压缩纹理，建议先试 1024。写入后重启游戏。");
        } else {
            ui.weak("标准模式使用 BC1 高清纹理。若显示异常，可尝试兼容模式。");
        }
        ui.separator();
        ui.strong("后处理与曝光修复");
        if self.auto_fix {
            badge(ui, "此场地默认自动启用后处理修复");
        }
        grid("post").show(ui, |ui| {
            fixed_label(ui, label_width, "中和后处理");
            self.dirty |= ui
                .add_enabled_ui(!self.auto_fix, |ui| {
                    toggle_switch(ui, &mut r.neutral_post, "")
                })
                .inner
                .changed();
            ui.end_row();
            fixed_label(ui, label_width, "曝光补偿");
            self.dirty |= ui
                .add_enabled(
                    r.neutral_post,
                    Slider::new(&mut r.post_exposure, -2.0..=2.0).fixed_decimals(2),
                )
                .changed();
            ui.end_row();
        });
        if pill_button(ui, "重置构图").clicked() {
            self.reset();
        }
    }
}

impl AtelierApp {
    pub fn stages_view(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("战斗背景").size(34.).strong());
        let tiles: Vec<_> = self
            .stages
            .entries
            .iter()
            .map(|s| Tile {
                key: CoverKey::Stage(s.id),
                name: format!("场地 {:02}", s.id),
                available: true,
                modified: s.modified,
            })
            .collect();
        if tiles.is_empty() && !self.busy {
            ui.weak("暂无背景，请在设置中填写游戏路径。");
        }
        if let Some(id) = grid(
            ui,
            &self.worker,
            &mut self.cover_cache,
            &tiles,
            None,
            "stages",
        ) {
            self.submit(WorkerCommand::OpenStage(id));
        }
    }
    pub fn stage_view(&mut self, ui: &mut Ui, id: u32) {
        self.workshop_header(
            ui,
            &format!("场地 {id:02}"),
            "还原背景",
            self.stages.editor.status.has_backup,
            WorkerCommand::RestoreStage(id),
            WorkerCommand::CrossServerImportStage(id),
        );
        let editor = &mut self.stages.editor;
        let valid = editor.dirty && editor.texture.is_some() && editor.recipe.check().is_ok();
        let apply = apply_bar(ui, "备份并替换", valid, self.busy);
        let mut pick = false;
        ui.columns(2, |cols| {
            let left = &mut cols[0];
            editor.canvas(left);
            pick = pill_button(left, "选择背景图片").clicked();
            egui::ScrollArea::vertical()
                .id_salt("stage-parameters")
                .show(&mut cols[1], |ui| {
                    card_frame(ui).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        editor.controls(ui);
                    });
                });
        });
        if apply {
            self.submit(WorkerCommand::ApplyStage {
                stage: id,
                image_png: Vec::new(),
                recipe: Some(self.stages.editor.recipe.clone()),
            });
        } else if pick {
            self.submit(WorkerCommand::PickStageImage(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoom_pan_and_white_follow_source_crop() {
        let mut r = StageRecipe {
            zoom: 2.,
            x: 0.25,
            y: 0.75,
            white: 50.,
            ..Default::default()
        };
        let canvas = Rect::from_min_size(egui::Pos2::ZERO, vec2(160., 90.));
        let img = vec2(100., 100.);
        let (draw, color) = preview(canvas, img, &r);
        assert_eq!(draw.size(), vec2(320., 320.));
        assert_eq!(draw.min, egui::pos2(-40., -172.5));
        assert_eq!(color.a(), 128);
        pan(&mut r, canvas.size(), img, vec2(-400., 500.));
        assert_eq!((r.x, r.y), (1., 0.));
        for (white, alpha) in [(0., 0), (100., 255)] {
            r.white = white;
            assert_eq!(preview(canvas, img, &r).1.a(), alpha);
        }
    }
    #[test]
    fn recipe_limits_reject_nonfinite_and_out_of_range() {
        let mut r = StageRecipe {
            zoom: 5.,
            white: 100.,
            x: 0.,
            y: 1.,
            ..Default::default()
        };
        assert!(r.check().is_ok());
        for zoom in [0.99, 5.001, f64::NAN] {
            r.zoom = zoom;
            assert!(r.check().is_err());
        }
        r.zoom = 1.;
        r.white = 101.;
        assert!(r.check().is_err());
        r.white = 0.;
        r.compatibility_size = 4096;
        assert!(r.check().is_err());
    }
}
