use crate::{
    theme::*,
    views::card_editor::CardEditor,
    worker::{FoilFrames, WorkerCommand},
};
use atelier_core::foil::{FoilAction, FoilPreviewBackend};
use eframe::egui::{self, vec2, TextureHandle, Ui};
use std::{sync::mpsc, time::Duration};

pub fn label(action: &FoilAction) -> String {
    match action {
        FoilAction::Current => "当前闪卡".into(),
        FoilAction::Original => "原版闪卡".into(),
        FoilAction::Common => "花影鎏金 · 花瓣与金尘".into(),
        FoilAction::CommonFrost => "冰晶星河 · 星点与光泡".into(),
        FoilAction::CommonSilk => "紫羽流光 · 羽片与花影".into(),
        FoilAction::Custom(_) => "自定义闪卡特效".into(),
        FoilAction::DonorArt(art) => format!("移植 · {art}"),
    }
}

#[test]
fn custom_foil_label_does_not_include_recipe() {
    let action = FoilAction::Custom(r#"{"layers":[]}"#.into());
    assert_eq!(label(&action), "自定义闪卡特效");
}

struct Animation {
    start: f64,
    frames: FoilFrames,
    textures: Vec<Option<TextureHandle>>,
}
impl Animation {
    fn new(start: f64, frames: FoilFrames) -> Self {
        let textures = vec![None; frames.frames.len()];
        Self {
            start,
            frames,
            textures,
        }
    }
    fn tick(&self, now: f64) -> (usize, Duration) {
        let fps = f64::from(self.frames.fps);
        let t = (now - self.start).max(0.) * fps;
        (
            t.floor() as usize % self.textures.len(),
            Duration::from_secs_f64((1. - t.fract()) / fps),
        )
    }
    fn draw(&mut self, ui: &mut Ui, rect: egui::Rect) -> Duration {
        let (index, delay) = self.tick(ui.input(|i| i.time));
        let tex = self.textures[index].get_or_insert_with(|| {
            let frame = std::mem::replace(
                &mut self.frames.frames[index],
                egui::ColorImage::filled([0, 0], egui::Color32::TRANSPARENT),
            );
            ui.ctx()
                .load_texture("foil", frame, egui::TextureOptions::LINEAR)
        });
        egui::Image::new(&*tex).corner_radius(7).paint_at(ui, rect);
        delay
    }
}
enum Preview {
    New,
    Loading {
        reply: mpsc::Receiver<Result<FoilFrames, String>>,
        _active: std::sync::Arc<()>,
    },
    Ready(Animation),
    Failed(String),
}
pub struct FoilModal {
    index: usize,
    preview: Preview,
    presets: bool,
}
impl FoilModal {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            preview: Preview::New,
            presets: false,
        }
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut CardEditor,
        close: &mut bool,
    ) -> Option<WorkerCommand> {
        ui.heading("闪卡动态预览");
        let slots = &editor.data.slots;
        let previous = self.index;
        egui::ComboBox::from_id_salt("foil-slot")
            .width(ui.available_width())
            .selected_text(&slots[self.index].label)
            .show_ui(ui, |ui| {
                for (i, s) in slots.iter().enumerate().filter(|(_, s)| s.has_foil) {
                    ui.selectable_value(&mut self.index, i, &s.label);
                }
            });
        if previous != self.index {
            self.preview = Preview::New;
        }
        let s = &slots[self.index];
        let pending = editor.draft.images.get(&s.asset);
        let action = editor.draft.foils.get(&s.art);
        if let Preview::Loading { reply: rx, .. } = &self.preview {
            match rx.try_recv() {
                Ok(Ok(frames)) => {
                    self.preview = Preview::Ready(Animation::new(ui.input(|i| i.time), frames))
                }
                Ok(Err(e)) => self.preview = Preview::Failed(e),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.preview = Preview::Failed("预览任务中断".into())
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut delay = None;
        ui.vertical_centered(|ui| {
            let height = (ui.ctx().content_rect().height() * 0.48)
                .min(512.)
                .min(ui.available_width() * 1024. / 848.);
            let (rect, _) =
                ui.allocate_exact_size(vec2(height * 848. / 1024., height), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, 8, ui.visuals().faint_bg_color);
            match &mut self.preview {
                Preview::Ready(animation) => {
                    delay = Some(animation.draw(ui, rect));
                    let backend = match animation.frames.backend {
                        FoilPreviewBackend::Direct3D => "Direct3D 原版着色器预览",
                        FoilPreviewBackend::SoftwareLayers => "多层材质动态预览（近似）",
                    };
                    let prefix = if pending.is_some() || action.is_some() {
                        "待写入 · "
                    } else {
                        ""
                    };
                    ui.colored_label(accent(ui), format!("{prefix}{backend}"));
                }
                Preview::Failed(e) => {
                    egui::Image::new(editor.texture(self.index)).paint_at(ui, rect);
                    ui.colored_label(DANGER, e.as_str());
                }
                _ => {
                    egui::Spinner::new().paint_at(
                        ui,
                        egui::Rect::from_center_size(rect.center(), vec2(32., 32.)),
                    );
                    ui.weak("正在读取闪卡材质…");
                }
            }
            ui.weak(label(action.unwrap_or(&FoilAction::Current)));
        });
        let mut selected = None;
        if self.presets {
            for preset in [
                FoilAction::Common,
                FoilAction::CommonFrost,
                FoilAction::CommonSilk,
            ] {
                if pill_button(ui, &label(&preset)).clicked() {
                    selected = Some(preset);
                }
            }
        }
        action_row_right(ui, |ui| {
            if primary_pill_button(ui, "关闭").clicked() {
                *close = true;
            }
            if pill_button(ui, "还原闪卡特效").clicked() {
                selected = Some(FoilAction::Original);
            }
            if pill_button(ui, "改为闪卡通用特效").clicked() {
                self.presets = !self.presets;
            }
        });
        if *close {
            return None;
        }
        if let Some(action) = selected {
            self.preview = Preview::New;
            self.presets = false;
            editor.draft.foils.insert(s.art.clone(), action);
        }
        if matches!(self.preview, Preview::New) && ui.is_enabled() {
            let (reply, rx) = mpsc::channel();
            let owner = std::sync::Arc::new(());
            let active = std::sync::Arc::downgrade(&owner);
            self.preview = Preview::Loading {
                reply: rx,
                _active: owner,
            };
            return Some(WorkerCommand::LoadFoilPreview {
                card_id: editor.data.card.id,
                slot_index: self.index,
                art: s.art.clone(),
                action: editor
                    .draft
                    .foils
                    .get(&s.art)
                    .cloned()
                    .unwrap_or(FoilAction::Current),
                pending_face_png: pending.map(|p| p.png.clone()),
                active,
                reply,
            });
        }
        if let Some(delay) = delay {
            ui.ctx().request_repaint_after(delay);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_follow_clock_and_wrap() {
        let animation = Animation::new(
            1.,
            FoilFrames {
                backend: FoilPreviewBackend::SoftwareLayers,
                fps: 24,
                frames: vec![egui::ColorImage::filled([1, 1], egui::Color32::WHITE); 72],
            },
        );
        assert_eq!(animation.tick(1.).0, 0);
        assert_eq!(animation.tick(1.5).0, 12);
        assert_eq!(animation.tick(3.999).0, 71);
        assert_eq!(animation.tick(4.).0, 0);
        assert_eq!(animation.tick(4.).1, Duration::from_secs_f64(1. / 24.));
    }
}
