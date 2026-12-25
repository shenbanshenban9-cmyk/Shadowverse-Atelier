//! All filesystem, native dialog and core operations are serialized here. The UI
//! receives values and decoded pixels only, never an AtelierContext or its locks.
mod audio;
mod cards;
mod stages_homes;
use crate::{
    assets::Assets,
    fonts, instance,
    widgets::crop_canvas::{CropSource, CropView},
};
use anyhow::{Context, Result};
use atelier_core::cards::CardApplyRequest;
use atelier_core::{
    home,
    master_edits::{self, MasterRecoveryReport},
    packs::{execute_pack_transfer, PackAction, PackScope},
    profiles::ServerMode,
    stages, AtelierContext,
};
pub use cards::*;
use eframe::egui;
pub use stages_homes::*;
use std::sync::{mpsc::SyncSender, Arc};
use std::{
    fs, io,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

#[derive(Clone, Copy)]
pub enum Picker {
    Game,
    Backup,
    Export,
    Import,
    Diagnostics,
    CardExport(i64),
    Image,
    Audio,
}

impl Picker {
    async fn choose(self) -> Option<PathBuf> {
        let dialog = rfd::AsyncFileDialog::new();
        let file = match self {
            Self::Game | Self::Backup => dialog.pick_folder().await,
            Self::Image => {
                dialog
                    .add_filter("图片", &["png", "jpg", "jpeg", "webp"])
                    .pick_file()
                    .await
            }
            Self::Audio => {
                dialog
                    .add_filter("语音", &["wem", "mp3", "wav"])
                    .pick_file()
                    .await
            }
            Self::CardExport(id) => {
                dialog
                    .add_filter("ZIP", &["zip"])
                    .set_file_name(format!("卡牌-{id}.zip"))
                    .save_file()
                    .await
            }
            Self::Import => {
                dialog
                    .add_filter("影之工坊配置", &["zip", "svatelier"])
                    .pick_file()
                    .await
            }
            Self::Export | Self::Diagnostics => {
                let name = if matches!(self, Self::Export) {
                    "影之工坊配置.zip"
                } else {
                    "影之工坊诊断.zip"
                };
                dialog
                    .add_filter("ZIP", &["zip"])
                    .set_file_name(name)
                    .save_file()
                    .await
            }
        }?;
        let mut path = file.path().to_owned();
        if matches!(self, Self::Export | Self::Diagnostics | Self::CardExport(_))
            && path.extension().is_none()
        {
            path.set_extension("zip");
        }
        Some(path)
    }
}

pub enum WorkerCommand {
    Bootstrap,
    SaveSettings {
        game_path: Option<PathBuf>,
        backup_path: PathBuf,
    },
    SwitchServer(ServerMode),
    ReplayMaster {
        force: bool,
        migrate: bool,
    },
    TransferPack {
        action: PackAction,
        scope: PackScope,
        single_card: Option<i64>,
        path: Option<PathBuf>,
    },
    LoadDiagnosticPreview,
    ExportDiagnostics {
        description: String,
        min_level: String,
        target_path: PathBuf,
    },
    SetGuideHidden(bool),
    Pick(Picker),
    LoadStages,
    LoadStageCover(u32),
    OpenStage(u32),
    PickStageImage(u32),
    ApplyStage {
        stage: u32,
        image_png: Vec<u8>,
        recipe: Option<stages::StageRecipe>,
    },
    RestoreStage(u32),
    CrossServerImportStage(u32),
    LoadHomes,
    LoadHomeCover(u32),
    LoadHomePreview {
        id: u32,
        original: bool,
    },
    ApplyHome {
        target: u32,
        donor: u32,
    },
    RestoreHome(u32),
    CrossServerImportHome(u32),
    LoadLibrary,
    LoadCardThumb {
        card_id: i64,
        art: String,
    },
    LoadCardHover {
        card_id: i64,
    },
    WakeImages,
    OpenCard(i64),
    LoadFoilPreview {
        card_id: i64,
        slot_index: usize,
        art: String,
        action: atelier_core::foil::FoilAction,
        pending_face_png: Option<Vec<u8>>,
        reply: Sender<Result<FoilFrames, String>>,
        active: std::sync::Weak<()>,
    },
    LoadWave {
        card_id: i64,
        slot_index: usize,
        pending_wem: Option<Vec<u8>>,
        reply: Sender<Result<Vec<f32>, String>>,
    },
    SetVoiceGain(u16),
    ReplaceVariant {
        card_id: i64,
        group: u32,
        sync: bool,
        pending: std::collections::BTreeMap<String, Vec<u8>>,
    },
    RestoreFace {
        card_id: i64,
        slot_index: usize,
    },
    LoadFace {
        card_id: i64,
        slot_index: usize,
        pending: Option<Vec<u8>>,
    },
    LoadSlotOriginal {
        card_id: i64,
        slot_index: usize,
    },
    GenerateHeader {
        card_id: i64,
        face_art: String,
        replacement_png: Option<Vec<u8>>,
    },
    RenderCrop {
        card_id: i64,
        slot_index: usize,
        source: CropSource,
        view: CropView,
    },
    RenameCard {
        card_id: i64,
        name: String,
        restore: bool,
    },
    ApplyCardEdits {
        card_id: i64,
        request: Box<CardApplyRequest>,
        gains: std::collections::BTreeMap<atelier_audio::pck::MediaKey, u16>,
        cross: bool,
    },
    LoadVariantVoicePlan {
        card_id: i64,
        group: u32,
    },
    DecodeVoicePreview {
        card_id: i64,
        slot_index: usize,
        pending_wem: Option<Vec<u8>>,
        gain: u16,
    },
    StopVoice,
    ConvertVoiceWav {
        card_id: i64,
        slot_index: usize,
        wav_path: PathBuf,
    },
    RestoreVoice {
        card_id: i64,
        slot_index: usize,
    },
    PickImage,
    PickAudio {
        card_id: i64,
        slot_index: usize,
    },
}

impl WorkerCommand {
    pub fn background(&self) -> bool {
        matches!(
            self,
            Self::LoadWave { .. } | Self::LoadFoilPreview { .. } | Self::SetVoiceGain(_)
        )
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub server: ServerMode,
    pub data_dir: String,
    pub game: String,
    pub backup: String,
    pub connected: bool,
    pub counts: [usize; 3],
    pub recovery: MasterRecoveryReport,
}
impl Snapshot {
    fn read(core: &AtelierContext) -> Self {
        Self {
            data_dir: core.base_data.display().to_string(),
            server: core.server,
            game: core
                .settings
                .game_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            backup: core.settings.path.display().to_string(),
            connected: core.persistent.is_some(),
            counts: [
                core.cards.len(),
                stages::discover_stage_ids(&core.assets).len(),
                home::list_home_entries(core).map_or(0, |homes| homes.len()),
            ],
            recovery: core.master_recovery.clone(),
        }
    }
}

pub enum WorkerEvent {
    FontsReady(bool),
    Guide { text: String, hidden: bool },
    Covers(Box<[Option<egui::ColorImage>; 4]>),
    State(Snapshot),
    TransferProgress { percent: f32, label: String },
    Image(u64, GalleryImage),
    Cover(u64, CoverKey, Option<DecodedImage>),
    Finished(Result<Output, String>),
}

pub enum Output {
    Card(Box<CardOutput>),
    Stages(Vec<stages::StageStatus>),
    Stage(Box<OpenedStage>),
    StageImage(StageImage),
    StageChanged(u32, String),
    Homes(Vec<home::HomeEntry>),
    HomeChanged(String),
    Ready,
    Saved,
    Switched,
    Message(String),
    Preview(String),
    GuideHidden(bool),
    Picked(Picker, Option<PathBuf>),
}

pub struct Worker {
    pub commands: Sender<WorkerCommand>,
    pub events: Receiver<WorkerEvent>,
    thumbs: SyncSender<(u64, WorkerCommand)>,
    hover: SyncSender<(u64, WorkerCommand)>,
}

struct Reporter {
    events: Sender<WorkerEvent>,
    ctx: egui::Context,
}
impl Reporter {
    fn send(&self, event: WorkerEvent) {
        if self.events.send(event).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

impl Worker {
    pub fn try_image(&self, epoch: u64, command: WorkerCommand) -> bool {
        let queue = match command {
            WorkerCommand::LoadCardHover { .. } => &self.hover,
            WorkerCommand::LoadCardThumb { .. }
            | WorkerCommand::LoadStageCover(_)
            | WorkerCommand::LoadHomeCover(_)
            | WorkerCommand::LoadHomePreview { .. } => &self.thumbs,
            _ => return false,
        };
        queue.try_send((epoch, command)).is_ok()
            && self.commands.send(WorkerCommand::WakeImages).is_ok()
    }
    pub fn spawn(ctx: egui::Context, data: Option<PathBuf>) -> io::Result<Self> {
        let (thumbs, thumb_rx) = mpsc::sync_channel(6);
        let (hover, hover_rx) = mpsc::sync_channel(1);
        let (commands, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        thread::Builder::new()
            .name("atelier-worker".into())
            .spawn(move || {
                let reporter = Reporter { events: tx, ctx };
                let mut session: Option<Session> = None;
                loop {
                    // Check for foreground work between decodes. Wake messages only
                    // interrupt recv, never generate Finished or change the busy flag.
                    let command = match rx.try_recv() {
                        Ok(c) => c,
                        Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(mpsc::TryRecvError::Empty) => {
                            if let Ok((epoch, job)) =
                                hover_rx.try_recv().or_else(|_| thumb_rx.try_recv())
                            {
                                if let Some(s) = &session {
                                    reporter.send(match job {
                                        WorkerCommand::LoadStageCover(id) => {
                                            CoverKey::Stage(id).decode(&s.core, epoch)
                                        }
                                        WorkerCommand::LoadHomeCover(id) => {
                                            CoverKey::HomeCover(id).decode(&s.core, epoch)
                                        }
                                        WorkerCommand::LoadHomePreview { id, original } => {
                                            CoverKey::HomePreview { id, original }
                                                .decode(&s.core, epoch)
                                        }
                                        _ => WorkerEvent::Image(
                                            epoch,
                                            cards::gallery_image(&s.core, job),
                                        ),
                                    });
                                }
                                continue;
                            }
                            let Ok(c) = rx.recv() else { break };
                            c
                        }
                    };
                    let result = match command {
                        WorkerCommand::WakeImages => continue,
                        job if job.background() => {
                            if let Some(session) = &mut session {
                                session.preview(job);
                            }
                            reporter.ctx.request_repaint();
                            continue;
                        }
                        WorkerCommand::Bootstrap if session.is_none() => {
                            reporter.send(WorkerEvent::FontsReady(fonts::install(&reporter.ctx)));
                            Session::open(data.clone(), &reporter).and_then(|opened| {
                                let core = &mut session.insert(opened).core;
                                let connected = match core.settings.game_path.clone() {
                                    Some(game) => core.connect_game(Some(&game)),
                                    None => Ok(()),
                                };
                                // A stale installation path must not prevent correcting the settings.
                                reporter.send(WorkerEvent::State(Snapshot::read(core)));
                                connected.context("自动读取游戏失败，请检查游戏路径")?;
                                Ok(Output::Ready)
                            })
                        }
                        other => session
                            .as_mut()
                            .context("工作区未初始化")
                            .and_then(|s| s.execute(other, &reporter)),
                    };
                    let result = result.map_err(|err| {
                        let message = error_message(&err);
                        if let Some(s) = &session {
                            let _ = s.core.diagnostics.record(
                                &message,
                                "ERROR",
                                "desktop",
                                "E_WORKER",
                                serde_json::Value::Null,
                            );
                        }
                        message
                    });
                    reporter.send(WorkerEvent::Finished(result));
                }
            })?;
        Ok(Self {
            commands,
            events,
            thumbs,
            hover,
        })
    }
}

fn error_message(error: &anyhow::Error) -> String {
    let mut message = format!("{error:#}");
    if error.chain().any(|e| {
        e.downcast_ref::<io::Error>().is_some_and(|e| {
            matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied
                    | io::ErrorKind::ResourceBusy
                    | io::ErrorKind::WouldBlock
            ) || (cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)))
        })
    }) || message.contains("文件被占用")
    {
        message.push_str("\n请关闭游戏客户端，检查目录写入权限后重试。");
    }
    message
}

struct Session {
    core: AtelierContext,
    _instance: instance::Instance,
    audio_tools: Option<PathBuf>,
    player: audio::Player,
    stage_source: Option<(u32, Vec<u8>)>,
}
impl Session {
    fn open(data: Option<PathBuf>, out: &Reporter) -> Result<Self> {
        let assets = Assets::discover(data)?;
        let guard = instance::acquire(&assets.data)?;
        let core = AtelierContext::open(assets.data.clone(), assets.key()?)?;
        out.send(WorkerEvent::Guide {
            text: assets.guide(),
            hidden: assets.data.join("guide-hidden").is_file(),
        });
        out.send(WorkerEvent::Covers(Box::new(assets.covers())));
        Ok(Self {
            core,
            _instance: guard,
            audio_tools: assets.audio(),
            stage_source: None,
            player: audio::Player::default(),
        })
    }

    fn execute(&mut self, command: WorkerCommand, out: &Reporter) -> Result<Output> {
        use WorkerCommand::*;
        let core = &mut self.core;
        let result = match command {
            Bootstrap => anyhow::bail!("工作区已初始化"),
            Pick(kind) => return Ok(Output::Picked(kind, pollster::block_on(kind.choose()))),
            SetGuideHidden(hidden) => {
                let marker = core.base_data.join("guide-hidden");
                if hidden {
                    fs::File::options()
                        .create(true)
                        .truncate(false)
                        .write(true)
                        .open(marker)?;
                } else if let Err(e) = fs::remove_file(marker) {
                    if e.kind() != io::ErrorKind::NotFound {
                        return Err(e.into());
                    }
                }
                return Ok(Output::GuideHidden(hidden));
            }
            SaveSettings {
                game_path,
                backup_path,
            } => {
                core.diagnostics.register_path(&backup_path);
                if let Some(game) = &game_path {
                    core.diagnostics.register_path(game);
                }
                core.update_settings(game_path.as_deref(), &backup_path)?;
                Output::Saved
            }
            SwitchServer(server) => {
                core.switch_server(server, true)?;
                Output::Switched
            }
            ReplayMaster { force, migrate } => {
                if migrate && core.master_recovery.legacy_available {
                    master_edits::migrate_legacy(core)?;
                }
                core.master_recovery = master_edits::synchronize(core, force)?;
                let report = &core.master_recovery;
                Output::Message(format!(
                    "已登记 {} 项，恢复 {} 项，待确认 {} 项",
                    report.tracked,
                    report.restored,
                    report.pending.len()
                ))
            }
            TransferPack {
                action,
                scope,
                single_card,
                path,
            } => {
                let progress = |fraction: f32, label: &str| {
                    out.send(WorkerEvent::TransferProgress {
                        percent: fraction * 100.,
                        label: label.into(),
                    })
                };
                progress(0., "正在准备");
                let count = execute_pack_transfer(
                    core,
                    action,
                    scope,
                    single_card,
                    path.as_deref(),
                    progress,
                )?;
                let verb = match action {
                    PackAction::Export => "导出",
                    PackAction::Import => "导入",
                    PackAction::Restore => "还原",
                };
                if action != PackAction::Export {
                    let state = master_edits::read_state(core)?;
                    core.master_recovery.pending = state.pending;
                    core.master_recovery.tracked = state.entries.len();
                    core.master_recovery.restored = 0;
                    core.master_recovery.legacy_available &=
                        !master_edits::directory(core)?.join("state.json").is_file();
                }
                Output::Message(format!("已{verb} {count} 项更改"))
            }
            LoadDiagnosticPreview => {
                let preview = core.diagnostics.preview(&core.environment())?;
                return Ok(Output::Preview(serde_json::to_string_pretty(&preview)?));
            }
            ExportDiagnostics {
                description,
                min_level,
                target_path,
            } => {
                core.diagnostics.export(
                    &target_path,
                    &description,
                    &min_level,
                    &core.environment(),
                )?;
                return Ok(Output::Message(format!(
                    "诊断 ZIP 已保存至 {}",
                    target_path.display()
                )));
            }
            LoadStages
            | OpenStage(_)
            | PickStageImage(_)
            | ApplyStage { .. }
            | RestoreStage(_)
            | CrossServerImportStage(_)
            | LoadHomes
            | ApplyHome { .. }
            | RestoreHome(_)
            | CrossServerImportHome(_) => return self.workshop_command(command),
            other => return self.card_command(other),
        };
        self.stage_source = None;
        out.send(WorkerEvent::State(Snapshot::read(core)));
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
