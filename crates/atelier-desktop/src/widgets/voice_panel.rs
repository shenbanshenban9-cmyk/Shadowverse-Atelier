use crate::{theme::*, views::card_editor::CardEditor, worker::WorkerCommand};
use atelier_audio::pck::MediaKey;
use eframe::egui::{self, vec2, Color32, Sense, Ui};
use std::{collections::BTreeMap, sync::mpsc, time::Duration};

const ACTIONS: [&str; 5] = ["出牌时", "攻击时", "被破坏时", "进化时", "超进化时"];
fn column(label: &str) -> usize {
    let action = label.split(" · ").next().unwrap_or_default();
    if action.ends_with("攻击时") {
        1
    } else if action.ends_with("被破坏时") {
        2
    } else {
        ACTIONS.iter().position(|a| *a == action).unwrap_or(5)
    }
}

type Wave = Result<Vec<f32>, String>;
#[derive(Default)]
pub struct VoicePanel {
    waves: BTreeMap<usize, Wave>,
    loading: Option<(usize, mpsc::Receiver<Wave>)>,
    playing: Option<(usize, f64, f64)>,
    pub gains: BTreeMap<MediaKey, u16>,
}
impl VoicePanel {
    pub fn play(&mut self, ctx: &egui::Context, index: usize, wave: Vec<f32>, duration: f64) {
        self.waves.insert(index, Ok(wave));
        self.playing = Some((index, ctx.input(|i| i.time), duration));
    }
    fn set_gain(&mut self, key: MediaKey, gain: u16) {
        if gain == 100 {
            self.gains.remove(&key);
        } else {
            self.gains.insert(key, gain.min(200));
        }
    }
    pub fn reset(&mut self, index: usize, key: MediaKey) {
        self.waves.remove(&index);
        self.gains.remove(&key);
        if self.loading.as_ref().is_some_and(|(i, _)| *i == index) {
            self.loading = None;
        }
    }
    pub fn stop(&mut self) {
        self.playing = None;
    }
    fn wave(&self, ui: &mut Ui, index: usize, gain: u16) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let p = ui.painter();
        p.rect_filled(rect, 7, Color32::from_rgb(0x17, 0x23, 0x3b));
        let gold = Color32::from_rgb(0xdd, 0xc5, 0x91);
        if let Some(Ok(wave)) = self.waves.get(&index) {
            let step = rect.width() / wave.len() as f32;
            for (i, level) in wave.iter().enumerate() {
                let x = rect.left() + (i as f32 + 0.5) * step;
                let h = (level * f32::from(gain) / 100.).min(1.) * rect.height() * 0.46;
                p.vline(
                    x,
                    rect.center().y - h..=rect.center().y + h.max(1.),
                    (1.4, gold),
                );
            }
            if let Some((_, start, duration)) = self.playing.filter(|(n, _, _)| *n == index) {
                let t = ((ui.input(|i| i.time) - start) / duration).clamp(0., 1.) as f32;
                p.vline(
                    rect.left() + rect.width() * t,
                    rect.shrink(2.).y_range(),
                    (2.5, Color32::from_rgb(72, 161, 255)),
                );
            }
        } else {
            let text = if self.waves.contains_key(&index) {
                "波形不可用"
            } else {
                "正在读取波形…"
            };
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(13.),
                gold,
            );
        }
    }
}
fn tile(ui: &mut Ui, editor: &mut CardEditor, slot_index: usize, cmd: &mut Option<WorkerCommand>) {
    let s = &editor.data.slots[slot_index];
    let Some(key) = s.media_key else { return };
    let card_id = editor.data.card.id;
    let panel = &mut editor.voices;
    let pending = editor.draft.voices.get(&key);
    let playing = panel.playing.is_some_and(|(i, _, _)| i == slot_index);
    let mut gain = panel.gains.get(&key).copied().unwrap_or(100);
    card_frame(ui).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if ui
            .add_sized(
                [ui.available_width(), CONTROL_H],
                egui::Button::new(&s.label).truncate(),
            )
            .on_hover_text(format!("{} · 选择 WEM、MP3 或 WAV", s.label))
            .clicked()
        {
            *cmd = Some(WorkerCommand::PickAudio {
                card_id,
                slot_index,
            });
        }
        panel.wave(ui, slot_index, gain);
        toolbar_row(ui, CONTROL_H, |ui| {
            if pill_button(ui, if playing { "停止" } else { "试听" }).clicked() {
                *cmd = Some(if playing {
                    WorkerCommand::StopVoice
                } else {
                    WorkerCommand::DecodeVoicePreview {
                        card_id,
                        slot_index,
                        pending_wem: pending.cloned(),
                        gain,
                    }
                });
            }
            if pill_button(ui, "恢复原音频").clicked() {
                *cmd = Some(WorkerCommand::RestoreVoice {
                    card_id,
                    slot_index,
                });
            }
        });
        toolbar_row(ui, CONTROL_H, |ui| {
            ui.label("音量");
            ui.spacing_mut().slider_width = (ui.available_width() - 60.).max(40.);
            if ui
                .add(egui::Slider::new(&mut gain, 0..=200).show_value(false))
                .changed()
            {
                panel.set_gain(key, gain);
                if playing {
                    *cmd = Some(WorkerCommand::SetVoiceGain(gain));
                }
            }
            ui.label(format!("{gain}%"));
        });
        let status = if gain != 100 {
            "音量已调整 · 待写入"
        } else if pending.is_some() {
            "新音频 · 可直接试听 · 待写入"
        } else {
            ""
        };
        if status.is_empty() {
            if let Some(Err(e)) = panel.waves.get(&slot_index) {
                ui.weak("无法解码语音").on_hover_text(e);
            } else {
                ui.weak("点击标题替换音频");
            }
        } else {
            ui.colored_label(accent(ui), egui::RichText::new(status).size(12.));
        }
    });
}

pub fn show(ui: &mut Ui, editor: &mut CardEditor, cmd: &mut Option<WorkerCommand>) {
    let mut columns: [Vec<usize>; 6] = Default::default();
    for (i, s) in editor
        .data
        .slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.media_key.is_some())
    {
        columns[column(&s.label)].push(i);
    }
    if columns.iter().all(Vec::is_empty) {
        return;
    }
    let card_id = editor.data.card.id;
    ui.add_space(16.);
    toolbar_row(ui, CONTROL_H, |ui| {
        ui.heading("动作语音");
        if editor.data.card.variants {
            egui::ComboBox::from_id_salt("voice-sync")
                .selected_text("一键同步异画语音")
                .show_ui(ui, |ui| {
                    for face in editor
                        .data
                        .faces
                        .iter()
                        .filter(|f| f.variant > 0 && f.state == 0)
                    {
                        if ui
                            .selectable_label(false, format!("异画 {}", face.variant))
                            .clicked()
                        {
                            *cmd = Some(WorkerCommand::LoadVariantVoicePlan {
                                card_id,
                                group: face.variant,
                            });
                        }
                    }
                });
        }
    });
    let width = ui
        .available_width()
        .max(5. * 232. + 4. * ui.spacing().item_spacing.x);
    egui::ScrollArea::horizontal()
        .id_salt(("voices", card_id))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.columns(5, |cols| {
                for (i, col) in cols.iter_mut().enumerate() {
                    col.strong(ACTIONS[i]);
                    for &index in &columns[i] {
                        tile(col, editor, index, cmd);
                    }
                }
            });
        });
    if !columns[5].is_empty() {
        ui.strong("其他语音");
        let n = (ui.available_width() / 245.).floor().clamp(1., 5.) as usize;
        for row in columns[5].chunks(n) {
            ui.columns(n, |cols| {
                for (col, &i) in cols.iter_mut().zip(row) {
                    tile(col, editor, i, cmd);
                }
            });
        }
    }
    let voices = &mut editor.voices;
    if matches!(
        cmd,
        Some(
            WorkerCommand::PickAudio { .. }
                | WorkerCommand::DecodeVoicePreview { .. }
                | WorkerCommand::RestoreVoice { .. }
                | WorkerCommand::StopVoice
                | WorkerCommand::LoadVariantVoicePlan { .. }
        )
    ) {
        voices.stop();
    }
    if let Some((_, start, duration)) = voices.playing {
        if ui.input(|i| i.time) >= start + duration {
            if cmd.is_none() && ui.is_enabled() {
                voices.stop();
                *cmd = Some(WorkerCommand::StopVoice);
            }
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(25));
        }
    }
    if let Some((index, rx)) = &voices.loading {
        match rx.try_recv() {
            Ok(result) => {
                voices.waves.insert(*index, result);
                voices.loading = None;
                ui.ctx().request_repaint();
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                voices.loading = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    if cmd.is_none() && ui.is_enabled() && voices.loading.is_none() && !editor.has_modal() {
        let voices = &mut editor.voices;
        if let Some(&slot_index) = columns
            .iter()
            .flatten()
            .find(|i| !voices.waves.contains_key(i))
        {
            let pending_wem = editor.data.slots[slot_index]
                .media_key
                .and_then(|k| editor.draft.voices.get(&k).cloned());
            let (reply, rx) = mpsc::channel();
            voices.loading = Some((slot_index, rx));
            *cmd = Some(WorkerCommand::LoadWave {
                card_id,
                slot_index,
                pending_wem,
                reply,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actions_and_suffixes() {
        for (i, name) in ACTIONS.iter().enumerate() {
            assert_eq!(column(name), i);
        }
        assert_eq!(column("进化后攻击时 · 2"), 1);
        assert_eq!(column("超进化被破坏时 · 1"), 2);
        assert_eq!(column("特殊进化时"), 5);
        assert_eq!(column("其他语音 · 攻击时"), 5);
    }
    #[test]
    fn gain_dirty_and_reset() {
        let mut v = VoicePanel::default();
        let key = MediaKey {
            bank: 1,
            media: None,
        };
        v.set_gain(key, 0);
        assert_eq!(v.gains[&key], 0);
        v.set_gain(key, 100);
        assert!(v.gains.is_empty());
        v.set_gain(key, 200);
        assert_eq!(v.gains[&key], 200);
        v.reset(1, key);
        assert!(v.gains.is_empty());
    }
}
