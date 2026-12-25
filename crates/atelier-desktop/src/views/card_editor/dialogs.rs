use super::*;

impl CardEditor {
    pub fn modal(&mut self, ctx: &egui::Context, busy: bool) -> Option<WorkerCommand> {
        let mut modal = self.modal.take()?;
        let mut close = false;
        let mut cmd = None;
        let width: f32 = match &modal {
            Modal::Crop(c) => c.width(self),
            Modal::Variants => 750.,
            Modal::Foil(_) | Modal::Fallback { .. } => 540.,
            _ => 480.,
        };
        let id = egui::Id::new(("editor-modal", std::mem::discriminant(&modal)));
        let response = ModalTransition::show(ctx, id, |ui| {
            ui.set_width(width.min((ctx.content_rect().width() - 84.).max(260.)));
            if busy {
                ui.spinner();
                ui.disable();
            }
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 115.).max(100.))
                .show(ui, |ui| match &mut modal {
                    Modal::Crop(c) => cmd = c.show(ui, self, &mut close),
                    Modal::Foil(f) => cmd = f.show(ui, self, &mut close),
                    Modal::Variants => {
                        ui.heading("选择要替换的异画");
                        let cols = (ui.available_width() / 175.).floor().clamp(1., 4.) as usize;
                        let mut selected = None;
                        for row in self.groups.chunks(cols) {
                            ui.columns(cols, |columns| {
                                for (col, group) in columns.iter_mut().zip(row) {
                                    let i = group.images[0].source;
                                    let width = col.available_width();
                                    let size = vec2(width, width * 1024. / 848. + CONTROL_H + 14.);
                                    let (rect, response) =
                                        col.allocate_exact_size(size, egui::Sense::click());
                                    let tile = TileMotion::paint(col, rect, &response, 10, false);
                                    let mut art = tile.rect.shrink(7.);
                                    art.max.y -= CONTROL_H;
                                    egui::Image::new(self.texture(i))
                                        .corner_radius(6)
                                        .paint_at(col, art);
                                    col.painter().text(
                                        art.center_bottom() + vec2(0., CONTROL_H / 2.),
                                        egui::Align2::CENTER_CENTER,
                                        format!("异画 {}", group.group),
                                        egui::FontId::proportional(16.),
                                        col.visuals().strong_text_color(),
                                    );
                                    if response
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        selected = Some(group.group);
                                        close = true;
                                    }
                                }
                            });
                        }
                        if let Some(group) = selected {
                            self.modal = Some(Modal::AskVoice(group));
                        }
                        action_row_right(ui, |ui| {
                            if pill_button(ui, "取消").clicked() {
                                close = true;
                            }
                        });
                    }
                    Modal::AskVoice(group) => {
                        ui.heading("是否同步替换异画音频？");
                        ui.label(format!(
                            "卡图与横幅将换成异画 {group}。是否一起替换出牌、攻击、被破坏等语音？"
                        ));
                        action_row_right(ui, |ui| {
                            if pill_button(ui, "取消").clicked() {
                                close = true;
                            }
                            let no = pill_button(ui, "否").clicked();
                            let sync = primary_pill_button(ui, "是").clicked();
                            if sync || no {
                                let pending = self
                                    .data
                                    .slots
                                    .iter()
                                    .filter(|s| s.variant == *group)
                                    .filter_map(|s| {
                                        Some((
                                            s.asset.clone(),
                                            self.draft.images.get(&s.asset)?.png.clone(),
                                        ))
                                    })
                                    .collect();
                                cmd = Some(WorkerCommand::ReplaceVariant {
                                    card_id: self.data.card.id,
                                    group: *group,
                                    sync,
                                    pending,
                                });
                            }
                        });
                    }
                    Modal::Fallback { arts, cross } => {
                        ui.heading("来源异画没有动态闪卡效果");
                        ui.label(format!(
                            "检测到 {} 个卡面的来源缺少动态特效。是否使用通用闪卡特效？",
                            arts.len()
                        ));
                        action_row_right(ui, |ui| {
                            if pill_button(ui, "取消写入").clicked() {
                                close = true;
                            }
                            let keep = pill_button(ui, "保留当前特效").clicked();
                            let common = primary_pill_button(ui, "使用通用特效").clicked();
                            if common || keep {
                                cmd = self.fallback(arts, common, *cross);
                                close = true;
                            }
                        });
                    }
                    Modal::Rename(value) => {
                        let card_id = self.data.card.id;
                        ui.heading("自定义卡名");
                        ui.weak(format!("原名  {}", self.data.original_name));
                        styled_text_edit(ui, value, ui.available_width(), "输入新卡名");
                        let valid = valid_name(value);
                        if !valid {
                            ui.colored_label(
                                DANGER,
                                "请输入 1–60 个字符，不能含 <>『』 或控制字符。",
                            );
                        }
                        if card_id == 10734120 {
                            ui.label("会同步修改超进化召唤物及相关说明。");
                        }
                        ui.weak("改名将立即备份并写入游戏，重启游戏后生效。");
                        action_row_right(ui, |ui| {
                            let save = ui
                                .add_enabled_ui(valid, |ui| primary_pill_button(ui, "备份并写入"))
                                .inner
                                .clicked();
                            let restore = pill_button(ui, "恢复原名").clicked();
                            if pill_button(ui, "取消").clicked() {
                                close = true;
                            }
                            if restore || save {
                                cmd = Some(WorkerCommand::RenameCard {
                                    card_id,
                                    name: value.clone(),
                                    restore,
                                });
                            }
                        });
                    }
                    Modal::Discard => {
                        ui.heading("放弃本卡待写入的更改？");
                        action_row_right(ui, |ui| {
                            if danger_pill_button(ui, "放弃并返回").clicked() {
                                self.leave = true;
                                close = true;
                            }
                            if pill_button(ui, "继续编辑").clicked() {
                                close = true;
                            }
                        });
                    }
                });
        });
        if !close && (busy || !response.should_close()) {
            self.modal = Some(modal);
        }
        cmd
    }
}
