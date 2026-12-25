use crate::{
    motion::RouteTransition,
    theme::*,
    views::{
        card_editor::CardEditor,
        gallery::CoverCache,
        homes::Homes,
        library::Library,
        stages::{StageEditor, Stages},
    },
    worker::*,
};
use atelier_core::packs::{PackAction, PackScope};
use eframe::egui::{self, Align, Layout, RichText};
use std::{path::PathBuf, sync::mpsc::TryRecvError};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Route {
    #[default]
    Home,
    Library,
    CardEditor(i64),
    Stages,
    StageEditor(u32),
    Homes,
    HomeEditor(u32),
}
#[derive(Default)]
pub struct Navigation(Vec<Route>);
impl Navigation {
    fn current(&self) -> Route {
        self.0.last().copied().unwrap_or_default()
    }
    pub fn visit(&mut self, route: Route) {
        if route == Route::Home {
            self.0.clear();
        } else if route != self.current() {
            self.0.push(route);
        }
    }
    pub fn back(&mut self) {
        self.0.pop();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dialog {
    Settings,
    Guide,
    Diagnostics,
    Confirm,
    DiscardStage,
    Notice,
}

pub struct AtelierApp {
    pub worker: Worker,
    pub stages: Stages,
    pub homes: Homes,
    pub cover_cache: CoverCache,
    refresh_gallery: bool,
    mode: ThemeMode,
    fonts: Option<bool>,
    closing: bool,
    pub state: Snapshot,
    pub ready: bool,
    pub busy: bool,
    transition: RouteTransition,
    reload_card: Option<i64>,
    pub nav: Navigation,
    pub hero: crate::views::home::Hero,
    pub library: Library,
    editor: CardEditor,
    pub covers: [Option<egui::TextureHandle>; 4],
    pub dialogs: Vec<Dialog>,
    pub confirmation: Option<(String, WorkerCommand)>,
    pub notice: (bool, String),
    pub game: String,
    pub backup: String,
    pub scope: PackScope,
    pub progress: Option<(f32, String)>,
    pub guide: String,
    pub hidden: bool,
    pub description: String,
    pub preview: String,
    pub level: &'static str,
}
impl AtelierApp {
    pub fn new(ctx: &egui::Context, data: Option<PathBuf>) -> std::io::Result<Self> {
        apply_theme(ctx, ThemeMode::Light);
        let mut app = Self {
            stages: Default::default(),
            homes: Default::default(),
            cover_cache: Default::default(),
            refresh_gallery: false,
            worker: Worker::spawn(ctx.clone(), data)?,
            mode: ThemeMode::Light,
            fonts: None,
            closing: false,
            reload_card: None,
            transition: Default::default(),
            nav: Default::default(),
            hero: Default::default(),
            library: Default::default(),
            editor: Default::default(),
            state: Default::default(),
            ready: false,
            busy: false,
            covers: Default::default(),
            dialogs: vec![],
            confirmation: None,
            notice: Default::default(),
            game: String::new(),
            backup: String::new(),
            scope: PackScope {
                cards: true,
                stages: true,
                homes: true,
            },
            progress: None,
            guide: String::new(),
            hidden: false,
            description: String::new(),
            preview: String::new(),
            level: "INFO",
        };
        app.submit(WorkerCommand::Bootstrap);
        Ok(app)
    }
    pub fn submit(&mut self, command: WorkerCommand) {
        if self.busy {
            return;
        }
        if command.background() {
            if self.worker.commands.send(command).is_err() {
                self.disconnected();
            }
            return;
        }
        self.reload_card = match &command {
            WorkerCommand::TransferPack {
                action: PackAction::Import | PackAction::Restore,
                single_card,
                ..
            } => *single_card,
            _ => None,
        };
        self.busy = self.worker.commands.send(command).is_ok();
        if !self.busy {
            self.disconnected();
        }
    }
    fn disconnected(&mut self) {
        self.busy = false;
        self.ready = false;
        self.notify(true, "后台线程已停止，请重新启动影之工坊".into());
    }
    pub fn notify(&mut self, error: bool, message: String) {
        self.notice = (error, message);
        self.dialogs.retain(|d| *d != Dialog::Notice);
        self.dialogs.push(Dialog::Notice);
    }
    pub fn confirm(&mut self, prompt: String, command: WorkerCommand) {
        self.confirmation = Some((prompt, command));
        self.dialogs.push(Dialog::Confirm);
    }
    pub fn open_settings(&mut self) {
        self.reset_paths();
        self.progress = None;
        self.dialogs.push(Dialog::Settings);
    }
    fn reset_paths(&mut self) {
        self.game.clone_from(&self.state.game);
        self.backup.clone_from(&self.state.backup);
    }
    pub fn transfer(&self, action: PackAction, path: Option<PathBuf>) -> WorkerCommand {
        WorkerCommand::TransferPack {
            action,
            path,
            scope: self.scope,
            single_card: None,
        }
    }
    fn picked(&mut self, picker: Picker, path: PathBuf) {
        match picker {
            Picker::CardExport(id) => self.submit(WorkerCommand::TransferPack {
                action: PackAction::Export,
                scope: PackScope {
                    cards: true,
                    ..Default::default()
                },
                single_card: Some(id),
                path: Some(path),
            }),
            Picker::Image | Picker::Audio => unreachable!("worker handles media pickers"),
            Picker::Game => self.game = path.display().to_string(),
            Picker::Backup => self.backup = path.display().to_string(),
            Picker::Export => self.submit(self.transfer(PackAction::Export, Some(path))),
            Picker::Import if matches!(self.nav.current(), Route::CardEditor(_)) => self.confirm(
                format!(
                    "仅导入「{}」的配置？请先关闭游戏。\n{}",
                    self.editor.data.card.name,
                    path.display()
                ),
                self.editor.transfer(PackAction::Import, Some(path)),
            ),
            Picker::Import => self.confirm(
                format!(
                    "将所选类别的配置写入{}游戏？请先关闭游戏。\n{}",
                    self.state.server.label(),
                    path.display()
                ),
                self.transfer(PackAction::Import, Some(path)),
            ),
            Picker::Diagnostics => self.submit(WorkerCommand::ExportDiagnostics {
                description: self.description.clone(),
                min_level: self.level.into(),
                target_path: path,
            }),
        }
    }
    fn finish(&mut self, ctx: &egui::Context, result: Result<Output, String>) {
        self.busy = false;
        match result {
            Ok(Output::Card(result)) => match *result {
                CardOutput::Library(data) => self.library.load(data),
                CardOutput::Open(data) => {
                    self.nav.visit(Route::CardEditor(data.card.id));
                    self.editor = CardEditor::new(ctx, *data);
                }
                CardOutput::Applied(report) => {
                    self.library.invalidate();
                    self.editor.clear();
                    self.notify(
                        false,
                        format!(
                            "已备份并写入「{}」的 {} 项资源。",
                            report.name,
                            report.assets.len()
                        ),
                    );
                    self.submit(WorkerCommand::OpenCard(report.card_id));
                }
                output => {
                    if matches!(output, CardOutput::Renamed(_)) {
                        self.library.invalidate();
                    }
                    self.editor.receive(ctx, output);
                }
            },
            Ok(Output::Stages(entries)) => self.stages.entries = entries,
            Ok(Output::Stage(stage)) => {
                self.nav.visit(Route::StageEditor(stage.status.id));
                if let Some(item) = self
                    .stages
                    .entries
                    .iter_mut()
                    .find(|s| s.id == stage.status.id)
                {
                    *item = stage.status;
                }
                self.stages.editor = StageEditor::new(ctx, *stage);
            }
            Ok(Output::StageImage(src)) => self.stages.editor.set_image(ctx, src),
            Ok(Output::StageChanged(id, message)) => {
                self.notify(false, message);
                self.submit(WorkerCommand::OpenStage(id));
            }
            Ok(Output::Homes(entries)) => self.homes.entries = entries,
            Ok(Output::HomeChanged(message)) => {
                self.cover_cache.clear();
                self.homes.original = false;
                self.notify(false, message);
                self.submit(WorkerCommand::LoadHomes);
            }
            Ok(Output::Ready | Output::Picked(_, None)) => {}
            Ok(Output::Picked(kind, Some(path))) => self.picked(kind, path),
            Ok(Output::Saved) => {
                self.dialogs.clear();
                self.notify(
                    false,
                    if self.state.connected {
                        format!("已保存设置，读取 {} 张卡牌", self.state.counts[0])
                    } else {
                        "已保存设置，尚未连接游戏".into()
                    },
                );
            }
            Ok(Output::Switched) => {
                self.reset_paths();
                self.progress = None;
                self.notify(false, format!("已切换至{}", self.state.server.label()));
            }
            Ok(Output::GuideHidden(hidden)) => self.hidden = hidden,
            Ok(Output::Preview(json)) => self.preview = json,
            Ok(Output::Message(message)) => {
                self.notify(false, message);
                if let Some(id) = self.reload_card.take() {
                    self.submit(WorkerCommand::OpenCard(id));
                }
            }
            Err(message) => {
                self.progress = None;
                self.notify(true, message);
            }
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        loop {
            match self.worker.events.try_recv() {
                Ok(WorkerEvent::FontsReady(ok)) => {
                    self.fonts = Some(ok);
                    // Font definitions take effect on the next pass.
                    ctx.request_discard("install CJK font");
                }
                Ok(WorkerEvent::Guide { text, hidden }) => {
                    self.guide = text;
                    self.hidden = hidden;
                    if !hidden {
                        self.dialogs.push(Dialog::Guide);
                    }
                }
                Ok(WorkerEvent::Covers(images)) => {
                    for (i, image) in images.into_iter().enumerate() {
                        self.covers[i] = image.map(|img| {
                            ctx.load_texture(
                                format!("cover-{i}"),
                                img,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                    }
                }
                Ok(WorkerEvent::Image(epoch, result)) => self.library.receive(ctx, epoch, result),
                Ok(WorkerEvent::Cover(epoch, key, image)) => {
                    self.cover_cache.receive(ctx, epoch, key, image)
                }
                Ok(WorkerEvent::State(state)) => {
                    self.cover_cache.clear();
                    self.stages = Stages::default();
                    self.homes = Homes::default();
                    self.refresh_gallery =
                        matches!(self.nav.current(), Route::Stages | Route::Homes);
                    self.library.invalidate();
                    self.state = state;
                    self.ready = true;
                }
                Ok(WorkerEvent::TransferProgress { percent, label }) => {
                    self.progress = Some((percent, label))
                }
                Ok(WorkerEvent::Finished(result)) => self.finish(ctx, result),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.busy {
                        self.disconnected();
                    }
                    break;
                }
            }
        }
    }
    pub fn editing(&self) -> bool {
        matches!(
            self.nav.current(),
            Route::CardEditor(_) | Route::StageEditor(_) | Route::HomeEditor(_)
        )
    }
    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("navigation")
            .show_separator_line(false)
            .exact_height(66.)
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(egui::Margin::symmetric(24, 0)),
            )
            .show(ctx, |ui| {
                toolbar_row(ui, 66., |ui| {
                    if self.nav.current() != Route::Home
                        && ui
                            .add_enabled_ui(!self.busy, |ui| pill_button(ui, "‹ 返回"))
                            .inner
                            .clicked()
                    {
                        if matches!(self.nav.current(), Route::CardEditor(_)) {
                            self.editor.back();
                        } else if matches!(self.nav.current(), Route::StageEditor(_))
                            && self.stages.editor.dirty
                        {
                            self.dialogs.push(Dialog::DiscardStage);
                        } else {
                            self.stages.editor = StageEditor::default();
                            self.nav.back();
                        }
                    }
                    ui.label(RichText::new("影之工坊").strong().size(21.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let light = self.mode == ThemeMode::Light;
                        if pill_button(ui, if light { "深色" } else { "浅色" }).clicked() {
                            self.mode = if light {
                                ThemeMode::Dark
                            } else {
                                ThemeMode::Light
                            };
                            apply_theme(ctx, self.mode);
                        }
                        let label = format!("{}模式", self.state.server.label());
                        let button =
                            egui::Button::new(RichText::new(label).size(13.)).corner_radius(6);
                        if ui
                            .add_enabled(self.ready && !self.busy, button)
                            .on_hover_text("设置")
                            .clicked()
                        {
                            self.open_settings();
                        }
                        ui.label(
                            RichText::new("SHADOWVERSE ATELIER")
                                .monospace()
                                .size(12.)
                                .color(accent(ui)),
                        );
                    });
                });
            });
    }
}
impl eframe::App for AtelierApp {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.render(ctx);
    }
}
impl AtelierApp {
    fn card_view(&mut self, ui: &mut egui::Ui) {
        if let Some(command) = self.editor.show(ui, self.busy, self.state.server) {
            if matches!(command, WorkerCommand::ApplyCardEdits { cross: true, .. }) {
                self.confirm(
                    "将当前卡牌更改（含待写入内容）导入另一服？将备份并写入目标服，来源服不变。请先关闭目标游戏。".into(),
                    command,
                );
            } else if matches!(
                command,
                WorkerCommand::TransferPack {
                    action: PackAction::Restore,
                    ..
                }
            ) {
                self.confirm(
                    format!(
                        "还原「{}」的单卡配置并清除本卡待写入的调整？请先关闭游戏。",
                        self.editor.data.card.name
                    ),
                    command,
                );
            } else {
                self.submit(command);
            }
        }
    }
    fn library_view(&mut self, ui: &mut egui::Ui) {
        if self.library.dirty && !self.busy && self.dialogs.is_empty() {
            self.library.dirty = false;
            self.submit(WorkerCommand::LoadLibrary);
        }
        if self.busy {
            ui.disable();
        }
        if let Some(id) = self.library.show(ui, &self.worker) {
            self.submit(WorkerCommand::OpenCard(id));
        }
    }
    fn render(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        if self.busy && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
        }
        if self.closing && !self.busy {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.fonts.is_none() && self.busy {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.centered_and_justified(|ui| ui.spinner());
            });
            return;
        }
        self.header(ctx);
        if self.nav.current() != Route::Home {
            self.hero.pause();
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                self.transition.apply(ui, self.nav.current());
                if self.fonts == Some(false) {
                    ui.label("Chinese font not found. Install Noto Sans CJK SC and restart.");
                }
                if self.refresh_gallery && !self.busy && self.dialogs.is_empty() {
                    self.refresh_gallery = false;
                    match self.nav.current() {
                        Route::Stages => self.submit(WorkerCommand::LoadStages),
                        Route::Homes => self.submit(WorkerCommand::LoadHomes),
                        _ => {}
                    }
                }
                if self.busy
                    && matches!(
                        self.nav.current(),
                        Route::Stages | Route::Homes | Route::StageEditor(_) | Route::HomeEditor(_)
                    )
                {
                    ui.disable();
                }
                match self.nav.current() {
                    Route::Library => page_container(ui, 1320., |ui| self.library_view(ui)),
                    Route::CardEditor(_) => self.card_view(ui),
                    Route::Stages => page_container(ui, 1320., |ui| self.stages_view(ui)),
                    Route::StageEditor(id) => {
                        page_container(ui, 1280., |ui| self.stage_view(ui, id))
                    }
                    Route::Homes => page_container(ui, 1320., |ui| self.homes_view(ui)),
                    Route::HomeEditor(id) => {
                        page_container(ui, 1280., |ui| self.home_editor(ui, id))
                    }
                    Route::Home => {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false; 2])
                            .show(ui, |ui| page_container(ui, 1320., |ui| self.home(ui)));
                    }
                }
                let rect = egui::Rect::from_min_size(
                    ui.max_rect().min,
                    egui::vec2(ui.max_rect().width(), 18.),
                );
                gradient(
                    ui.painter(),
                    rect,
                    0.,
                    ui.visuals().panel_fill.gamma_multiply(0.85),
                    egui::Color32::TRANSPARENT,
                );
            });
        if let Route::HomeEditor(id) = self.nav.current() {
            if self.dialogs.is_empty() && self.homes.picker {
                self.home_picker(ctx, id);
            }
        }
        if self.dialogs.is_empty() && matches!(self.nav.current(), Route::CardEditor(_)) {
            if let Some(command) = self.editor.modal(ctx, self.busy) {
                self.submit(command);
            }
            if self.editor.leave && !self.busy {
                self.editor = CardEditor::default();
                self.nav.back();
                self.submit(WorkerCommand::StopVoice);
            }
        }
        self.show_dialog(ctx);
    }
}

#[test]
fn gallery_and_modals_render_headlessly() -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    let data = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    let mut app = AtelierApp::new(&ctx, Some(data.path().to_owned()))?;
    let start = Instant::now();
    while app.busy {
        app.poll(&ctx);
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(20),
            "bootstrap timeout"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.ready && app.fonts == Some(true));
    assert!(app.covers[..3].iter().all(Option::is_some));
    for (mode, size) in [
        (ThemeMode::Light, egui::vec2(1240., 820.)),
        (ThemeMode::Light, egui::vec2(1024., 680.)),
        (ThemeMode::Dark, egui::vec2(1440., 900.)),
        (ThemeMode::Dark, egui::vec2(820., 570.)),
    ] {
        apply_theme(&ctx, mode);
        app.mode = mode;
        app.nav.visit(Route::Home);
        for dialog in [
            None,
            Some(Dialog::Guide),
            Some(Dialog::Settings),
            Some(Dialog::Diagnostics),
            Some(Dialog::Notice),
        ] {
            app.dialogs = dialog.into_iter().collect();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for _ in 0..3 {
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| app.render(ctx),
                );
                assert!(!ctx
                    .tessellate(output.shapes, output.pixels_per_point)
                    .is_empty());
            }
            if let Some(d) = dialog {
                let area = ctx.memory(|m| m.area_rect(egui::Id::new(d))).unwrap();
                assert!(
                    screen.contains_rect(area),
                    "modal overflow {area:?} at {size:?}"
                );
            }
        }
        app.dialogs.clear();
        let sample = crate::views::card_editor::tests::sample();
        let id = sample.card.id;
        app.library.load(LibraryData {
            cards: vec![CardSummary {
                id,
                name: sample.card.name.clone(),
                ..Default::default()
            }],
            modified: [id].into(),
            ..Default::default()
        });
        app.editor = CardEditor::new(&ctx, sample);
        for route in [
            Route::Library,
            Route::CardEditor(id),
            Route::Stages,
            Route::Homes,
            Route::Home,
        ] {
            app.nav.visit(route);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for frame in 0..4 {
                let time = ctx.input(|i| i.time) + 0.15;
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        time: Some(time),
                        ..Default::default()
                    },
                    |ctx| app.render(ctx),
                );
                if frame == 3 {
                    let mut header: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| {
                            if let egui::Shape::Text(text) = &shape.shape {
                                let rect = text.galley.rect.translate(text.pos.to_vec2());
                                if rect.center().y < 66. {
                                    return Some((text.galley.text(), rect));
                                }
                            }
                            None
                        })
                        .collect();
                    header.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
                    let mut expected = vec![
                        "影之工坊",
                        "SHADOWVERSE ATELIER",
                        "国服模式",
                        if mode == ThemeMode::Light {
                            "深色"
                        } else {
                            "浅色"
                        },
                    ];
                    if route != Route::Home {
                        expected.insert(0, "‹ 返回");
                    }
                    assert_eq!(header.iter().map(|v| v.0).collect::<Vec<_>>(), expected);
                    assert!(
                        header.iter().all(|(_, rect)| screen.contains_rect(*rect)
                            && (rect.center().y - 33.).abs() <= 1.),
                        "{route:?} at {size:?}: {header:?}"
                    );
                    assert!(
                        header
                            .windows(2)
                            .all(|pair| pair[0].1.right() <= pair[1].1.left()),
                        "{header:?}"
                    );
                }
                assert!(!ctx
                    .tessellate(output.shapes, output.pixels_per_point)
                    .is_empty());
            }
        }
    }
    for font in [
        egui::FontId::proportional(15.),
        egui::FontId::monospace(15.),
    ] {
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, "影之工坊设置主界面")));
    }
    Ok(())
}

#[test]
fn workshop_routes_and_source_picker_render_headlessly() -> anyhow::Result<()> {
    use atelier_core::{home::HomeEntry, stages::StageStatus};
    let data = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    let mut app = AtelierApp::new(&ctx, Some(data.path().to_owned()))?;
    let start = std::time::Instant::now();
    while app.busy {
        app.poll(&ctx);
        anyhow::ensure!(start.elapsed().as_secs() < 30, "bootstrap timeout");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.dialogs.clear();
    app.stages.entries = (1..=20)
        .map(|id| StageStatus {
            id,
            modified: id == 4,
            has_backup: id == 4,
        })
        .collect();
    app.homes.entries = (1..=20)
        .map(|id| HomeEntry {
            id,
            name: format!("插画 {id}"),
            available: id != 3,
            modified: id == 1,
            has_voice: true,
        })
        .collect();
    app.homes.donor = Some(2);
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (route, picker) in [
            (Route::Stages, false),
            (Route::StageEditor(4), false),
            (Route::Homes, false),
            (Route::HomeEditor(1), false),
            (Route::HomeEditor(1), true),
        ] {
            app.nav.visit(route);
            app.homes.picker = picker;
            egui::__run_test_ctx(|ctx| {
                apply_theme(ctx, mode);
                app.stages.editor = StageEditor::new(
                    ctx,
                    OpenedStage {
                        status: app.stages.entries[3],
                        original: Some((32, 18)),
                        current: Some((32, 18)),
                        auto_fix: true,
                        recipe: Some(atelier_core::stages::StageRecipe {
                            compatibility: true,
                            ..Default::default()
                        }),
                        source: Some(StageImage {
                            size: (32, 18),
                            pixels: egui::ColorImage::filled([32, 18], egui::Color32::BLUE),
                        }),
                    },
                );
                app.render(ctx);
                if picker {
                    assert!(ctx.memory(|m| m.area_rect("home-donor")).is_some());
                }
            });
        }
        apply_theme(&ctx, mode);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(820., 570.));
        for _ in 0..3 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
        }
        let picker = ctx.memory(|m| m.area_rect("home-donor")).unwrap();
        assert!(
            screen.contains_rect(picker),
            "source picker overflow: {picker:?}"
        );
    }
    Ok(())
}

#[test]
fn hero_wakes_on_a_timer_only_while_visible() -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    let ctx = egui::Context::default();
    let data = tempfile::tempdir()?;
    let mut app = AtelierApp::new(&ctx, Some(data.path().to_owned()))?;
    let start = Instant::now();
    while app.busy {
        app.poll(&ctx);
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(20),
            "bootstrap timeout"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut time = 0.;
    for (route, dialog) in [
        (Route::Home, None),
        (Route::Home, Some(Dialog::Settings)),
        (Route::Library, None),
        (Route::Stages, None),
        (Route::Homes, None),
        (Route::Home, None),
    ] {
        app.dialogs = dialog.into_iter().collect();
        app.nav.visit(route);
        let mut delay = Duration::ZERO;
        for _ in 0..16 {
            time += 0.05;
            let output = ctx.run(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1024., 680.),
                    )),
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
            delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        if route == Route::Home && dialog.is_none() {
            assert!(
                !delay.is_zero() && delay <= Duration::from_millis(51),
                "{delay:?}"
            );
        } else {
            assert_eq!(delay, Duration::MAX, "{route:?}");
        }
    }
    Ok(())
}

#[test]
fn route_stack_stops_at_home() {
    let mut nav = Navigation::default();
    nav.visit(Route::Library);
    nav.visit(Route::Stages);
    nav.visit(Route::Stages);
    nav.back();
    assert_eq!(nav.current(), Route::Library);
    nav.visit(Route::Homes);
    nav.visit(Route::Home);
    nav.back();
    assert_eq!(nav.current(), Route::Home);
}
