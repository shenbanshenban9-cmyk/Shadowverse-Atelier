//! Card catalog and editor. Slot numbers are zero-based, voice clip numbers are one-based.
mod apply;
mod modified;
mod variant;
mod voice;
use crate::{
    card_layers::{layers, LayerRole},
    texture_io::{self, MATERIALS, TEXTURES},
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
pub(crate) use apply::stage_card_edits;
pub use apply::{
    apply_card_edits, rename_card_and_commit, CardApplyReport, CardApplyRequest, CropEdit,
    ImageEdit, Rename,
};
use atelier_audio::pck::MediaKey;
use atelier_master::{
    catalog::CardEntry,
    master_memory::MasterMemory,
    schema::{CardMaster, CardResourceMaster, CardStyleResource},
};
use atelier_tex::{read_png, resize_lanczos3, write_png, RgbaImage};
pub use modified::{modified_card_ids, modified_card_ids_for};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
pub use variant::{
    complete_variant_groups, load_variant_replacement, variant_field, VariantField, VariantGroup,
    VariantImage, VariantReplacement,
};
pub(crate) use voice::VoiceResource;
pub use voice::{
    append_style_voices, apply_wem_gain, load_variant_voice_plan, preview_wem_gain,
    variant_voice_plan, voice_banks, LoadedVariantVoicePlan, VariantVoicePlan, VoiceMatch,
};

const HEADER: &str = "Card/Header/log_";
const CREST: &str = "Card/IconCrest/CRT_";
// Older local backups may still contain player avatars.
const EMBLEM: &str = "UI/Emblem/utx_tex_em_";

#[derive(Debug, Clone, Serialize)]
pub struct VariantFace {
    pub label: String,
    pub art: String,
    pub variant: u32,
    pub state: u8,
    pub resource: Option<i64>,
}
impl VariantFace {
    fn new(art: String, variant: u32, state: u8, resource: Option<i64>) -> Self {
        let state_label = if state == 0 { "进化前" } else { "进化后" };
        let label = if variant == 0 {
            state_label.to_owned()
        } else {
            format!("异画 {variant}（{state_label}）")
        };
        Self {
            art,
            variant,
            state,
            resource,
            label,
        }
    }
    pub(crate) fn resource_id(&self) -> Result<i64> {
        Ok(match self.resource {
            Some(id) => id,
            None => self.art.parse()?,
        })
    }
}
pub type StyleFaces = BTreeMap<(String, String), BTreeMap<i64, Vec<VariantFace>>>;
pub(crate) fn face_asset(ctx: &AtelierContext, art: &str) -> Option<String> {
    [format!("{TEXTURES}{art}"), format!("{MATERIALS}{art}_M")]
        .into_iter()
        .find(|n| ctx.assets.contains_key(n))
}
fn offset(art: &str, delta: i64) -> Option<String> {
    Some(art.parse::<i64>().ok()?.checked_add(delta)?.to_string())
}
pub fn foil_name(ctx: &AtelierContext, art: &str) -> Option<String> {
    let premium = ctx
        .premium_art
        .get(art)
        .cloned()
        .or_else(|| offset(art, 10))?;
    Some(format!("{MATERIALS}{premium}_M"))
}
pub(crate) fn configure(ctx: &mut AtelierContext, raw: &[u8]) -> Result<()> {
    let master = MasterMemory::parse(raw)?;
    let mut pairs = BTreeMap::new();
    for c in CardMaster::read(&master)? {
        pairs.insert(c.id, c.pair);
        ctx.card_resources.insert(c.id, c.resource);
    }
    ctx.voice_resources = voice::resources(&master)?;
    if master.toc().contains_key(CardStyleResource::TABLE) {
        let arts: BTreeMap<_, _> = CardResourceMaster::read(&master)?
            .into_iter()
            .map(|r| (r.id, r.art_name()))
            .collect();
        let mut styles = BTreeMap::<i64, BTreeMap<i64, i64>>::new();
        for row in CardStyleResource::read(&master)? {
            styles
                .entry(row.card)
                .or_default()
                .insert(row.style, row.resource);
        }
        for card in &ctx.cards {
            let Some(base) = styles.get(&card.id) else {
                continue;
            };
            let pair = pairs[&card.id];
            for (&sid, &rid) in base {
                let Some(art) = arts.get(&rid).filter(|a| face_asset(ctx, a).is_some()) else {
                    continue;
                };
                // Styles can have a nonstandard foil ID for every card type.
                // Only followers have a second, evolved face.
                if pair != card.id {
                    if let Some(premium) = styles
                        .get(&pair)
                        .and_then(|s| s.get(&sid))
                        .and_then(|id| arts.get(id))
                        .filter(|a| *a != art)
                    {
                        ctx.premium_art
                            .entry(art.clone())
                            .or_insert_with(|| premium.clone());
                        if card.typ == 1 {
                            if let (Some(a), Some(p)) = (offset(art, 1), offset(premium, 1)) {
                                ctx.premium_art.entry(a).or_insert(p);
                            }
                        }
                    }
                }
                let mut faces = vec![VariantFace::new(art.clone(), 0, 0, Some(rid))];
                if let Some(next) = offset(art, 1).filter(|n| {
                    card.typ == 1
                        && ctx.assets.contains_key(&format!("{HEADER}{n}"))
                        && face_asset(ctx, n).is_some()
                }) {
                    faces.push(VariantFace::new(next.clone(), 0, 1, Some(next.parse()?)));
                }
                let groups = ctx
                    .style_faces
                    .entry((card.art.clone(), card.evo.clone()))
                    .or_default();
                if card.typ == 1 {
                    groups.insert(sid, faces);
                } else {
                    groups.entry(sid).or_insert(faces);
                }
            }
        }
    }
    ctx.has_variants = ctx
        .cards
        .iter()
        .filter(|c| {
            variant_faces(ctx, c)
                .iter()
                .any(|f| f.variant > 0 && f.state == 0 && f.art != c.art)
        })
        .map(|c| c.id)
        .collect();
    Ok(())
}

pub fn variant_faces(ctx: &AtelierContext, card: &CardEntry) -> Vec<VariantFace> {
    let mut result = vec![VariantFace::new(card.art.clone(), 0, 0, None)];
    let prefix = card.art.strip_suffix("00");
    let evo = prefix
        .map(|p| format!("{p}01"))
        .unwrap_or_else(|| card.evo.clone());
    if !evo.is_empty() && evo != card.art && face_asset(ctx, &evo).is_some() {
        result.push(VariantFace::new(evo, 0, 1, None));
    }
    if let Some(prefix) = prefix {
        let header = format!("{HEADER}{prefix}");
        let numbers: BTreeSet<_> = ctx
            .assets
            .range(header.clone()..)
            .map_while(|(n, _)| n.strip_prefix(&header))
            .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
            .filter_map(|s| s.parse::<u8>().ok())
            .collect();
        for &n in &numbers {
            if n < 2 || n % 2 != 0 || (numbers.contains(&1) && !numbers.contains(&(n + 1))) {
                continue;
            }
            for state in 0..=1 {
                let art = format!("{prefix}{:02}", n + state);
                if numbers.contains(&(n + state)) && face_asset(ctx, &art).is_some() {
                    result.push(VariantFace::new(art, (n / 2).into(), state, None));
                }
            }
        }
    }
    let mut group = result.last().unwrap().variant;
    if let Some(styles) = ctx.style_faces.get(&(card.art.clone(), card.evo.clone())) {
        for faces in styles.values() {
            let Some(before) = faces.iter().find(|f| f.state == 0) else {
                continue;
            };
            if result.iter().any(|f| f.state == 0 && f.art == before.art) {
                continue;
            }
            group += 1;
            result.extend(
                faces
                    .iter()
                    .map(|f| VariantFace::new(f.art.clone(), group, f.state, f.resource)),
            );
        }
    }
    result
}
fn variant_face(ctx: &AtelierContext, card: &CardEntry, group: u32) -> Result<VariantFace> {
    variant_faces(ctx, card)
        .into_iter()
        .find(|f| f.variant == group && f.state == 0)
        .context("无效的异画分组")
}
pub fn variant_resource(ctx: &AtelierContext, card: &CardEntry, group: u32) -> Result<i64> {
    ensure!(group > 0, "无效的异画分组");
    variant_face(ctx, card, group)?.resource_id()
}
pub fn voice_pack(card: &CardEntry) -> String {
    voice::pack(&voice::name(card))
}
fn lookup(ctx: &AtelierContext, id: i64) -> Result<&CardEntry> {
    ctx.cards.iter().find(|c| c.id == id).context("未找到卡牌")
}
fn downloaded(ctx: &AtelierContext, name: &str) -> bool {
    ctx.assets.get(name).is_some_and(|a| a.path.is_file())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "layer", rename_all = "lowercase")]
pub enum SlotKind {
    Face,
    Layer(LayerRole),
    Header,
    Crest,
    Faith,
    Voice,
}
#[derive(Debug, Serialize)]
pub struct SlotDescriptor {
    #[serde(flatten)]
    pub kind: SlotKind,
    pub label: String,
    pub asset: String,
    pub art: String,
    pub variant: u32,
    pub state: u8,
    pub size: Option<(u32, u32)>,
    pub has_foil: bool,
    pub media_key: Option<MediaKey>,
    pub clip: Option<usize>,
}
pub fn describe_slots(ctx: &AtelierContext, card: &CardEntry) -> Result<Vec<SlotDescriptor>> {
    let mut slots = slot_index(ctx, card)?;
    for slot in slots.iter_mut().filter(|s| s.kind != SlotKind::Voice) {
        let bundle = texture_io::load_bundle(ctx, &slot.asset)?;
        let meta = texture_io::texture(ctx, &slot.asset, &bundle, false)?.meta;
        slot.size = Some((meta.width, meta.height));
    }
    Ok(slots)
}

// Identifying an edit or matching voice events doesn't require unpacking every face.
pub fn slot_index(ctx: &AtelierContext, card: &CardEntry) -> Result<Vec<SlotDescriptor>> {
    let mut slots = visual_slots(ctx, card)?;
    slots.extend(voice::slots(ctx, card)?);
    Ok(slots)
}

/// The editor's image slots are a stable prefix. Reading an image does not need
/// the voice package, which can be missing or require a full media scan.
pub fn visual_slots(ctx: &AtelierContext, card: &CardEntry) -> Result<Vec<SlotDescriptor>> {
    let faces = variant_faces(ctx, card);
    let mut slots = vec![];
    let mut add = |face: &VariantFace, kind: SlotKind, label: String, name: String| -> Result<()> {
        if !downloaded(ctx, &name) {
            return Ok(());
        }
        let has_foil = kind == SlotKind::Face
            && foil_name(ctx, &face.art).is_some_and(|n| downloaded(ctx, &n));
        slots.push(SlotDescriptor {
            kind,
            label,
            asset: name,
            art: face.art.clone(),
            variant: face.variant,
            state: face.state,
            size: None,
            has_foil,
            media_key: None,
            clip: None,
        });
        Ok(())
    };
    for face in &faces {
        if let Some(n) = face_asset(ctx, &face.art) {
            add(face, SlotKind::Face, face.label.clone(), n)?;
        }
        for (role, name) in layers(&ctx.assets, &face.art) {
            let title = match role {
                LayerRole::Back => "后景图层",
                LayerRole::Front => "前景图层（透明）",
            };
            add(
                face,
                SlotKind::Layer(role),
                format!("{} · {title}", face.label),
                name,
            )?;
        }
        add(
            face,
            SlotKind::Header,
            format!("{} · 预览横幅 / 记牌器小图", face.label),
            format!("{HEADER}{}", face.art),
        )?;
    }
    for (face, kind, title) in card_symbols(ctx, card, &faces) {
        let label = if kind == SlotKind::Faith {
            "信仰"
        } else {
            "纹章"
        };
        add(
            &face,
            kind,
            format!("{title} · {label}"),
            format!("{CREST}{}", face.art),
        )?;
    }
    Ok(slots)
}

// Both battle symbols are CRT textures. UI/Emblem contains profile pictures,
// even for many cards with no battle symbol at all.
fn card_symbols(
    ctx: &AtelierContext,
    card: &CardEntry,
    faces: &[VariantFace],
) -> Vec<(VariantFace, SlotKind, String)> {
    let mut kinds = BTreeMap::new();
    for row in &ctx.cards {
        let kind = match row.typ {
            5 | 6 => SlotKind::Crest,
            7 => SlotKind::Faith,
            _ => continue,
        };
        if !row.art.is_empty()
            && (row.art == card.art || card.links.iter().any(|(id, _)| *id == row.id))
        {
            kinds.insert(row.art.as_str(), (row.id, kind));
        }
    }
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for face in faces.iter().filter(|f| f.state == 0) {
        if let Some(&(_, kind)) = kinds
            .get(face.art.as_str())
            .or_else(|| kinds.get(card.art.as_str()))
        {
            if seen.insert(face.art.clone()) {
                let title = if face.variant == 0 {
                    "原画".into()
                } else {
                    format!("异画 {}", face.variant)
                };
                result.push((face.clone(), kind, title));
            }
        }
    }
    for (art, (id, kind)) in kinds {
        if seen.insert(art.to_owned()) {
            result.push((
                VariantFace::new(art.to_owned(), 0, 0, None),
                kind,
                format!("关联卡 {id}"),
            ));
        }
    }
    result
}

fn selected(ctx: &AtelierContext, card_id: i64, art: &str, hover: bool) -> Result<String> {
    let card = lookup(ctx, card_id)?;
    ensure!(
        variant_faces(ctx, card)
            .iter()
            .any(|f| f.art == art && (!hover || card.typ == 1 || f.state == 0)),
        "无效的卡图预览"
    );
    face_asset(ctx, art).context("未找到卡面")
}
/// The mask covers exactly the four-connected binary-alpha region at the centre.
fn field_mask(frame: &RgbaImage) -> RgbaImage {
    use std::collections::VecDeque;
    let (w, h) = frame.dimensions();
    let mut mask = RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 0]));
    if w == 0 || h == 0 {
        return mask;
    }
    let centre = (w / 2, h / 2);
    let opaque = frame[centre][3] > 8;
    let mut queue = VecDeque::from([centre]);
    mask[centre][3] = 255;
    while let Some((x, y)) = queue.pop_front() {
        for p in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if p.0 < w && p.1 < h && mask[p][3] == 0 && (frame[p][3] > 8) == opaque {
                mask[p][3] = 255;
                queue.push_back(p);
            }
        }
    }
    mask
}

pub fn load_field_frame(
    ctx: &AtelierContext,
    rarity: i64,
    state: usize,
) -> Result<(RgbaImage, RgbaImage)> {
    let rarity = match rarity {
        2 => "silver",
        3 => "gold",
        4 => "legend",
        _ => "bronze",
    };
    let prefix = ["", "evol_", "super_evol_"]
        .get(state)
        .context("无效的战场状态")?;
    let name = format!("Card/Frame/000/TexturesLow/frame2d_field_follower_{prefix}{rarity}");
    let bundle = texture_io::load_bundle(ctx, &name)?;
    for (_, cab) in crate::bundles::cabs(&bundle) {
        let file = atelier_unity::SerializedFile::parse(&cab.data)?;
        if let Some(&id) = crate::bundles::ids(&file, atelier_unity::ClassId::TEXTURE_2D).first() {
            let frame = texture_io::TextureRef::read(&bundle, id, file.read_tree(id)?)?.rgba()?;
            let mask = field_mask(&frame);
            return Ok((frame, mask));
        }
    }
    anyhow::bail!("缺少战场边框贴图 {name}")
}

#[test]
fn field_mask_stops_at_ring_and_diagonal_gap() {
    let mut frame = RgbaImage::from_fn(7, 7, |x, y| {
        let ring = x.abs_diff(3).max(y.abs_diff(3)) == 2 && (x, y) != (1, 1);
        image::Rgba([0, 0, 0, if ring { 9 } else { 8 }])
    });
    let mask = field_mask(&frame);
    for (x, y, p) in mask.enumerate_pixels() {
        let inside = x.abs_diff(3).max(y.abs_diff(3)) < 2;
        assert_eq!(p.0, [255, 255, 255, if inside { 255 } else { 0 }]);
    }
    frame[(3, 3)][3] = 255;
    assert_eq!(field_mask(&frame).pixels().filter(|p| p[3] > 0).count(), 1);
}

pub fn generate_card_header(
    ctx: &AtelierContext,
    card_id: i64,
    face_art: &str,
    replacement_png: &[u8],
) -> Result<Vec<u8>> {
    let name = selected(ctx, card_id, face_art, false)?;
    let original = texture_io::original_rgba(ctx, &name)?;
    let header = texture_io::original_rgba(ctx, &format!("{HEADER}{face_art}"))?;
    Ok(atelier_tex::header::make_header(
        &original,
        &header,
        &read_png(replacement_png)?,
    )?)
}
pub fn card_hover_preview_png(ctx: &AtelierContext, card_id: i64, art: &str) -> Result<Vec<u8>> {
    card_preview_png(ctx, card_id, art, false)
}

pub fn card_preview_png(
    ctx: &AtelierContext,
    card_id: i64,
    art: &str,
    large: bool,
) -> Result<Vec<u8>> {
    card_comparison_png(ctx, card_id, art, large, false)
}
pub fn card_comparison_png(
    ctx: &AtelierContext,
    card_id: i64,
    art: &str,
    large: bool,
    original: bool,
) -> Result<Vec<u8>> {
    let name = selected(ctx, card_id, art, true)?;
    let current = if original {
        texture_io::original_rgba(ctx, &name)?
    } else {
        texture_io::current_rgba(ctx, &name)?
    };
    let (width, height) = if large { (848, 1024) } else { (424, 512) };
    Ok(write_png(&resize_lanczos3(&current, width, height)?)?)
}
