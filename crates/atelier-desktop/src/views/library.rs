use crate::{
    motion::{zoom_uv, TileMotion},
    theme::*,
    worker::{CardSummary, GalleryImage, LibraryData, Worker, WorkerCommand},
};
use eframe::egui::{self, vec2, Rect, RichText, Sense, TextureHandle, Ui};
use std::{
    collections::{BTreeSet, VecDeque},
    time::Duration,
};

const PAGE: usize = 36;
const THUMBS: usize = 180;
pub const JOBS: [&str; 8] = [
    "中立",
    "精灵",
    "皇家护卫",
    "巫师",
    "龙族",
    "梦魔",
    "主教",
    "超越者",
];
pub const RARITIES: [&str; 4] = ["铜卡", "银卡", "金卡", "虹卡"];
#[derive(Default, PartialEq, Clone)]
struct Filters {
    query: String,
    cost: BTreeSet<i64>,
    kind: BTreeSet<i64>,
    job: BTreeSet<i64>,
    rarity: BTreeSet<i64>,
    modified: bool,
    unmodified: bool,
    variants: bool,
    packs: BTreeSet<String>,
}
fn modified(c: &CardSummary, ids: &BTreeSet<i64>) -> bool {
    ids.contains(&c.id) || c.catalog_ids.iter().any(|id| ids.contains(id))
}
fn packs(c: &CardSummary) -> impl Iterator<Item = &String> {
    std::iter::once(&c.pack).chain(&c.catalog_packs)
}
impl Filters {
    fn accepts(&self, c: &CardSummary, ids: &BTreeSet<i64>) -> bool {
        let q = self.query.trim();
        let accepts = |set: &BTreeSet<i64>, x| set.is_empty() || set.contains(&x);
        accepts(&self.cost, c.cost.min(8))
            && accepts(
                &self.kind,
                match c.typ {
                    4 => 2,
                    2 | 3 => 3,
                    other => other,
                },
            )
            && accepts(&self.job, c.job)
            && accepts(&self.rarity, c.rar)
            && (self.modified == self.unmodified || modified(c, ids) == self.modified)
            && (!self.variants || c.variants)
            && (self.packs.is_empty() || packs(c).any(|p| self.packs.contains(p)))
            && (q.is_empty()
                || c.name.contains(q)
                || c.id.to_string().contains(q)
                || c.catalog_names.iter().any(|n| n.contains(q))
                || c.catalog_ids.iter().any(|id| id.to_string().contains(q)))
    }
    fn sidebar(&mut self, ui: &mut Ui, options: &[String]) {
        split_row(
            ui,
            36.,
            |ui| {
                ui.heading("筛选");
            },
            |ui| {
                if pill_button(ui, "重置").clicked() {
                    *self = Self::default();
                }
            },
        );
        ui.spacing_mut().interact_size.y = 22.;
        ui.spacing_mut().item_spacing.y = 5.;
        fn section(ui: &mut Ui, name: &str) {
            ui.add_space(7.);
            ui.separator();
            ui.label(RichText::new(name).strong().weak());
        }
        fn check<T: Ord + Clone>(ui: &mut Ui, set: &mut BTreeSet<T>, key: &T, text: &str) {
            let mut v = set.contains(key);
            if ui.checkbox(&mut v, text).changed() {
                if v {
                    set.insert(key.clone());
                } else {
                    set.remove(key);
                }
            }
        }
        ui.checkbox(
            &mut self.variants,
            RichText::new("仅显示拥有异画的卡牌").strong(),
        );
        section(ui, "费用");
        let gap = 5.;
        let width = ((ui.available_width() - 4. * gap) / 5.).floor();
        for (row, labels) in ["0", "1", "2", "3", "4", "5", "6", "7", "8+"]
            .chunks(5)
            .enumerate()
        {
            toolbar_row(ui, CONTROL_H, |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.spacing_mut().button_padding.x = 2.;
                for (i, &label) in labels.iter().enumerate() {
                    let cost = (row * 5 + i) as i64;
                    let button = egui::Button::new(label).selected(self.cost.contains(&cost));
                    if ui.add_sized([width, CONTROL_H], button).clicked()
                        && !self.cost.remove(&cost)
                    {
                        self.cost.insert(cost);
                    }
                }
            });
        }
        for (name, set, first, labels) in [
            ("分类", &mut self.kind, 1, &["随从", "法术", "护符"][..]),
            ("职业", &mut self.job, 0, &JOBS[..]),
            ("稀有度", &mut self.rarity, 1, &RARITIES[..]),
        ] {
            section(ui, name);
            for (i, label) in labels.iter().enumerate() {
                check(ui, set, &(i as i64 + first), label);
            }
        }
        section(ui, "卡包");
        for name in options {
            check(ui, &mut self.packs, name, name);
        }
        section(ui, "修改状态");
        ui.checkbox(&mut self.modified, "已修改的卡牌");
        ui.checkbox(&mut self.unmodified, "未修改的卡牌");
    }
}
fn pagination(len: usize, page: usize) -> (usize, usize) {
    let total = len.div_ceil(PAGE).max(1);
    (page.min(total - 1), total)
}

#[derive(Default)]
struct GalleryCache {
    entries: VecDeque<(i64, Option<TextureHandle>)>,
    pending: BTreeSet<i64>,
    hovered: Option<(i64, f64)>,
    preview_at: Option<(String, egui::Pos2)>,
    loading_hover: Option<i64>,
    hover: Option<(i64, Vec<(u8, TextureHandle)>)>,
}
impl GalleryCache {
    fn touch(&mut self, id: i64) -> Option<&Option<TextureHandle>> {
        let pos = self.entries.iter().position(|(k, _)| *k == id)?;
        let entry = self.entries.remove(pos)?;
        self.entries.push_front(entry);
        Some(&self.entries.front()?.1)
    }
    fn insert(&mut self, id: i64, texture: Option<TextureHandle>) {
        self.pending.remove(&id);
        self.entries.push_front((id, texture));
        self.entries.truncate(THUMBS);
    }
    fn tile(
        &mut self,
        ui: &mut Ui,
        worker: &Worker,
        epoch: u64,
        card: &CardSummary,
        changed: bool,
        w: f32,
    ) -> egui::Response {
        let image_height = (w - 14.) / 5.;
        let (_, rect) = ui.allocate_space(vec2(w, image_height + 49.));
        let r = ui.interact(
            rect,
            egui::Id::new(("library-card", card.id)),
            Sense::click(),
        );
        if !ui.is_rect_visible(rect) {
            return r;
        }
        let p = ui.painter();
        let tile = TileMotion::paint(ui, rect, &r, 12, false);
        let rect = tile.rect;
        let banner = Rect::from_min_size(rect.min + vec2(7., 7.), vec2(w - 14., image_height));
        p.rect_filled(banner, 7, ui.visuals().extreme_bg_color);
        match self.touch(card.id) {
            Some(Some(tex)) => {
                egui::Image::new(tex)
                    .uv(zoom_uv(
                        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                        tile.t,
                    ))
                    .corner_radius(6)
                    .paint_at(ui, banner);
            }
            Some(None) => {
                p.text(
                    banner.center(),
                    egui::Align2::CENTER_CENTER,
                    "暂无图片",
                    egui::FontId::proportional(12.),
                    ui.visuals().weak_text_color(),
                );
            }
            None => {
                if !self.pending.contains(&card.id)
                    && worker.try_image(
                        epoch,
                        WorkerCommand::LoadCardThumb {
                            card_id: card.id,
                            art: card.art.clone(),
                        },
                    )
                {
                    self.pending.insert(card.id);
                }
            }
        }
        let footer = Rect::from_min_max(banner.left_bottom() - vec2(7., 0.), rect.max);
        let mut clip = footer;
        clip.max.x -= if changed { 28. } else { 12. };
        bold_text(
            &ui.painter_at(clip),
            footer.left_center() + vec2(12., 0.),
            egui::Align2::LEFT_CENTER,
            &card.name,
            15.,
            ui.visuals().strong_text_color(),
        );
        if changed {
            painter_dot(ui, footer.right_center() - vec2(14., 0.));
        }
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
    fn preview(
        &mut self,
        ctx: &egui::Context,
        worker: &Worker,
        epoch: u64,
        card: Option<&CardSummary>,
    ) {
        let now = ctx.input(|i| i.time);
        if self.hovered.map(|x| x.0) != card.map(|c| c.id) {
            self.hovered = card.map(|c| (c.id, now));
        }
        let mut visible = false;
        if let Some(card) = card {
            let wait = 0.3 - (now - self.hovered.unwrap().1);
            if wait > 0. {
                let predicted = ctx.input(|i| i.predicted_dt);
                ctx.request_repaint_after(Duration::from_secs_f64(wait + f64::from(predicted)));
            } else if self.hover.as_ref().is_some_and(|(id, _)| *id == card.id) {
                if let Some(pointer) = ctx.pointer_hover_pos() {
                    self.preview_at = Some((card.name.clone(), pointer));
                    visible = true;
                }
            } else if self.loading_hover.is_none()
                && worker.try_image(epoch, WorkerCommand::LoadCardHover { card_id: card.id })
            {
                self.loading_hover = Some(card.id);
            }
        }
        let alpha = ctx.animate_bool_with_time(egui::Id::new("card-hover-opacity"), visible, 0.16);
        if !visible && alpha <= 0. {
            self.preview_at = None;
            return;
        }
        let (Some((name, pointer)), Some((_, images))) = (&self.preview_at, &self.hover) else {
            return;
        };
        let screen = ctx.content_rect().shrink(10.);
        let count = images.len().max(1) as f32;
        let max_w = (screen.width() - 28. - (count - 1.) * 10.) / count;
        let h = (screen.height() * 0.48).min(360.).min(max_w * 512. / 424.);
        let size = vec2(h * 424. / 512., h);
        let width = (size.x + 10.) * count - 10.;
        let dx = if pointer.x + width + 55. < screen.right() {
            18.
        } else {
            -width - 46.
        };
        let max = screen.max - vec2(width + 28., h + 106.);
        let pos = (*pointer + vec2(dx, 16.)).min(max).max(screen.min);
        egui::Area::new(egui::Id::new("card-hover"))
            .fade_in(false)
            .order(egui::Order::Tooltip)
            .interactable(false)
            .fixed_pos(pos)
            .constrain_to(screen)
            .show(ctx, |ui| {
                ui.multiply_opacity(alpha);
                modal_frame(ctx).inner_margin(12).show(ui, |ui| {
                    ui.set_width(width);
                    ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                    if images.is_empty() {
                        ui.weak("卡面尚未下载");
                    }
                    toolbar_row(ui, h + CONTROL_H, |ui| {
                        for (state, image) in images {
                            ui.vertical(|ui| {
                                ui.set_width(size.x);
                                ui.weak(if *state == 0 {
                                    "进化前"
                                } else {
                                    "进化后"
                                });
                                ui.add(
                                    egui::Image::new(image)
                                        .fit_to_exact_size(size)
                                        .corner_radius(5),
                                );
                            });
                        }
                    });
                });
            });
    }
}
fn painter_dot(ui: &Ui, point: egui::Pos2) {
    ui.painter().circle_filled(point, 4.5, accent(ui));
}
#[derive(Default)]
pub struct Library {
    filters: Filters,
    page: usize,
    data: LibraryData,
    scroll_to_top: bool,
    cache: GalleryCache,
    epoch: u64,
    pub dirty: bool,
}
impl Library {
    pub fn invalidate(&mut self) {
        self.cache = GalleryCache::default();
        self.data = LibraryData::default();
        self.scroll_to_top = true;
        self.epoch += 1;
        self.dirty = true;
    }
    pub fn load(&mut self, data: LibraryData) {
        self.filters.packs.retain(|p| data.pack_names.contains(p));
        self.data = data;
        self.dirty = false;
    }
    pub fn receive(&mut self, ctx: &egui::Context, epoch: u64, result: GalleryImage) {
        if epoch != self.epoch {
            return;
        }
        let upload = |img| ctx.load_texture("gallery", img, egui::TextureOptions::LINEAR);
        match result {
            GalleryImage::Thumb(id, img) => self.cache.insert(id, img.map(upload)),
            GalleryImage::Hover(id, faces) => {
                self.cache.loading_hover = None;
                self.cache.hover = Some((
                    id,
                    faces
                        .into_iter()
                        .map(|(state, img)| (state, upload(img)))
                        .collect(),
                ));
            }
        }
    }
    pub fn show(&mut self, ui: &mut Ui, worker: &Worker) -> Option<i64> {
        let before = self.filters.clone();
        ui.label(RichText::new("卡牌藏馆").size(34.).strong());
        egui::SidePanel::left("filters")
            .exact_width(240.)
            .show_separator_line(true)
            .resizable(false)
            .frame(egui::Frame::new().inner_margin(12))
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("filter-list")
                    .show(ui, |ui| self.filters.sidebar(ui, &self.data.pack_names));
            });
        let mut open = None;
        let mut hovered = None;
        egui::Frame::new().inner_margin(12).show(ui, |ui| {
            ui.separator();
            let mut matches = vec![];
            let mut total = 1;
            toolbar_row(ui, CONTROL_H, |ui| {
                let width = (ui.available_width() - 162.).min(340.);
                styled_text_edit(ui, &mut self.filters.query, width, "搜索卡牌名或编号");
                if before != self.filters {
                    self.page = 0;
                    self.scroll_to_top = true;
                }
                matches = self
                    .data
                    .cards
                    .iter()
                    .filter(|c| self.filters.accepts(c, &self.data.modified))
                    .collect();
                (self.page, total) = pagination(matches.len(), self.page);
                ui.colored_label(
                    accent(ui),
                    format!("{} 张 · {} / {total}", matches.len(), self.page + 1),
                );
            });
            ui.separator();
            let mut scroll = egui::ScrollArea::vertical().id_salt("cards");
            if std::mem::take(&mut self.scroll_to_top) {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll.show(ui, |ui| {
                if matches.is_empty() {
                    ui.weak(if self.data.cards.is_empty() {
                        "暂无卡牌，请在设置中连接游戏。"
                    } else {
                        "没有符合筛选条件的卡牌。"
                    });
                }
                let cols = ((ui.available_width() / 215.) as usize).clamp(3, 5);
                let gap = 14.;
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                let w = ((ui.available_width() + gap) / cols as f32 - gap).floor();
                let start = self.page * PAGE;
                for row in matches[start..(start + PAGE).min(matches.len())].chunks(cols) {
                    toolbar_row(ui, (w - 14.) / 5. + 49., |ui| {
                        for c in row {
                            let response = self.cache.tile(
                                ui,
                                worker,
                                self.epoch,
                                c,
                                modified(c, &self.data.modified),
                                w,
                            );
                            if response.hovered() {
                                hovered = Some(*c);
                            }
                            if response.clicked() {
                                open = Some(c.id);
                            }
                        }
                    });
                }
                ui.separator();
                toolbar_row(ui, CONTROL_H, |ui| {
                    let old = self.page;
                    if ui
                        .add_enabled_ui(old > 0, |ui| pill_button(ui, "上一页"))
                        .inner
                        .clicked()
                    {
                        self.page -= 1;
                    }
                    ui.label(format!("第 {} / {total} 页", old + 1));
                    if ui
                        .add_enabled_ui(old + 1 < total, |ui| pill_button(ui, "下一页"))
                        .inner
                        .clicked()
                    {
                        self.page += 1;
                    }
                    if old != self.page {
                        self.scroll_to_top = true;
                        ui.ctx().request_repaint();
                    }
                });
            });
        });
        self.cache.preview(ui.ctx(), worker, self.epoch, hovered);
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dimensions_aliases_and_quick_filters() {
        let mut c = CardSummary {
            id: 12,
            name: "星".into(),
            catalog_ids: vec![78],
            catalog_names: vec!["月亮".into()],
            catalog_packs: vec!["二".into()],
            pack: "一".into(),
            cost: 12,
            job: 5,
            rar: 4,
            typ: 4,
            variants: true,
            ..Default::default()
        };
        let ids = BTreeSet::from([78]);
        let mut f = Filters {
            cost: [1, 8].into(),
            kind: [2].into(),
            job: [5].into(),
            rarity: [4].into(),
            modified: true,
            variants: true,
            packs: ["二".into()].into(),
            ..Default::default()
        };
        for q in ["星", "亮", "78", "12"] {
            f.query = q.into();
            assert!(f.accepts(&c, &ids));
        }
        f.query = "云".into();
        assert!(!f.accepts(&c, &ids));
        f.query.clear();
        assert!(!f.accepts(&c, &BTreeSet::new()));
        c.variants = false;
        assert!(!f.accepts(&c, &ids));
        c.variants = true;
        c.typ = 3;
        assert!(!f.accepts(&c, &ids));
        f.kind = [3].into();
        assert!(f.accepts(&c, &ids));
        c.typ = 2;
        assert!(f.accepts(&c, &ids));
        f.kind = [2].into();
        c.typ = 4;
        c.job = 0;
        assert!(!f.accepts(&c, &ids));
        c.job = 5;
        c.rar = 1;
        assert!(!f.accepts(&c, &ids));
        c.rar = 4;
        c.cost = 7;
        assert!(!f.accepts(&c, &ids));
        c.cost = 8;
        assert!(f.accepts(&c, &ids));
        c.catalog_packs.clear();
        assert!(!f.accepts(&c, &ids));
    }
    #[test]
    fn modification_filter_combinations_include_aliases() {
        let card = CardSummary {
            id: 1,
            catalog_ids: vec![2],
            ..Default::default()
        };
        for (modified, unmodified, yes, no) in [
            (false, false, true, true),
            (true, false, true, false),
            (false, true, false, true),
            (true, true, true, true),
        ] {
            let filters = Filters {
                modified,
                unmodified,
                ..Default::default()
            };
            assert_eq!(filters.accepts(&card, &[2].into()), yes);
            assert_eq!(filters.accepts(&card, &BTreeSet::new()), no);
        }
    }
    #[test]
    fn last_page_is_clamped() {
        for (n, p) in [(0, 1), (36, 1), (37, 2), (72, 2), (73, 3)] {
            assert_eq!(pagination(n, 99), (p - 1, p));
        }
    }
    #[test]
    fn responsive_rows_hover_click_and_stale_images() {
        for (width, cols) in [(820., 3), (1440., 5)] {
            let ctx = egui::Context::default();
            apply_theme(&ctx, ThemeMode::Light);
            let worker = Worker::spawn(ctx.clone(), None).unwrap();
            let mut library = Library::default();
            library.load(LibraryData {
                cards: (0..40)
                    .map(|id| CardSummary {
                        id,
                        name: format!("card {id}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            });
            let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 570.));
            let last = cols - 1;
            let image = || egui::ColorImage::filled([4, 5], egui::Color32::WHITE);
            library.receive(
                &ctx,
                0,
                GalleryImage::Hover(last, vec![(0, image()), (1, image())]),
            );
            let mut frame = |time, events| {
                let mut clicked = None;
                let _ = ctx.run(
                    egui::RawInput {
                        time: Some(time),
                        events,
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            clicked = library.show(ui, &worker);
                        });
                    },
                );
                clicked
            };
            frame(0., vec![]);
            frame(0.05, vec![]);
            let tile = |id: i64| {
                ctx.read_response(egui::Id::new(("library-card", id)))
                    .unwrap()
                    .rect
            };
            assert_eq!(tile(0).top(), tile(last).top());
            assert!(tile(cols).top() > tile(0).bottom());
            assert!(screen.contains_rect(tile(last)));
            let pos = tile(last).center_bottom() - vec2(0., 18.);
            frame(0.1, vec![egui::Event::PointerMoved(pos)]);
            let popup = || ctx.memory(|m| m.area_rect(egui::Id::new("card-hover")));
            assert!(popup().is_none());
            frame(0.39, vec![]);
            assert!(popup().is_none());
            frame(0.4, vec![]);
            frame(0.45, vec![]);
            assert!(screen.contains_rect(popup().unwrap()));
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(0.5, vec![click(true)]);
            assert_eq!(frame(0.6, vec![click(false)]), Some(last));
            library.invalidate();
            library.receive(&ctx, 0, GalleryImage::Thumb(last, Some(image())));
            assert!(library.cache.entries.is_empty());
        }
    }
    #[test]
    fn bottom_pager_returns_to_first_row() {
        let ctx = egui::Context::default();
        apply_theme(&ctx, ThemeMode::Light);
        let worker = Worker::spawn(ctx.clone(), None).unwrap();
        let mut library = Library::default();
        library.load(LibraryData {
            cards: (0..72)
                .map(|id| CardSummary {
                    id,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1024., 570.));
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        library.show(ui, &worker);
                    });
                },
            )
        };
        let top = |id: i64| {
            ctx.read_response(egui::Id::new(("library-card", id)))
                .unwrap()
                .rect
                .top()
        };
        let _ = frame(vec![]);
        let _ = frame(vec![]);
        let start = top(0);
        let _ = frame(vec![
            egui::Event::PointerMoved(screen.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -2000.),
                modifiers: Default::default(),
            },
        ]);
        for _ in 0..60 {
            let _ = frame(vec![]);
        }
        let output = frame(vec![]);
        assert!(top(0) < 0.);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "下一页" => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap();
        assert!(screen.contains(pos));
        for pressed in [true, false] {
            let _ = frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
        let _ = frame(vec![]);
        assert_eq!(top(36), start);
        assert_eq!(library.page, 1);
    }
    #[test]
    fn bounded_cache_promotes_reads() {
        let mut cache = GalleryCache::default();
        for id in 0..180 {
            cache.insert(id, None);
        }
        cache.touch(0);
        cache.insert(180, None);
        assert!(cache.touch(0).is_some());
        assert!(cache.touch(1).is_none());
    }
}
