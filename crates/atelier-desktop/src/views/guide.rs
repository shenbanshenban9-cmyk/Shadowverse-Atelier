use crate::{app::AtelierApp, theme::*, worker::WorkerCommand};
use eframe::egui::{self, RichText, Ui};

impl AtelierApp {
    pub fn guide_view(&mut self, ui: &mut Ui) {
        ui.heading("使用指南");
        egui::ScrollArea::vertical()
            .id_salt("guide-text")
            .max_height(ui.ctx().content_rect().height() * 0.55)
            .show(ui, |ui| {
                for line in self.guide.trim_start_matches('\u{feff}').lines() {
                    let line = line.trim();
                    if let Some(title) = line.strip_prefix("## ") {
                        ui.add_space(8.);
                        ui.label(RichText::new(title).strong().size(19.).color(accent(ui)));
                    } else if !line.is_empty() && !line.starts_with("# ") {
                        let mut job = egui::text::LayoutJob::default();
                        for (i, span) in line.split("**").enumerate() {
                            let mut format = egui::TextFormat {
                                font_id: egui::FontId::proportional(15.),
                                color: ui.visuals().text_color(),
                                ..Default::default()
                            };
                            if i % 2 == 1 {
                                format.color = ui.visuals().strong_text_color();
                                format.extra_letter_spacing = 0.5;
                            }
                            job.append(&span.replace('`', ""), 0., format);
                        }
                        ui.label(job);
                    }
                }
                ui.collapsing("Noto Sans SC · 字体许可", |ui| {
                    ui.label(include_str!("../../OFL-NotoSansCJK.txt"));
                });
            });
        action_separator(ui);
        let mut hidden = self.hidden;
        split_row(
            ui,
            CONTROL_H,
            |ui| {
                crate::motion::toggle_switch(ui, &mut hidden, "不再自动显示");
            },
            |ui| {
                if primary_pill_button(ui, "知道了").clicked() {
                    self.dialogs.pop();
                }
            },
        );
        if hidden != self.hidden {
            self.submit(WorkerCommand::SetGuideHidden(hidden));
        }
    }
}
