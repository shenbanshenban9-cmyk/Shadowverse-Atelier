use super::*;
use atelier_core::{
    cross_server::{cross_server_transfer, CrossServerKind},
    stages::{StageRecipe, StageStatus},
    texture_io::{current_rgba, original_path, original_rgba},
};
use atelier_tex::{read_png, write_png, RgbaImage};

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub enum CoverKey {
    Stage(u32),
    HomeCover(u32),
    HomePreview { id: u32, original: bool },
}
impl CoverKey {
    pub fn command(self) -> WorkerCommand {
        match self {
            Self::Stage(id) => WorkerCommand::LoadStageCover(id),
            Self::HomeCover(id) => WorkerCommand::LoadHomeCover(id),
            Self::HomePreview { id, original } => WorkerCommand::LoadHomePreview { id, original },
        }
    }

    pub(super) fn decode(self, core: &AtelierContext, epoch: u64) -> WorkerEvent {
        let png = match self {
            Self::Stage(id) => stages::stage_cover_png(core, id),
            Self::HomeCover(id) => home::home_cover_png(core, id),
            Self::HomePreview { id, original } => home::home_preview_png(core, id, original),
        };
        let image = png
            .ok()
            .and_then(|bytes| read_png(&bytes).ok())
            .map(|img| preview(&img));
        WorkerEvent::Cover(epoch, self, image)
    }
}

pub struct StageImage {
    pub size: (u32, u32),
    pub pixels: DecodedImage,
}
pub struct OpenedStage {
    pub status: StageStatus,
    pub original: Option<(u32, u32)>,
    pub current: Option<(u32, u32)>,
    pub auto_fix: bool,
    pub recipe: Option<StageRecipe>,
    pub source: Option<StageImage>,
}

impl Session {
    // Keep the lossless PNG on the worker. A failed write can be retried without
    // copying a multi-megabyte image or base64 string through the UI thread.
    fn set_stage_source(
        &mut self,
        id: u32,
        mut img: RgbaImage,
        png: Option<Vec<u8>>,
    ) -> Result<StageImage> {
        let size = img.dimensions();
        for pixel in img.pixels_mut() {
            pixel[3] = 255;
        }
        let png = match png {
            Some(bytes) => bytes,
            None => write_png(&img)?,
        };
        self.stage_source = Some((id, png));
        let pixels = if size.0.max(size.1) > 1536 {
            cards::pixels(
                &image::DynamicImage::ImageRgba8(img)
                    .thumbnail(1536, 1536)
                    .into_rgba8(),
            )
        } else {
            cards::pixels(&img)
        };
        Ok(StageImage { size, pixels })
    }

    fn open_stage(&mut self, id: u32) -> Result<OpenedStage> {
        let core = &self.core;
        let template = &stages::stage_layers(core, id, false)?[0].0;
        let status = stages::stage_status(core, id)?;
        let current = current_rgba(core, template).ok();
        let size = current.as_ref().map(RgbaImage::dimensions);
        let original = match core.assets.get(template) {
            Some(asset) if original_path(core, template)? != asset.path => {
                Some(original_rgba(core, template)?.dimensions())
            }
            _ => size,
        };
        self.stage_source = None;
        // A missing or damaged sidecar must not prevent restoring the scene.
        let saved = stages::saved_composition(core, id)
            .ok()
            .flatten()
            .and_then(|(recipe, png)| Some((recipe, read_png(&png).ok()?, png)));
        let (recipe, source) = match saved {
            Some((recipe, img, png)) => (
                Some(recipe),
                Some(self.set_stage_source(id, img, Some(png))?),
            ),
            None => (
                None,
                current
                    .map(|img| self.set_stage_source(id, img, None))
                    .transpose()?,
            ),
        };
        Ok(OpenedStage {
            status,
            original,
            current: size,
            auto_fix: stages::requires_post_fix(id),
            recipe,
            source,
        })
    }

    pub(super) fn workshop_command(&mut self, command: WorkerCommand) -> Result<Output> {
        use WorkerCommand::*;
        let core = &self.core;
        Ok(match command {
            LoadStages => Output::Stages(
                stages::discover_stage_ids(&core.assets)
                    .into_iter()
                    .map(|id| stages::stage_status(core, id))
                    .collect::<Result<_>>()?,
            ),
            OpenStage(id) => Output::Stage(Box::new(self.open_stage(id)?)),
            PickStageImage(id) => {
                let Some(path) = pollster::block_on(Picker::Image.choose()) else {
                    return Ok(Output::Ready);
                };
                let image = image::open(path).context("背景图片读取失败")?;
                let image = if image.width().max(image.height()) > 4096 {
                    image.resize(4096, 4096, image::imageops::FilterType::Lanczos3)
                } else {
                    image
                };
                Output::StageImage(self.set_stage_source(id, image.into_rgba8(), None)?)
            }
            ApplyStage {
                stage,
                image_png,
                recipe,
            } => {
                let recipe = recipe.unwrap_or_default();
                recipe.check()?;
                anyhow::ensure!(
                    (-2.0..=2.0).contains(&recipe.post_exposure),
                    "曝光补偿超出范围"
                );
                let png = if image_png.is_empty() && recipe.src.is_empty() {
                    &self
                        .stage_source
                        .as_ref()
                        .filter(|(id, _)| *id == stage)
                        .context("请先选择背景图片")?
                        .1
                } else {
                    &image_png
                };
                stages::apply_stage_backdrop(core, stage, png, &recipe)?;
                Output::StageChanged(
                    stage,
                    format!("已备份并写入场地 {stage:02} 的背景。请重启游戏查看效果。"),
                )
            }
            RestoreStage(id) => {
                stages::restore_stage(core, id)?;
                Output::StageChanged(id, format!("已还原场地 {id:02} 的原始背景和材质。"))
            }
            LoadHomes => Output::Homes(home::list_home_entries(core)?),
            ApplyHome { target, donor } => {
                let report = home::commit_home_replacement_report(core, target, donor)?;
                let text = if report.subtitles_updated {
                    "字幕台词已更新"
                } else {
                    "字幕台词无变化"
                };
                let hint = if report.voice_clips == 0 {
                    "未找到可同步的语音槽，请检查双方的语音包。"
                } else {
                    ""
                };
                Output::HomeChanged(format!(
                    "已备份并写入主界面 {target}，同步点击语音 {} 条，{text}。{hint}",
                    report.voice_clips
                ))
            }
            RestoreHome(id) => {
                home::restore_home(core, id)?;
                Output::HomeChanged(format!("已还原主界面 {id} 的原始资源、语音与台词。"))
            }
            CrossServerImportStage(id) | CrossServerImportHome(id) => {
                let kind = if matches!(command, CrossServerImportStage(_)) {
                    CrossServerKind::Stage(id)
                } else {
                    CrossServerKind::Home(id)
                };
                let count = cross_server_transfer(core, kind)?;
                Output::Message(format!(
                    "已将{}的配置导入另一服，写入 {count} 项。",
                    core.server.label()
                ))
            }
            _ => anyhow::bail!("无效背景操作"),
        })
    }
}
