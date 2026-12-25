use super::library::{JOBS, RARITIES};
use crate::{
    motion::{zoom_uv, ModalTransition, TileMotion},
    theme::*,
    widgets::{
        self,
        crop_canvas::CropCanvas,
        field_editor,
        foil_modal::{self, FoilModal},
        voice_panel::{self, VoicePanel},
    },
    worker::*,
};
use atelier_core::{
    cards::{complete_variant_groups, CardApplyRequest, SlotKind, VariantGroup},
    foil::FoilAction,
    packs::{PackAction, PackScope},
};
use eframe::egui::{self, vec2, TextureHandle, Ui};
use std::collections::BTreeMap;

pub struct Textures {
    current: TextureHandle,
    pub original: TextureHandle,
    pub mask: Option<TextureHandle>,
    pub bounds: egui::Rect,
    pending: Option<TextureHandle>,
}
enum Modal {
    Crop(Box<CropCanvas>),
    Foil(FoilModal),
    Rename(String),
    Discard,
    Variants,
    AskVoice(u32),
    Fallback { arts: Vec<String>, cross: bool },
}
#[derive(Default)]
pub struct CardEditor {
    pub data: OpenedCard,
    pub textures: BTreeMap<usize, Textures>,
    pub frames: BTreeMap<usize, (TextureHandle, TextureHandle)>,
    pub draft: CardApplyRequest,
    pub voices: VoicePanel,
    groups: Vec<VariantGroup>,
    status: String,
    modal: Option<Modal>,
    pub leave: bool,
}
fn upload(ctx: &egui::Context, img: DecodedImage) -> TextureHandle {
    ctx.load_texture("slot", img, egui::TextureOptions::LINEAR)
}
impl CardEditor {
    pub fn new(ctx: &egui::Context, mut data: OpenedCard) -> Self {
        let textures = std::mem::take(&mut data.images)
            .into_iter()
            .map(|(i, s)| {
                let mut bounds = egui::Rect::EVERYTHING;
                if s.mask.is_some() {
                    bounds = egui::Rect::NOTHING;
                    let [w, h] = s.original.size;
                    for (j, _) in s
                        .original
                        .pixels
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.a() > 16)
                    {
                        let pos = egui::pos2((j % w) as f32, (j / w) as f32);
                        bounds.extend_with(pos);
                        bounds.extend_with(pos + vec2(1., 1.));
                    }
                    bounds = egui::emath::RectTransform::from_to(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(w as f32, h as f32)),
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    )
                    .transform_rect(bounds);
                }
                if !bounds.is_positive() || !bounds.is_finite() {
                    bounds = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
                }
                (
                    i,
                    Textures {
                        current: upload(ctx, s.current),
                        original: upload(ctx, s.original),
                        mask: s.mask.map(|m| upload(ctx, m)),
                        bounds,
                        pending: None,
                    },
                )
            })
            .collect();
        let frames = std::mem::take(&mut data.frames)
            .into_iter()
            .map(|(i, (frame, mask))| (i, (upload(ctx, frame), upload(ctx, mask))))
            .collect();
        Self {
            groups: complete_variant_groups(&data.slots),
            data,
            textures,
            frames,
            ..Default::default()
        }
    }
    pub fn has_modal(&self) -> bool {
        self.modal.is_some()
    }
    pub fn texture(&self, index: usize) -> &TextureHandle {
        let t = &self.textures[&index];
        t.pending.as_ref().unwrap_or(&t.current)
    }
    fn stage_images(&mut self, ctx: &egui::Context, images: Vec<StagedImage>) {
        for image in images {
            self.draft
                .images
                .insert(self.data.slots[image.index].asset.clone(), image.edit);
            self.textures.get_mut(&image.index).unwrap().pending = Some(upload(ctx, image.preview));
        }
    }
    fn stage_voices(&mut self, clips: Vec<(usize, Vec<u8>)>) {
        self.voices.stop();
        for (i, bytes) in clips {
            if let Some(key) = self.data.slots[i].media_key {
                self.draft.voices.insert(key, bytes);
                self.voices.reset(i, key);
            }
        }
    }
    pub fn receive(&mut self, ctx: &egui::Context, result: CardOutput) {
        match result {
            CardOutput::Source {
                image,
                preview,
                aligned,
            } => {
                if let Some(Modal::Crop(c)) = &mut self.modal {
                    c.set(image, upload(ctx, preview), aligned);
                }
            }
            CardOutput::Cropped { images, restored } => {
                self.stage_images(ctx, images);
                self.status.clear();
                self.modal = restored.map(|i| {
                    field_editor::restore(self, i);
                    Modal::Crop(Box::new(CropCanvas::new(self, i)))
                });
            }
            CardOutput::Variant(group, replacement) => {
                let n = replacement.voices.len();
                self.stage_images(ctx, replacement.images);
                self.stage_voices(replacement.voices);
                self.draft.foils.extend(replacement.foils);
                if let Some(mut field) = replacement.field {
                    if let Some(edit) = &self.draft.field {
                        field.before = edit.before;
                    }
                    if let Some(edit) = self.draft.variant_fields.get(&group) {
                        field.after = edit.after;
                    }
                    self.draft.field = Some(field);
                    self.draft.source_variant = Some(group);
                }
                let audio = if n == 0 {
                    String::new()
                } else {
                    format!(" 与 {n} 条异画语音")
                };
                self.status = format!(
                    "异画 {group}{audio}已加入待替换内容，点击“备份并替换”写入游戏。{}",
                    replacement.warning.unwrap_or_default()
                );
                self.modal = None;
            }
            CardOutput::MissingFoils { arts, cross } => {
                self.modal = Some(Modal::Fallback { arts, cross });
            }
            CardOutput::Voices(clips) => self.stage_voices(clips),
            CardOutput::Playing(i, wave, duration) => self.voices.play(ctx, i, wave, duration),
            CardOutput::Renamed(name) => {
                self.data.card.name = name;
                self.modal = None;
            }
            _ => unreachable!("app handles navigation and commits"),
        }
    }
    pub fn back(&mut self) {
        if self.counts() == [0; 4] {
            self.leave = true;
        } else {
            self.modal = Some(Modal::Discard);
        }
    }
    fn counts(&self) -> [usize; 4] {
        let d = &self.draft;
        [
            d.images.len(),
            d.foils.len(),
            d.voices.len()
                + self
                    .voices
                    .gains
                    .keys()
                    .filter(|k| !d.voices.contains_key(k))
                    .count(),
            d.variant_fields.len() + usize::from(d.field.is_some()),
        ]
    }
    pub fn clear(&mut self) {
        self.draft = Default::default();
        self.voices = Default::default();
        self.status.clear();
        for t in self.textures.values_mut() {
            t.pending = None;
        }
    }
    pub fn transfer(&self, action: PackAction, path: Option<std::path::PathBuf>) -> WorkerCommand {
        WorkerCommand::TransferPack {
            action,
            path,
            single_card: Some(self.data.card.id),
            scope: PackScope {
                cards: true,
                ..Default::default()
            },
        }
    }
    fn apply(&self, cross: bool) -> WorkerCommand {
        WorkerCommand::ApplyCardEdits {
            card_id: self.data.card.id,
            request: Box::new(self.draft.clone()),
            gains: self.voices.gains.clone(),
            cross,
        }
    }
    fn choose_variant(&mut self) {
        self.modal = match self.groups.as_slice() {
            [] => None,
            [one] => Some(Modal::AskVoice(one.group)),
            _ => Some(Modal::Variants),
        };
    }
    fn fallback(&mut self, arts: &[String], common: bool, cross: bool) -> Option<WorkerCommand> {
        for art in arts {
            if common {
                self.draft.foils.insert(art.clone(), FoilAction::Common);
            } else {
                self.draft.foils.remove(art);
            }
        }
        (cross || self.counts() != [0; 4]).then(|| self.apply(cross))
    }
    fn actions(
        &mut self,
        ui: &mut Ui,
        cmd: &mut Option<WorkerCommand>,
        server: atelier_core::profiles::ServerMode,
    ) {
        let card = &self.data.card;
        let job = JOBS.get(card.job as usize).copied().unwrap_or("未知职业");
        let rarity = RARITIES
            .get(card.rar.saturating_sub(1) as usize)
            .copied()
            .unwrap_or("未知稀有度");
        ui.weak(format!(
            "卡牌 / {}   ·   {job}   /   {rarity}   /   {}",
            card.id, card.pack
        ));
        row_label(ui, ui.available_width(), &card.name, 34.);
        if !self.status.is_empty() {
            ui.colored_label(accent(ui), &self.status);
        }
        let cross = super::cross_server_label(server);
        let foil = self.data.slots.iter().position(|s| s.has_foil);
        let mut labels = vec!["自定义卡名"];
        if !self.groups.is_empty() {
            labels.push("一键替换异画");
        }
        labels.extend(["一键还原配置", "导出单卡配置"]);
        if foil.is_some() {
            labels.push("闪卡动态预览");
        }
        let mut remaining = ui.available_width();
        let mut rows = vec![Vec::new()];
        for text in labels.into_iter().chain([cross]) {
            let width = pill_width(ui, text) + ui.spacing().item_spacing.x;
            if width > remaining {
                rows.push(Vec::new());
                remaining = ui.available_width();
            }
            remaining -= width;
            rows.last_mut().unwrap().push(text);
        }
        for row in rows {
            toolbar_row(ui, CONTROL_H, |ui| {
                for text in row {
                    if text == cross {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_pill_button(ui, cross).clicked() {
                                *cmd = Some(self.apply(true));
                            }
                        });
                        continue;
                    }
                    let button = if text == "一键还原配置" {
                        danger_pill_button(ui, text)
                    } else {
                        pill_button(ui, text)
                    };
                    if button.clicked() {
                        match text {
                            "自定义卡名" => {
                                self.modal = Some(Modal::Rename(self.data.card.name.clone()))
                            }
                            "一键替换异画" => self.choose_variant(),
                            "一键还原配置" => {
                                *cmd = Some(self.transfer(PackAction::Restore, None))
                            }
                            "导出单卡配置" => {
                                *cmd =
                                    Some(WorkerCommand::Pick(Picker::CardExport(self.data.card.id)))
                            }
                            _ => self.modal = foil.map(|i| Modal::Foil(FoilModal::new(i))),
                        }
                    }
                }
            });
        }
    }
    fn slots(&mut self, ui: &mut Ui, layers: bool) {
        let indices: Vec<_> = self
            .textures
            .keys()
            .copied()
            .filter(|i| matches!(self.data.slots[*i].kind, SlotKind::Layer(_)) == layers)
            .collect();
        if indices.is_empty() {
            if !layers {
                ui.weak("尚未下载这张卡的图片资源。");
            }
            return;
        }
        ui.add_space(14.);
        if layers {
            ui.heading("分层卡图");
            ui.weak("分别点击后景与前景可独立替换。前景建议使用透明 PNG；会同步更新已下载的低画质贴图。完整卡图和横幅可在上方单独编辑。");
        }
        let cols = (ui.available_width() / 218.).floor().clamp(1., 6.) as usize;
        for row in indices.chunks(cols) {
            let gap = ui.spacing().item_spacing.x;
            let width = ((ui.available_width() + gap) / cols as f32 - gap).floor();
            let height = 24. + CONTROL_H * 2. + 166. + 2. * ui.spacing().item_spacing.y;
            toolbar_row(ui, height, |ui| {
                for &i in row {
                    let s = &self.data.slots[i];
                    let (w, h) = s.size.unwrap();
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
                    let response = ui.interact(
                        rect,
                        ui.make_persistent_id(("slot", i)),
                        egui::Sense::click(),
                    );
                    let tile = TileMotion::paint(ui, rect, &response, 10, false);
                    let mut content = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(tile.rect.shrink(12.))
                            .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    );
                    let pending = self.draft.images.contains_key(&s.asset);
                    let suffix = match (s.kind, pending) {
                        (SlotKind::Header, true) => "· 自动 · 待写入",
                        (SlotKind::Header, false) => "· 自动",
                        (_, true) => "· 待写入",
                        _ => "",
                    };
                    let label_width = content.available_width()
                        - if suffix.is_empty() {
                            0.
                        } else {
                            content
                                .painter()
                                .layout_no_wrap(
                                    suffix.into(),
                                    egui::TextStyle::Body.resolve(content.style()),
                                    accent(&content),
                                )
                                .size()
                                .x
                                + content.spacing().item_spacing.x
                                + 2.
                        };
                    toolbar_row(&mut content, CONTROL_H, |ui| {
                        fixed_label(ui, label_width, &s.label);
                        if !suffix.is_empty() {
                            ui.colored_label(accent(ui), suffix);
                        }
                    });
                    let (_, preview) =
                        content.allocate_space(vec2(content.available_width(), 166.));
                    if layers {
                        widgets::checker(&content, preview);
                    } else {
                        content
                            .painter()
                            .rect_filled(preview, 7, content.visuals().faint_bg_color);
                    }
                    egui::Image::new(self.texture(i))
                        .uv(zoom_uv(
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                            tile.t,
                        ))
                        .paint_at(&content, widgets::fit(preview, widgets::aspect(s)));
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(&s.label)
                        .clicked()
                    {
                        self.modal = Some(Modal::Crop(Box::new(CropCanvas::new(self, i))));
                    }
                    split_row(
                        &mut content,
                        CONTROL_H,
                        |ui| {
                            ui.weak(format!("{w} × {h}"));
                        },
                        |ui| {
                            if s.has_foil {
                                let pending = self.draft.foils.get(&s.art);
                                let btn = pill_button(
                                    ui,
                                    if pending.is_some() {
                                        "闪卡 · 待写"
                                    } else {
                                        "闪卡特效"
                                    },
                                );
                                if btn.clicked() {
                                    self.modal = Some(Modal::Foil(FoilModal::new(i)));
                                }
                                if let Some(action) = pending {
                                    btn.on_hover_text(foil_modal::label(action));
                                }
                            }
                        },
                    );
                }
            });
        }
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        busy: bool,
        server: atelier_core::profiles::ServerMode,
    ) -> Option<WorkerCommand> {
        let mut cmd = None;
        if busy {
            ui.disable();
        }
        egui::TopBottomPanel::bottom("apply-card")
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().window_fill)
                    .inner_margin(14)
                    .stroke(ui.visuals().window_stroke),
            )
            .show_inside(ui, |ui| {
                let [images, foils, voices, fields] = self.counts();
                let total = images + foils + voices + fields;
                split_row(
                    ui,
                    CONTROL_H,
                    |ui| {
                        if busy {
                            ui.spinner();
                        }
                        badge(ui, &format!("待写入 {total}"));
                        if ui.available_width() > 570. {
                            ui.label(format!(
                                "图像 {images}   闪卡 {foils}   语音 {voices}   取景 {fields}"
                            ));
                        }
                    },
                    |ui| {
                        ui.add_enabled_ui(total > 0, |ui| {
                            if primary_pill_button(ui, "备份并替换").clicked() {
                                cmd = Some(self.apply(false));
                            }
                            if pill_button(ui, "清空待写入").clicked() {
                                self.clear();
                                cmd = Some(WorkerCommand::StopVoice);
                            }
                        });
                    },
                );
            });
        egui::ScrollArea::vertical()
            .id_salt(("editor", self.data.card.id))
            .show(ui, |ui| {
                page_container(ui, 1320., |ui| {
                    self.actions(ui, &mut cmd, server);
                    self.slots(ui, false);
                    self.slots(ui, true);
                    voice_panel::show(ui, self, &mut cmd);
                });
            });
        cmd
    }
}
mod dialogs;
#[cfg(test)]
pub(crate) mod tests;
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= 60
        && !s.chars().any(|c| c.is_control() || "<>『』".contains(c))
}
