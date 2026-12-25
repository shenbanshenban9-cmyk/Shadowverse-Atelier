pub mod card_editor;
mod diagnostics;
pub mod gallery;
mod guide;
pub mod home;
pub mod homes;
pub mod library;
mod settings;
pub mod stages;

use crate::{
    app::{AtelierApp, Dialog},
    theme::*,
    worker::WorkerCommand,
};
use eframe::egui::{self, RichText};

pub fn cross_server_label(server: atelier_core::profiles::ServerMode) -> &'static str {
    use atelier_core::profiles::ServerMode;
    match server {
        ServerMode::Cn => "导入国际服",
        ServerMode::Global => "导入国服",
    }
}

impl AtelierApp {
    pub fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.last().copied() else {
            return;
        };
        let width: f32 = match dialog {
            Dialog::Settings => 820.,
            Dialog::Guide | Dialog::Diagnostics => 700.,
            _ => 470.,
        };
        let modal = crate::motion::ModalTransition::show(ctx, egui::Id::new(dialog), |ui| {
            ui.set_width(width.min(ctx.content_rect().width() - 90.));
            if self.busy {
                toolbar_row(ui, CONTROL_H, |ui| {
                    ui.spinner();
                    ui.label(if self.ready {
                        "正在处理，请稍候…"
                    } else {
                        "正在读取工作区…"
                    });
                });
            }
            egui::ScrollArea::vertical()
                .id_salt(dialog)
                .max_height(
                    ctx.content_rect().height()
                        - if dialog == Dialog::Settings {
                            196.
                        } else {
                            130.
                        },
                )
                .show(ui, |ui| {
                    ui.add_enabled_ui(!self.busy, |ui| match dialog {
                        Dialog::Settings => self.settings(ui),
                        Dialog::Guide => self.guide_view(ui),
                        Dialog::Diagnostics => self.diagnostics(ui),
                        Dialog::Confirm => {
                            ui.heading("确认操作");
                            if let Some((prompt, _)) = &self.confirmation {
                                ui.label(prompt);
                            }
                            action_row_right(ui, |ui| {
                                if primary_pill_button(ui, "确认").clicked() {
                                    self.dialogs.pop();
                                    if let Some((_, command)) = self.confirmation.take() {
                                        self.submit(command);
                                    }
                                }
                                if pill_button(ui, "取消").clicked() {
                                    self.dialogs.pop();
                                    self.confirmation = None;
                                }
                            });
                        }
                        Dialog::DiscardStage => {
                            ui.heading("放弃尚未写入的背景更改？");
                            action_row_right(ui, |ui| {
                                if danger_pill_button(ui, "放弃并返回").clicked() {
                                    self.dialogs.pop();
                                    self.stages.editor = Default::default();
                                    self.nav.back();
                                }
                                if pill_button(ui, "继续编辑").clicked() {
                                    self.dialogs.pop();
                                }
                            });
                        }
                        Dialog::Notice => {
                            let (error, message) = &self.notice;
                            let (title, color) = if *error {
                                ("操作失败", DANGER)
                            } else {
                                ("操作完成", accent(ui))
                            };
                            ui.heading(RichText::new(title).color(color));
                            ui.label(message);
                            action_row_right(ui, |ui| {
                                if primary_pill_button(ui, "确定").clicked() {
                                    self.dialogs.pop();
                                }
                                if self.ready && pill_button(ui, "导出错误日志").clicked() {
                                    self.dialogs.pop();
                                    self.open_diagnostics();
                                }
                            });
                        }
                    });
                });
            if dialog == Dialog::Settings {
                ui.add_enabled_ui(!self.busy, |ui| self.settings_footer(ui));
            }
        });
        if modal.should_close() && !self.busy && self.dialogs.last() == Some(&dialog) {
            self.dialogs.pop();
            if dialog == Dialog::Confirm {
                self.confirmation = None;
            }
        }
    }
    pub fn confirm_force(&mut self) {
        let mut prompt = "强制重放会覆盖游戏更新后的冲突值。请关闭游戏后确认。".to_owned();
        for item in &self.state.recovery.pending {
            prompt.push_str(&format!("\n{} · {}", item.owner, item.reason));
        }
        self.confirm(
            prompt,
            WorkerCommand::ReplayMaster {
                force: true,
                migrate: false,
            },
        );
    }
}
