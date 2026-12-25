use super::*;
use atelier_core::{
    cards::{CropEdit, ImageEdit},
    foil::{self, FoilAction, FoilPreviewBackend},
};

pub struct FoilFrames {
    pub backend: FoilPreviewBackend,
    pub fps: u32,
    pub frames: Vec<DecodedImage>,
}

pub struct StagedImage {
    pub index: usize,
    pub edit: ImageEdit,
    pub preview: DecodedImage,
}
impl StagedImage {
    pub fn new(index: usize, png: Vec<u8>, donor_asset: Option<String>) -> Result<Self> {
        Ok(Self {
            index,
            preview: preview(&read_png(&png)?),
            edit: ImageEdit { png, donor_asset },
        })
    }
}
#[derive(Default)]
pub struct Replacement {
    pub images: Vec<StagedImage>,
    pub foils: BTreeMap<String, FoilAction>,
    pub field: Option<CropEdit>,
    pub voices: Vec<(usize, Vec<u8>)>,
    pub warning: Option<String>,
}

pub(super) fn replace_variant(
    core: &AtelierContext,
    id: i64,
    group: u32,
    sync: bool,
    pending: BTreeMap<String, Vec<u8>>,
) -> Result<Replacement> {
    let card = lookup(core, id)?;
    let slots = cards::describe_slots(core, card)?;
    let plan = cards::load_variant_replacement(core, card, &slots, group, sync)?;
    let mut result = Replacement::default();
    for pair in plan.images {
        let source = &slots[pair.source];
        let target = &slots[pair.target];
        let image = read_source(core, source, pending.get(&source.asset))?;
        let (w, h) = target.size.context("缺少目标卡图尺寸")?;
        let image = if image.dimensions() == (w, h) {
            image
        } else {
            atelier_tex::resize_lanczos3(&image, w, h)?
        };
        result.images.push(StagedImage::new(
            pair.target,
            write_png(&image)?,
            Some(source.asset.clone()),
        )?);
        if target.has_foil {
            result
                .foils
                .insert(target.art.clone(), FoilAction::DonorArt(source.art.clone()));
        }
    }
    result.field = plan.field.map(|f| CropEdit {
        before: f.before,
        after: f.after,
        states: Some(vec![0, 1, 2]),
        compatible: None,
    });
    match plan.voice {
        Some(Ok(v)) => result.voices = v.audio.into_iter().collect(),
        Some(Err(e)) => result.warning = Some(format!("{e}（已跳过异画语音）")),
        None => {}
    }
    Ok(result)
}

pub(super) fn read_source(
    core: &AtelierContext,
    s: &SlotDescriptor,
    pending: Option<&Vec<u8>>,
) -> Result<RgbaImage> {
    match pending {
        Some(png) => Ok(read_png(png)?),
        None => current_rgba(core, &s.asset),
    }
}

// Prepare the face and its matching banner atomically. No partial UI update if
// generating the header or reading an original fails.
pub(super) fn stage_crop(
    core: &AtelierContext,
    id: i64,
    index: usize,
    cropped: Option<Vec<u8>>,
) -> Result<CardOutput> {
    let slots = cards::slot_index(core, lookup(core, id)?)?;
    let s = slots.get(index).context("卡图槽位已改变")?;
    let restore = cropped.is_none();
    let png = match cropped {
        Some(bytes) => bytes,
        None => write_png(&original_rgba(core, &s.asset)?)?,
    };
    let mut images = vec![];
    if s.kind == SlotKind::Face {
        if let Some((i, banner)) = slots.iter().enumerate().find(|(_, b)| {
            b.kind == SlotKind::Header
                && b.art == s.art
                && b.variant == s.variant
                && b.state == s.state
        }) {
            let header = if restore {
                write_png(&original_rgba(core, &banner.asset)?)?
            } else {
                cards::generate_card_header(core, id, &s.art, &png)?
            };
            images.push(StagedImage::new(i, header, None)?);
        }
    }
    images.push(StagedImage::new(index, png, None)?);
    Ok(CardOutput::Cropped {
        images,
        restored: restore.then_some(index),
    })
}

impl Session {
    // Each request owns a one-shot reply. Replacing or dropping the receiving
    // widget also discards any late result, without locking navigation.
    pub(in crate::worker) fn preview(&mut self, command: WorkerCommand) {
        let core = &self.core;
        let dir = self.audio_tools.as_deref();
        match command {
            WorkerCommand::LoadFoilPreview {
                card_id,
                slot_index,
                art,
                action,
                pending_face_png,
                reply,
                active,
            } => {
                if active.strong_count() == 0 {
                    return;
                }
                let render = || -> Result<FoilFrames> {
                    let s = slot(core, card_id, slot_index)?;
                    anyhow::ensure!(s.has_foil && s.art == art, "闪卡槽位已改变");
                    let face = read_source(core, &s, pending_face_png.as_ref())?;
                    let action = foil::effective_action(core, &art, &action)?;
                    anyhow::ensure!(active.strong_count() > 0, "预览已关闭");
                    let seq = foil::render_foil_preview(core, &art, &action, &face)?;
                    anyhow::ensure!(active.strong_count() > 0, "预览已关闭");
                    anyhow::ensure!(!seq.frames.is_empty() && seq.fps > 0, "未生成闪卡帧");
                    Ok(FoilFrames {
                        backend: seq.backend,
                        fps: seq.fps,
                        frames: seq.frames.into_iter().map(|f| pixels(&f)).collect(),
                    })
                };
                let _ = reply.send(render().map_err(|e| error_message(&e)));
            }
            WorkerCommand::LoadWave {
                card_id,
                slot_index,
                pending_wem,
                reply,
            } => {
                let decode = || -> Result<_> {
                    let wem = match pending_wem {
                        Some(w) => w,
                        None => voice(core, card_id, slot_index, false)?,
                    };
                    audio::peaks(dir, &wem)
                };
                let _ = reply.send(decode().map_err(|e| error_message(&e)));
            }
            WorkerCommand::SetVoiceGain(gain) => {
                let _ = self.player.set_gain(gain);
            }
            _ => unreachable!(),
        }
    }
}
