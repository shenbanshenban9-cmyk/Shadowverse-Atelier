//! Animations retain a stable layout and hit target. Only unfinished transitions wake the UI.
use crate::{
    app::Route,
    theme::{accent, modal_frame, CONTROL_H},
};
use eframe::egui::{
    self, vec2, Align2, Color32, Context, FontId, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui,
};

pub fn cubic_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0., 1.))
}
pub fn hover_t(ui: &Ui, id: Id, hovered: bool) -> f32 {
    cubic_out(
        ui.ctx()
            .animate_bool_with_time(id.with("hover"), hovered, 0.18),
    )
}
pub fn press_t(ui: &Ui, id: Id, active: bool) -> f32 {
    cubic_out(
        ui.ctx()
            .animate_bool_with_time(id.with("press"), active, 0.09),
    )
}
fn progress(ctx: &Context, start: f64, duration: f64) -> f32 {
    let elapsed = ctx.input(|i| i.time) - start;
    if elapsed < duration {
        ctx.request_repaint();
    }
    cubic_out((elapsed / duration) as f32)
}
#[derive(Default)]
pub struct RouteTransition {
    current: Route,
    start: Option<f64>,
}
impl RouteTransition {
    pub fn apply(&mut self, ui: &mut Ui, route: Route) {
        if route != self.current {
            self.current = route;
            self.start = Some(ui.input(|i| i.time));
        }
        if let Some(start) = self.start {
            let t = progress(ui.ctx(), start, 0.22);
            ui.multiply_opacity(t);
            ui.add_space(12. * (1. - t));
            if t >= 1. {
                self.start = None;
            }
        }
    }
}

// An area can disappear and later reopen with the same id. A gap in passes starts a new entrance.
#[derive(Clone, Copy)]
pub struct ModalTransition {
    last_pass: u64,
    start: f64,
}
impl ModalTransition {
    pub fn fade(ctx: &Context, id: Id, duration: f64) -> f32 {
        let last_pass = ctx.cumulative_pass_nr();
        let now = ctx.input(|i| i.time);
        let key = id.with("entrance");
        let start = ctx.data_mut(|data| {
            let start = data
                .get_temp::<Self>(key)
                .filter(|prev| prev.last_pass + 1 >= last_pass)
                .map_or(now, |prev| prev.start);
            data.insert_temp(key, Self { last_pass, start });
            start
        });
        progress(ctx, start, duration)
    }
    pub fn show(ctx: &Context, id: Id, contents: impl FnOnce(&mut Ui)) -> egui::ModalResponse<()> {
        let t = Self::fade(ctx, id, 0.18);
        let area = egui::Modal::default_area(id)
            .fade_in(false)
            .anchor(Align2::CENTER_CENTER, vec2(0., 8. * (1. - t)));
        egui::Modal::new(id)
            .area(area)
            .backdrop_color(Color32::from_black_alpha((90. * t) as u8))
            .frame(modal_frame(ctx).multiply_with_opacity(t))
            .show(ctx, |ui| {
                ui.multiply_opacity(t);
                contents(ui);
            })
    }
}

pub fn zoom_uv(uv: Rect, t: f32) -> Rect {
    Rect::from_center_size(uv.center(), uv.size() / (1. + 0.035 * t))
}

pub struct TileMotion {
    pub rect: Rect,
    pub t: f32,
    radius: u8,
}
impl TileMotion {
    pub fn paint(ui: &Ui, rect: Rect, response: &Response, radius: u8, selected: bool) -> Self {
        let t = hover_t(ui, response.id, response.hovered() || response.has_focus());
        let rect = rect.translate(vec2(0., -3. * t));
        if t > 0. {
            for (y, blur, alpha) in [(3, 8, 22.), (7, 18, 18.)] {
                let shadow = egui::epaint::Shadow {
                    offset: [0, y],
                    blur,
                    spread: 0,
                    color: Color32::from_black_alpha((alpha * t) as u8),
                };
                ui.painter().add(shadow.as_shape(rect, radius));
            }
        }
        let v = ui.visuals();
        ui.painter().rect_filled(
            rect,
            radius,
            lerp_color(v.window_fill, v.widgets.hovered.bg_fill, t),
        );
        let tile = Self { rect, t, radius };
        tile.border(ui, selected);
        tile
    }
    pub fn border(&self, ui: &Ui, selected: bool) {
        let t = if selected { 1. } else { self.t };
        let edge = lerp_color(ui.visuals().window_stroke.color, accent(ui), t);
        ui.painter().rect_stroke(
            self.rect,
            self.radius,
            Stroke::new(1. + t, edge),
            StrokeKind::Inside,
        );
    }
}

pub fn toggle_switch(ui: &mut Ui, value: &mut bool, label: &str) -> Response {
    let text = ui.painter().layout_no_wrap(
        label.into(),
        FontId::proportional(15.),
        ui.visuals().text_color(),
    );
    let width = if label.is_empty() {
        38.
    } else {
        46. + text.size().x
    };
    let (rect, mut r) = ui.allocate_exact_size(vec2(width, CONTROL_H), Sense::click());
    if r.clicked() {
        *value = !*value;
        r.mark_changed();
    }
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, label)
    });
    let t = ui
        .ctx()
        .animate_bool_with_time(r.id.with("switch"), *value, 0.16);
    let track = Rect::from_center_size(rect.left_center() + vec2(19., 0.), vec2(38., 22.));
    let fill = lerp_color(ui.visuals().widgets.inactive.bg_stroke.color, accent(ui), t);
    ui.painter().rect_filled(track, 11, fill);
    ui.painter().circle_filled(
        track.left_center() + vec2(11. + 16. * t, 0.),
        8.,
        Color32::WHITE,
    );
    if r.has_focus() || r.hovered() {
        ui.painter()
            .rect_stroke(track.expand(2.), 13, (1., accent(ui)), StrokeKind::Outside);
    }
    ui.painter().galley(
        rect.left_center() + vec2(46., -text.size().y / 2.),
        text,
        ui.visuals().text_color(),
    );
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn segmented_control(ui: &mut Ui, selected: &mut usize, labels: &[&str]) -> Response {
    let width = 70.;
    let (id, rect) = ui.allocate_space(vec2(width * labels.len() as f32 + 4., CONTROL_H));
    let segment = |i: f32| {
        Rect::from_min_size(
            rect.min + vec2(2. + width * i, 2.),
            vec2(width, CONTROL_H - 4.),
        )
    };
    let mut response = ui.interact(rect, id, Sense::hover());
    ui.painter()
        .rect_filled(rect, 17, ui.visuals().extreme_bg_color);
    for (i, label) in labels.iter().enumerate() {
        let r = ui
            .interact(segment(i as f32), id.with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() && *selected != i {
            *selected = i;
            response.mark_changed();
        }
        r.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                ui.is_enabled(),
                *selected == i,
                label,
            )
        });
        if r.has_focus() {
            ui.painter()
                .rect_stroke(r.rect, 15, (1., accent(ui)), StrokeKind::Outside);
        }
    }
    let pos = ui
        .ctx()
        .animate_value_with_time(id.with("segment"), *selected as f32, 0.18);
    ui.painter().rect_filled(segment(pos), 15, accent(ui));
    for (i, label) in labels.iter().enumerate() {
        let color = lerp_color(
            Color32::WHITE,
            ui.visuals().text_color(),
            (pos - i as f32).abs(),
        );
        ui.painter().text(
            segment(i as f32).center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(15.),
            color,
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn easing_and_colors() {
        assert_eq!(
            (cubic_out(-1.), cubic_out(0.), cubic_out(1.), cubic_out(2.)),
            (0., 0., 1., 1.)
        );
        for n in 1..=100 {
            assert!(cubic_out(n as f32 / 100.) >= cubic_out((n - 1) as f32 / 100.));
        }
        let a = Color32::BLACK;
        let b = Color32::from_gray(200);
        assert_eq!(lerp_color(a, b, -1.), a);
        assert_eq!(lerp_color(a, b, 0.5), Color32::from_gray(100));
        assert_eq!(lerp_color(a, b, 2.), b);
    }
    #[test]
    fn controls_click_headlessly() {
        let ctx = Context::default();
        let (mut on, mut selected) = (false, 0);
        let mut frame = |events| {
            let mut targets = [egui::Pos2::ZERO; 2];
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        targets[0] = toggle_switch(ui, &mut on, "test").rect.center();
                        targets[1] = segmented_control(ui, &mut selected, &["one", "two"])
                            .rect
                            .center()
                            + vec2(35., 0.);
                    });
                },
            );
            targets
        };
        for pos in frame(vec![]) {
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
        }
        assert!(on);
        assert_eq!(selected, 1);
    }
    #[test]
    fn route_converges_and_stops_repainting() {
        let ctx = Context::default();
        let mut transition = RouteTransition::default();
        for time in [0., 0.11, 0.23, 0.3, 0.4, 0.5] {
            let output = ctx.run(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        transition.apply(ui, Route::Library);
                        assert!((ui.opacity() - cubic_out((time / 0.22) as f32)).abs() < 1e-5);
                    });
                },
            );
            let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            if time < 0.22 {
                assert!(delay.is_zero());
            }
            if time == 0.5 {
                assert_eq!(delay, std::time::Duration::MAX);
            }
        }
        assert!(transition.start.is_none());
    }
}
