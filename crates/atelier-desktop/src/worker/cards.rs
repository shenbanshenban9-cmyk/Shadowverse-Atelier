mod edits;
use super::*;
use atelier_audio::pck;
use atelier_core::{
    cards::{self, SlotDescriptor, SlotKind, VariantFace},
    context::MASTER,
    texture_io::{current_rgba, original_path, original_rgba},
};
use atelier_master::{
    battle_field::{self, Coordinates, Target},
    catalog::CardEntry,
    rename,
};
use atelier_tex::{header::trim_png, read_png, write_png};
pub use edits::*;
use image::{imageops, RgbaImage};
use std::collections::{BTreeMap, BTreeSet};

pub type DecodedImage = egui::ColorImage;
#[derive(Default)]
pub struct CardSummary {
    pub id: i64,
    pub art: String,
    pub name: String,
    pub cost: i64,
    pub typ: i64,
    pub job: i64,
    pub rar: i64,
    pub pack: String,
    pub variants: bool,
    pub catalog_ids: Vec<i64>,
    pub catalog_names: Vec<String>,
    pub catalog_packs: Vec<String>,
}
impl CardSummary {
    fn new(core: &AtelierContext, c: &CardEntry) -> Self {
        Self {
            id: c.id,
            art: c.art.clone(),
            name: c.name.clone(),
            cost: c.cost,
            typ: c.typ,
            job: c.job,
            rar: c.rar,
            pack: c.pack.clone(),
            variants: core.has_variants.contains(&c.id),
            catalog_ids: c.catalog_ids.clone(),
            catalog_names: c.catalog_names.clone(),
            catalog_packs: c.catalog_packs.clone(),
        }
    }
}
#[derive(Default)]
pub struct LibraryData {
    pub cards: Vec<CardSummary>,
    pub modified: BTreeSet<i64>,
    pub pack_names: Vec<String>,
}
pub fn library(core: &AtelierContext) -> Result<LibraryData> {
    if core.persistent.is_none() {
        return Ok(LibraryData::default());
    }
    // Include hidden aliases: their packs are searchable on the visible card.
    let mut packs: Vec<_> = core.cards.iter().map(|c| (c.pack_id, &c.pack)).collect();
    packs.sort_by_key(|(id, _)| *id);
    let mut seen = BTreeSet::new();
    Ok(LibraryData {
        pack_names: packs
            .into_iter()
            .filter(|&(_, name)| !name.is_empty() && seen.insert(name))
            .map(|(_, name)| name.clone())
            .collect(),
        cards: core
            .cards
            .iter()
            .filter(|c| !c.catalog_hidden)
            .map(|c| CardSummary::new(core, c))
            .collect(),
        modified: cards::modified_card_ids(core)?.into_iter().collect(),
    })
}
fn lookup(core: &AtelierContext, id: i64) -> Result<&CardEntry> {
    core.cards.iter().find(|c| c.id == id).context("未找到卡牌")
}
pub(super) fn pixels(img: &RgbaImage) -> DecodedImage {
    egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    )
}
pub fn preview(img: &RgbaImage) -> DecodedImage {
    let scale = (640. / img.width().max(img.height()) as f32).min(1.);
    if scale == 1. {
        return pixels(img);
    }
    pixels(&imageops::thumbnail(
        img,
        (img.width() as f32 * scale).max(1.) as u32,
        (img.height() as f32 * scale).max(1.) as u32,
    ))
}
pub enum GalleryImage {
    Thumb(i64, Option<DecodedImage>),
    Hover(i64, Vec<(u8, DecodedImage)>),
}
fn banner(core: &AtelierContext, card_id: i64, art: &str) -> Result<DecodedImage> {
    let header = current_rgba(core, &format!("Card/Header/log_{art}"))
        .and_then(|img| Ok(read_png(&trim_png(&write_png(&img)?)?)?));
    let img = match header {
        Ok(img) => imageops::resize(&img, 500, 100, imageops::FilterType::Triangle),
        Err(_) => {
            let face = read_png(&cards::card_hover_preview_png(core, card_id, art)?)?;
            imageops::crop_imm(&face, 2, 115, 420, 84).to_image()
        }
    };
    Ok(pixels(&img))
}
pub fn gallery_image(core: &AtelierContext, command: WorkerCommand) -> GalleryImage {
    match command {
        WorkerCommand::LoadCardThumb { card_id, art } => {
            GalleryImage::Thumb(card_id, banner(core, card_id, &art).ok())
        }
        WorkerCommand::LoadCardHover { card_id } => {
            let faces = lookup(core, card_id)
                .into_iter()
                .flat_map(|c| {
                    cards::variant_faces(core, c)
                        .into_iter()
                        .filter(move |f| f.variant == 0 && (f.state == 0 || c.typ == 1))
                })
                .filter_map(|f| {
                    let png = cards::card_hover_preview_png(core, card_id, &f.art).ok()?;
                    Some((f.state, pixels(&read_png(&png).ok()?)))
                })
                .collect();
            GalleryImage::Hover(card_id, faces)
        }
        _ => unreachable!("only gallery image commands are queued"),
    }
}

pub struct SlotImages {
    pub current: DecodedImage,
    pub original: DecodedImage,
    pub mask: Option<DecodedImage>,
}
#[derive(Default)]
pub struct OpenedCard {
    pub card: CardSummary,
    pub original_name: String,
    pub faces: Vec<VariantFace>,
    pub slots: Vec<SlotDescriptor>,
    pub images: BTreeMap<usize, SlotImages>,
    pub frames: BTreeMap<usize, (DecodedImage, DecodedImage)>,
    pub fields: BTreeMap<u32, Result<(Coordinates, Coordinates), String>>,
}
pub fn open(core: &AtelierContext, id: i64) -> Result<OpenedCard> {
    let c = lookup(core, id)?;
    let slots = cards::describe_slots(core, c)?;
    let faces = cards::variant_faces(core, c);
    let mut images = BTreeMap::new();
    for (i, s) in slots.iter().enumerate().filter(|(_, s)| s.size.is_some()) {
        let current = preview(&current_rgba(core, &s.asset)?);
        let original = preview(&original_rgba(core, &s.asset)?);
        let mask = matches!(s.kind, SlotKind::Header | SlotKind::Crest).then(|| {
            let mut mask = original.clone();
            for p in &mut mask.pixels {
                *p = egui::Color32::from_black_alpha(255 - p.a());
            }
            mask
        });
        images.insert(
            i,
            SlotImages {
                current,
                original,
                mask,
            },
        );
    }
    let original = fs::read(original_path(core, MASTER)?)?;
    let original_name = rename::card_name(&original, id).unwrap_or_else(|_| c.name.clone());
    let mut fields = BTreeMap::new();
    let mut frames = BTreeMap::new();
    if c.typ == 1 {
        for state in 0..3 {
            if let Ok((frame, mask)) = cards::load_field_frame(core, c.rar, state) {
                // Cover the complement of the flood mask with the panel background.
                let mut outside = pixels(&mask);
                for p in &mut outside.pixels {
                    *p = egui::Color32::from_white_alpha(255 - p.a());
                }
                frames.insert(state, (pixels(&frame), outside));
            }
        }
        let current = fs::read(core.master_path()?)?;
        for face in faces.iter().filter(|f| f.state == 0) {
            let group = face.variant;
            let read = || -> Result<_> {
                let target = if group == 0 {
                    Target::Card(id)
                } else {
                    Target::Resource(cards::variant_resource(core, c, group)?)
                };
                Ok((
                    battle_field::fields(&current, target)?,
                    battle_field::fields(&original, target)?,
                ))
            };
            fields.insert(group, read().map_err(|e| e.to_string()));
        }
    }
    Ok(OpenedCard {
        card: CardSummary::new(core, c),
        original_name,
        faces,
        slots,
        images,
        frames,
        fields,
    })
}
fn slot(core: &AtelierContext, id: i64, index: usize) -> Result<SlotDescriptor> {
    cards::slot_index(core, lookup(core, id)?)?
        .into_iter()
        .nth(index)
        .context("卡牌槽位已改变，请重新打开卡牌")
}
pub fn voice(core: &AtelierContext, id: i64, index: usize, original: bool) -> Result<Vec<u8>> {
    let s = slot(core, id, index)?;
    let key = s.media_key.context("无效语音槽位")?;
    let path = if original {
        original_path(core, &s.asset)?
    } else {
        core.assets[&s.asset].path.clone()
    };
    pck::media_slots(&fs::read(path)?)?
        .remove(&key)
        .context("语音不存在")
}
pub fn plan(core: &AtelierContext, id: i64, group: u32) -> Result<Vec<(usize, Vec<u8>)>> {
    Ok(
        cards::load_variant_voice_plan(core, lookup(core, id)?, group)?
            .audio
            .into_iter()
            .collect(),
    )
}

pub enum CardOutput {
    Library(LibraryData),
    Open(Box<OpenedCard>),
    Renamed(String),
    Applied(cards::CardApplyReport),
    Source {
        image: Arc<RgbaImage>,
        preview: DecodedImage,
        aligned: bool,
    },
    Cropped {
        images: Vec<StagedImage>,
        restored: Option<usize>,
    },
    Variant(u32, Replacement),
    MissingFoils {
        arts: Vec<String>,
        cross: bool,
    },
    Voices(Vec<(usize, Vec<u8>)>),
    Playing(usize, Vec<f32>, f64),
}
impl CardOutput {
    fn source(image: RgbaImage, aligned: bool) -> Self {
        let preview = preview(&image);
        Self::Source {
            image: Arc::new(image),
            preview,
            aligned,
        }
    }
}
impl Session {
    pub(super) fn card_command(&mut self, command: WorkerCommand) -> Result<Output> {
        use atelier_core::cross_server::{cross_server_transfer, CrossServerKind};
        use WorkerCommand::*;
        let core = &mut self.core;
        let dir = self.audio_tools.as_deref();
        if matches!(
            command,
            ApplyCardEdits { .. }
                | ReplaceVariant { .. }
                | LoadVariantVoicePlan { .. }
                | RestoreVoice { .. }
                | PickAudio { .. }
                | DecodeVoicePreview { .. }
        ) {
            self.player.stop();
        }
        let result = match command {
            LoadLibrary => CardOutput::Library(library(core)?),
            OpenCard(id) => CardOutput::Open(Box::new(open(core, id)?)),
            RenameCard {
                card_id,
                name,
                restore,
            } => CardOutput::Renamed(cards::rename_card_and_commit(
                core, card_id, &name, restore,
            )?),
            ApplyCardEdits {
                card_id,
                mut request,
                gains,
                cross,
            } => {
                let mut arts = Vec::new();
                for (art, action) in &request.foils {
                    if matches!(action, atelier_core::foil::FoilAction::DonorArt(_))
                        && atelier_core::foil::foil_requires_common_fallback(core, art, action)?
                    {
                        arts.push(art.clone());
                    }
                }
                if !arts.is_empty() {
                    return Ok(Output::Card(Box::new(CardOutput::MissingFoils {
                        arts,
                        cross,
                    })));
                }
                if !gains.is_empty() {
                    let slots = cards::slot_index(core, lookup(core, card_id)?)?;
                    for (key, gain) in gains {
                        let index = slots
                            .iter()
                            .position(|s| s.media_key == Some(key))
                            .context("语音槽位已改变")?;
                        let wem = match request.voices.remove(&key) {
                            Some(bytes) => bytes,
                            None => voice(core, card_id, index, false)?,
                        };
                        let template = voice(core, card_id, index, true)?;
                        request.voices.insert(
                            key,
                            audio::encode_wav_with_gain_to_wem(dir, &wem, gain, &template)?,
                        );
                    }
                }
                if cross {
                    let count = if request.images.is_empty()
                        && request.field.is_none()
                        && request.variant_fields.is_empty()
                        && request.foils.is_empty()
                        && request.voices.is_empty()
                    {
                        cross_server_transfer(core, CrossServerKind::Card(card_id))?
                    } else {
                        atelier_core::cross_server::transfer_card_edits(core, card_id, *request)?
                    };
                    return Ok(Output::Message(format!(
                        "已向另一服务器导入 {count} 项更改"
                    )));
                }
                CardOutput::Applied(cards::apply_card_edits(core, card_id, *request)?)
            }
            ReplaceVariant {
                card_id,
                group,
                sync,
                pending,
            } => CardOutput::Variant(
                group,
                edits::replace_variant(core, card_id, group, sync, pending)?,
            ),
            RestoreFace {
                card_id,
                slot_index,
            } => edits::stage_crop(core, card_id, slot_index, None)?,
            LoadFace {
                card_id,
                slot_index,
                pending,
            } => {
                let s = slot(core, card_id, slot_index)?;
                CardOutput::source(edits::read_source(core, &s, pending.as_ref())?, false)
            }
            LoadSlotOriginal {
                card_id,
                slot_index,
            } => {
                let s = slot(core, card_id, slot_index)?;
                CardOutput::source(original_rgba(core, &s.asset)?, true)
            }
            PickImage => {
                let Some(path) = pollster::block_on(Picker::Image.choose()) else {
                    return Ok(Output::Ready);
                };
                let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(16384);
                limits.max_image_height = Some(16384);
                limits.max_alloc = Some(256 << 20);
                reader.limits(limits);
                let img = reader.decode()?.into_rgba8();
                anyhow::ensure!(
                    img.width().max(img.height()) <= 16384 && img.as_raw().len() <= 256 << 20,
                    "图片尺寸过大"
                );
                CardOutput::source(img, false)
            }
            GenerateHeader {
                card_id,
                face_art,
                replacement_png,
            } => {
                let png = match replacement_png {
                    Some(png) => png,
                    None => {
                        let face = cards::slot_index(core, lookup(core, card_id)?)?
                            .into_iter()
                            .find(|s| s.kind == SlotKind::Face && s.art == face_art)
                            .context("缺少对应卡面")?;
                        write_png(&current_rgba(core, &face.asset)?)?
                    }
                };
                CardOutput::source(
                    read_png(&cards::generate_card_header(
                        core, card_id, &face_art, &png,
                    )?)?,
                    true,
                )
            }
            RenderCrop {
                card_id,
                slot_index,
                source,
                view,
            } => {
                let s = slot(core, card_id, slot_index)?;
                let current = current_rgba(core, &s.asset)?;
                let input = match source {
                    CropSource::Current => &current,
                    CropSource::Png(ref png) => &read_png(png)?,
                    CropSource::Pixels(ref img) => img,
                };
                let mask = matches!(s.kind, SlotKind::Header | SlotKind::Crest)
                    .then(|| original_rgba(core, &s.asset))
                    .transpose()?;
                let png = view.render(input, current.dimensions(), mask.as_ref())?;
                edits::stage_crop(core, card_id, slot_index, Some(png))?
            }
            LoadVariantVoicePlan { card_id, group } => {
                CardOutput::Voices(plan(core, card_id, group)?)
            }
            RestoreVoice {
                card_id,
                slot_index,
            } => CardOutput::Voices(vec![(slot_index, voice(core, card_id, slot_index, true)?)]),
            DecodeVoicePreview {
                card_id,
                slot_index,
                pending_wem,
                gain,
            } => {
                let wem = match pending_wem {
                    Some(bytes) => bytes,
                    None => voice(core, card_id, slot_index, false)?,
                };
                let (wave, duration) = self.player.preview(dir, &wem, gain)?;
                CardOutput::Playing(slot_index, wave, duration)
            }
            StopVoice => {
                self.player.stop();
                return Ok(Output::Ready);
            }
            PickAudio {
                card_id,
                slot_index,
            } => {
                let Some(wav_path) = pollster::block_on(Picker::Audio.choose()) else {
                    return Ok(Output::Ready);
                };
                return self.card_command(ConvertVoiceWav {
                    card_id,
                    slot_index,
                    wav_path,
                });
            }
            ConvertVoiceWav {
                card_id,
                slot_index,
                wav_path,
            } => {
                let wem =
                    audio::convert(dir, &wav_path, || voice(core, card_id, slot_index, true))?;
                CardOutput::Voices(vec![(slot_index, wem)])
            }
            _ => anyhow::bail!("无效卡牌操作"),
        };
        Ok(Output::Card(Box::new(result)))
    }
}
