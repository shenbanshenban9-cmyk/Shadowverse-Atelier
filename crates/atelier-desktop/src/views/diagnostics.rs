use crate::{
    app::{AtelierApp, Dialog},
    theme::*,
    worker::{Picker, WorkerCommand},
};
use eframe::egui::{self, Ui};

impl AtelierApp {
    pub fn open_diagnostics(&mut self) {
        if self.dialogs.last() != Some(&Dialog::Diagnostics) {
            self.dialogs.push(Dialog::Diagnostics);
        }
        self.preview.clear();
        self.submit(WorkerCommand::LoadDiagnosticPreview);
    }
    pub fn diagnostics(&mut self, ui: &mut Ui) {
        ui.heading("导出错误日志");
        ui.weak(
            "诊断包包含脱敏环境信息与最近 7 天的日志。保存前请检查预览，避免在描述中填写敏感信息。",
        );
        ui.collapsing("脱敏诊断预览 · JSON", |ui| {
            egui::ScrollArea::vertical()
                .max_height(170.)
                .show(ui, |ui| {
                    ui.monospace(&self.preview);
                });
        });
        ui.label("问题描述");
        ui.add(
            egui::TextEdit::multiline(&mut self.description)
                .desired_width(f32::INFINITY)
                .desired_rows(5)
                .char_limit(8000)
                .hint_text("发生了什么？可以填写操作步骤和出现问题的时间。"),
        );
        toolbar_row(ui, CONTROL_H, |ui| {
            ui.label("最低日志级别");
            egui::ComboBox::from_id_salt("level")
                .selected_text(self.level)
                .show_ui(ui, |ui| {
                    for level in ["DEBUG", "INFO", "WARN", "ERROR"] {
                        ui.selectable_value(&mut self.level, level, level);
                    }
                });
        });
        action_row_right(ui, |ui| {
            if primary_pill_button(ui, "保存诊断 ZIP").clicked() {
                self.submit(WorkerCommand::Pick(Picker::Diagnostics));
            }
            if pill_button(ui, "取消").clicked() {
                self.dialogs.pop();
            }
        });
    }
}
