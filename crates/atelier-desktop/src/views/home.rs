mod title;

use crate::{
    app::{AtelierApp, Route},
    assets::{load_leader, IdleFrame},
    motion::{hover_t, zoom_uv},
    theme::*,
    worker::WorkerCommand,
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, TextureHandle, Ui, Vec2,
};
use std::sync::mpsc::Receiver;

#[derive(Default)]
pub struct Hero {
    title: Option<title::Title>,
    leader: Leader,
    last: Option<f64>,
    elapsed: f64,
    offset: Vec2,
}

#[derive(Default)]
struct Leader {
    decoder: Option<Receiver<IdleFrame>>,
    frames: Vec<IdleFrame>,
    texture: Option<TextureHandle>,
    index: usize,
    next: f64,
}
impl Leader {
    fn advance(&mut self, ui: &Ui, time: f64) -> f64 {
        let decoder = self.decoder.get_or_insert_with(load_leader);
        self.frames.extend(decoder.try_iter());
        if self.frames.is_empty() {
            return 0.05;
        }
        if time + 0.0001 >= self.next {
            let previous = self.index;
            if self.texture.is_none() {
                self.next = time + self.frames[0].delay.as_secs_f64().max(0.016);
            } else {
                while time + 0.0001 >= self.next {
                    self.index = (self.index + 1) % self.frames.len();
                    self.next += self.frames[self.index].delay.as_secs_f64().max(0.016);
                }
                if self.index == previous {
                    return self.next - time;
                }
            }
            let frame = &self.frames[self.index];
            if let Some(tex) = self.texture.as_mut() {
                tex.set(frame.image.clone(), egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "00_idle",
                    frame.image.clone(),
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.next - time
    }
}

fn watermark(ui: &Ui, hero: Rect, offset: Vec2, time: f64) {
    let p = ui.painter_at(hero);
    let ink = if ui.visuals().dark_mode {
        Color32::from_rgba_unmultiplied(140, 170, 255, 22)
    } else {
        Color32::from_rgba_unmultiplied(56, 75, 127, 29)
    };
    // Scale a bounded glyph atlas, even on high-DPI displays.
    let galley = p.layout_no_wrap(
        "SHADOWVERSE ATELIER   ".into(),
        FontId::proportional(100.),
        ink,
    );
    let scale = (hero.width() / 400.).clamp(1.7, 5.);
    let size = galley.size() * scale;
    let mut x = hero.left() + offset.x - size.x * (time / 70.).fract() as f32;
    if x > hero.left() {
        x -= size.x;
    }
    while x < hero.right() {
        let mut text = egui::Shape::galley(egui::Pos2::ZERO, galley.clone(), ink);
        text.scale(scale);
        text.translate(vec2(x, hero.center().y + offset.y - size.y * 0.5));
        p.add(text);
        x += size.x;
    }
    let mut fade = hero;
    fade.min.y += hero.height() * 0.45;
    fade.max.y -= hero.height() * 0.16;
    gradient(&p, fade, 0., Color32::TRANSPARENT, ui.visuals().panel_fill);
    p.rect_filled(
        Rect::from_min_max(fade.left_bottom(), hero.max),
        0,
        ui.visuals().panel_fill,
    );
}

fn orbit(ui: &Ui, hero: Rect) {
    let p = ui.painter_at(hero);
    let mut glow = egui::Mesh::default();
    let mut line = Vec::new();
    for i in 0..=96 {
        let t = i as f32 / 96.;
        let point = pos2(
            hero.left() + hero.width() * t,
            hero.bottom() - 1. - 8. * (1. - (2. * t - 1.).powi(2)),
        );
        line.push(point);
        for (dy, alpha) in [(24., 0), (8., 22), (0., 62)] {
            glow.colored_vertex(
                point - vec2(0., dy),
                Color32::from_rgba_unmultiplied(51, 93, 255, alpha),
            );
        }
        if i > 0 {
            for j in [3 * i, 3 * i + 1] {
                glow.add_triangle(j - 3, j - 2, j);
                glow.add_triangle(j - 2, j, j + 1);
            }
        }
    }
    p.add(glow);
    p.add(egui::Shape::line(
        line,
        (1., accent(ui).gamma_multiply(0.42)),
    ));
}

impl Hero {
    pub fn pause(&mut self) {
        self.last = None;
    }
    fn paint(
        &mut self,
        ui: &Ui,
        hero: Rect,
        active: bool,
        fallback: Option<&TextureHandle>,
    ) -> Rect {
        let now = ui.input(|i| i.time);
        let dt = if active {
            (now - self.last.replace(now).unwrap_or(now)).clamp(0., 0.1)
        } else {
            self.pause();
            0.
        };
        self.elapsed += dt;
        let pointer = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|_| active && ui.rect_contains_pointer(hero));
        let target = pointer.map_or(Vec2::ZERO, |p| {
            (p - hero.center()) / hero.size() * vec2(32., 18.)
        });
        let ease = 1. - (-(dt as f32).min(0.04) / 0.086).exp();
        self.offset += (target - self.offset) * ease;
        watermark(ui, hero, self.offset, self.elapsed);
        let width = (hero.width() * 0.512).min((hero.height() - 16.) * 620. / 415.);
        let right = Rect::from_center_size(
            hero.center() + vec2(hero.width() * 0.244, -5.),
            vec2(width, width * 415. / 620.),
        );
        let mut wait = 0.05_f64;
        if active {
            wait = wait.min(self.leader.advance(ui, self.elapsed));
        }
        if let Some(tex) = self.leader.texture.as_ref().or(fallback) {
            egui::Image::new(tex).paint_at(ui, right);
            let mut fade = right;
            fade.min.y += right.height() * 0.83;
            gradient(
                ui.painter(),
                fade,
                0.,
                Color32::TRANSPARENT,
                ui.visuals().panel_fill,
            );
        } else {
            for radius in [0.33, 0.4, 0.46] {
                ui.painter().circle_stroke(
                    right.center(),
                    right.height() * radius,
                    (1., accent(ui).gamma_multiply(0.24)),
                );
            }
        }
        orbit(ui, hero);
        let unit = (hero.width() * 0.088)
            .clamp(84., 164.)
            .min((hero.height() - 114.) / 2.06);
        let glyphs = Rect::from_min_size(
            pos2(hero.left() + 10., hero.center().y - unit * 1.03 - 19.),
            vec2(2.08, 2.06) * unit,
        );
        ui.painter().text(
            glyphs.left_top() - vec2(0., 16.),
            Align2::LEFT_BOTTOM,
            "SHADOWVERSE ATELIER",
            FontId::monospace(12.),
            accent(ui),
        );
        let moving = self
            .title
            .get_or_insert_with(|| title::Title::new(ui))
            .paint(ui, glyphs, pointer, self.elapsed as f32, ease);
        if active {
            if moving || (target - self.offset).length_sq() > 0.01 {
                wait = wait.min(1. / 60.);
            }
            // egui subtracts predicted_dt from delayed wakeups. Compensate so
            // a short residual delay never turns into an immediate repaint loop.
            ui.ctx()
                .request_repaint_after_secs(wait.max(0.004) as f32 + ui.input(|i| i.predicted_dt));
        }
        Rect::from_min_size(
            glyphs.left_bottom() + vec2(0., 22.),
            vec2(hero.width() * 0.47, CONTROL_H),
        )
    }
}

impl AtelierApp {
    pub fn home(&mut self, ui: &mut Ui) {
        self.recovery_bar(ui);
        let height = ui.ctx().content_rect().height();
        let width = ui.available_width();
        let h = (height * 0.56).clamp(300., 660.);
        let (hero, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
        let active = self.dialogs.is_empty()
            && ui.is_rect_visible(hero)
            && !ui.input(|i| i.viewport().minimized == Some(true));
        let controls = self.hero.paint(ui, hero, active, self.covers[3].as_ref());
        let mut controls = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(controls)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        if controls
            .add_enabled_ui(self.ready && !self.busy, |ui| {
                primary_pill_button(ui, "设置")
            })
            .inner
            .clicked()
        {
            self.open_settings();
        }
        if !self.state.connected {
            controls.colored_label(accent(ui), "请先在设置中选择游戏目录");
        }
        ui.add_space(14.);
        let gap = 20.;
        let card_w = ((width - 2. * gap) / 3.).floor();
        let card_h = (height * 0.23).clamp(150., 245.);
        toolbar_row(ui, card_h, |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (i, (route, label)) in [
                (Route::Library, "卡牌 ↗"),
                (Route::Stages, "背景 ↗"),
                (Route::Homes, "主界面 ↗"),
            ]
            .into_iter()
            .enumerate()
            {
                let (rect, response) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                let t = hover_t(ui, response.id, response.hovered() || response.has_focus());
                let rect = rect.translate(vec2(0., -3. * t));
                let p = ui.painter();
                if t > 0. {
                    p.rect_filled(
                        rect.translate(vec2(0., 4. * t)),
                        6,
                        Color32::from_rgb(36, 74, 255).gamma_multiply(t),
                    );
                }
                if let Some(tex) = &self.covers[i] {
                    let ratio = rect.aspect_ratio() / tex.aspect_ratio();
                    let size = vec2(ratio.min(1.), ratio.recip().min(1.));
                    let uv = Rect::from_min_size(
                        pos2((1. - size.x) / 2., (1. - size.y) * [0.31, 0.5, 0.41][i]),
                        size,
                    );
                    egui::Image::new(tex)
                        .uv(zoom_uv(uv, t))
                        .corner_radius(6)
                        .paint_at(ui, rect);
                } else {
                    p.rect_filled(rect, 6, accent(ui));
                }
                gradient(
                    p,
                    Rect::from_min_max(rect.min + vec2(0., card_h * 0.2), rect.max),
                    6.,
                    Color32::TRANSPARENT,
                    Color32::from_rgba_unmultiplied(16, 20, 29, 238),
                );
                bold_text(
                    p,
                    rect.left_bottom() + vec2(24., -20.),
                    Align2::LEFT_BOTTOM,
                    label,
                    30.,
                    Color32::WHITE,
                );
                if response.clicked() && !self.busy {
                    match route {
                        Route::Library => self.library.invalidate(),
                        Route::Stages => self.submit(WorkerCommand::LoadStages),
                        Route::Homes => self.submit(WorkerCommand::LoadHomes),
                        _ => unreachable!(),
                    }
                    self.nav.visit(route);
                }
            }
        });
    }

    fn recovery_bar(&mut self, ui: &mut Ui) {
        let recovery = &self.state.recovery;
        let pending = recovery.pending.len();
        let legacy = recovery.legacy_available;
        if pending == 0 && recovery.restored == 0 && !legacy {
            return;
        }
        let status = if legacy {
            "发现旧版备份，可登记仍保留的文本与取景更改。".into()
        } else {
            format!(
                "更新恢复  ·  已恢复 {} 项，待确认 {pending} 项",
                recovery.restored
            )
        };
        card_frame(ui)
            .stroke((1., accent(ui)))
            .inner_margin(12)
            .show(ui, |ui| {
                split_row(
                    ui,
                    CONTROL_H,
                    |ui| {
                        ui.colored_label(accent(ui), status);
                    },
                    |ui| {
                        ui.add_enabled_ui(!self.busy, |ui| {
                            if primary_pill_button(
                                ui,
                                if legacy {
                                    "迁移旧版更改"
                                } else {
                                    "检查并恢复"
                                },
                            )
                            .clicked()
                            {
                                self.submit(WorkerCommand::ReplayMaster {
                                    force: false,
                                    migrate: legacy,
                                });
                            }
                            if pending > 0 && danger_pill_button(ui, "强制重放").clicked() {
                                self.confirm_force();
                            }
                        });
                    },
                );
            });
    }
}
