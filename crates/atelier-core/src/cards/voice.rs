use super::{downloaded, slot_index, variant_face, SlotDescriptor, SlotKind};
use crate::{
    texture_io::{asset, original_path},
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::{
    codec::{apply_wav_gain, ExternalTools},
    pck,
};
use atelier_master::{
    catalog::{voice_label, CardEntry},
    master_memory::MasterMemory,
    schema::CardResourceMaster as R,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

pub(crate) struct VoiceResource {
    voice: String,
    events: BTreeMap<String, &'static str>,
}
pub(super) fn resources(master: &MasterMemory<'_>) -> Result<BTreeMap<i64, VoiceResource>> {
    let mut result = BTreeMap::new();
    for row in master.table(R::TABLE)? {
        let id = row[R::ID].as_i64().context("无效的资源编号")?;
        let voice = row[R::VOICE].as_str().unwrap_or_default().to_owned();
        let mut events = BTreeMap::new();
        for (index, title) in [
            (R::PLAY, "出牌时"),
            (R::ATTACK, "攻击时"),
            (R::EVO_ATTACK, "进化后攻击时"),
            (R::EVOLVE, "进化时"),
            (R::DESTROY, "被破坏时"),
            (R::EVO_DESTROY, "进化后被破坏时"),
            (R::TOKEN_DESTROY, "衍生卡被破坏时"),
            (R::SKILL, "技能发动时"),
            (R::EVO_SKILL, "进化后技能发动时"),
            (R::ACTION, "行动时"),
        ] {
            for name in row[index]
                .as_str()
                .unwrap_or_default()
                .split(',')
                .filter(|s| !s.is_empty())
            {
                events.insert(name.to_owned(), title);
            }
        }
        result.insert(id, VoiceResource { voice, events });
    }
    Ok(result)
}
pub(super) fn name(card: &CardEntry) -> String {
    if card.voice.is_empty() {
        format!("dx_{}", card.id)
    } else {
        card.voice.clone()
    }
}
pub(super) fn pack(voice: &str) -> String {
    format!("sound/Windows/d/Japanese(JP)/{voice}.pck")
}
fn resource<'a>(ctx: &'a AtelierContext, card: &CardEntry) -> Option<&'a VoiceResource> {
    ctx.voice_resources.get(ctx.card_resources.get(&card.id)?)
}
pub(super) fn slots(ctx: &AtelierContext, card: &CardEntry) -> Result<Vec<SlotDescriptor>> {
    bank_slots(ctx, 0, &card.art, &name(card), resource(ctx, card))
}

// Only map packs explicitly bound to this card's styles. Never use an
// alternate donor fallback as an editable destination.
pub fn voice_banks(ctx: &AtelierContext, card: &CardEntry) -> BTreeMap<u32, String> {
    let resolve = |voice: &str| {
        let path = pack(voice);
        if !downloaded(ctx, &path) && !voice.is_empty() && voice.bytes().all(|b| b.is_ascii_digit())
        {
            let prefixed = pack(&format!("dx_{voice}"));
            if downloaded(ctx, &prefixed) {
                return prefixed;
            }
        }
        path
    };
    let mut banks = BTreeMap::from([(0, resolve(&name(card)))]);
    for face in super::variant_faces(ctx, card)
        .into_iter()
        .filter(|f| f.state == 0 && f.variant > 0)
    {
        let Some(row) = face
            .resource_id()
            .ok()
            .and_then(|rid| ctx.voice_resources.get(&rid))
        else {
            continue;
        };
        if row.voice.is_empty() {
            continue;
        }
        let path = resolve(&row.voice);
        if downloaded(ctx, &path) {
            banks.insert(face.variant, path);
        }
    }
    banks
}

pub fn append_style_voices(
    ctx: &AtelierContext,
    card: &CardEntry,
    slots: &mut Vec<SlotDescriptor>,
) {
    let mut seen = BTreeSet::new();
    for (group, path) in voice_banks(ctx, card) {
        if !seen.insert(path) || group == 0 {
            continue;
        }
        let Ok(face) = variant_face(ctx, card, group) else {
            continue;
        };
        let Some(row) = face
            .resource_id()
            .ok()
            .and_then(|id| ctx.voice_resources.get(&id))
        else {
            continue;
        };
        if let Ok(extra) = bank_slots(ctx, group, &face.art, &row.voice, Some(row)) {
            slots.extend(extra);
        }
    }
}

fn bank_slots(
    ctx: &AtelierContext,
    variant: u32,
    art: &str,
    voice: &str,
    source: Option<&VoiceResource>,
) -> Result<Vec<SlotDescriptor>> {
    let asset = pack(voice);
    if !downloaded(ctx, &asset) {
        return Ok(vec![]);
    }
    let data = fs::read(original_path(ctx, &asset)?)?;
    let names = ctx
        .cards
        .iter()
        .map(|c| (c.id.to_string(), c.name.clone()))
        .collect();
    let events = source
        .into_iter()
        .flat_map(|r| &r.events)
        .map(|(event, title)| (event.clone(), voice_label(event, voice, title, &names)))
        .collect();
    let labels = pck::labels(&data, &events);
    let media = pck::ordered_media(&data)?;
    ensure!(!media.is_empty(), "无法读取语音包的媒体索引");
    media
        .into_iter()
        .enumerate()
        .map(|(i, (key, bytes))| {
            let clip = i + 1;
            pck::validate_wem(&bytes)?;
            let action = labels.get(&clip.to_string()).map_or("语音", String::as_str);
            Ok(SlotDescriptor {
                kind: SlotKind::Voice,
                label: format!("{action} · {clip:03}"),
                asset: asset.clone(),
                art: art.to_owned(),
                variant,
                state: 0,
                size: None,
                has_foil: false,
                media_key: Some(key),
                clip: Some(clip),
            })
        })
        .collect()
}
#[derive(Debug, Serialize)]
pub struct VariantVoicePlan {
    pub voice: String,
    pub variant: String,
    pub slots: Vec<VoiceMatch>,
}
#[derive(Debug, Serialize)]
pub struct VoiceMatch {
    pub slot: usize,
    pub media: usize,
    pub label: String,
}
/// Decode once for preview. Slider changes can reuse this WAV with `apply_wav_gain`.
pub fn preview_wem_gain(tools: &ExternalTools, wem: &[u8], gain: f32) -> Result<Vec<u8>> {
    Ok(apply_wav_gain(&tools.decode_wem_to_wav(wem)?, gain)?)
}

pub fn apply_wem_gain(tools: &ExternalTools, wem: &[u8], gain: f32) -> Result<Vec<u8>> {
    Ok(tools.convert_wav_to_wem(&preview_wem_gain(tools, wem, gain)?, wem)?)
}

/// WEM bytes keyed by the zero-based destination editor slot, ready for audition.
pub struct LoadedVariantVoicePlan {
    pub plan: VariantVoicePlan,
    pub audio: BTreeMap<usize, Vec<u8>>,
}

pub fn load_variant_voice_plan(
    ctx: &AtelierContext,
    card: &CardEntry,
    group: u32,
) -> Result<LoadedVariantVoicePlan> {
    load_for_slots(ctx, card, group, &slot_index(ctx, card)?)
}

pub(super) fn load_for_slots(
    ctx: &AtelierContext,
    card: &CardEntry,
    group: u32,
    slots: &[SlotDescriptor],
) -> Result<LoadedVariantVoicePlan> {
    let (plan, data) = plan_for_slots(ctx, card, group, slots)?;
    ensure!(!plan.slots.is_empty(), "这组异画没有对应的语音");
    let clips = pck::clip_media(&data);
    let mut audio = BTreeMap::new();
    for row in &plan.slots {
        let wem = clips.get(&row.media).context("异画语音读取失败")?;
        pck::validate_wem(wem)?;
        audio.insert(row.slot, wem.clone());
    }
    Ok(LoadedVariantVoicePlan { plan, audio })
}

fn resolve(data: &[u8], voice: &str, suffixes: &BTreeSet<&str>) -> Result<BTreeMap<String, usize>> {
    let prefix = format!("Play_{voice}_");
    let events: Vec<_> = suffixes.iter().map(|s| format!("{prefix}{s}")).collect();
    let names: Vec<_> = events.iter().map(String::as_str).collect();
    pck::event_media(data, &names)
        .into_iter()
        .map(|(event, n)| Ok((event[prefix.len()..].to_owned(), n.parse()?)))
        .collect()
}
fn clip_for(map: &BTreeMap<String, usize>, suffix: &str) -> Option<usize> {
    let head = suffix.split('_').next()?;
    let fallback = match head {
        "1" | "7" | "8" | "9" | "11" => "1",
        _ => head,
    };
    map.get(suffix).or_else(|| map.get(fallback)).copied()
}
pub fn variant_voice_plan(
    ctx: &AtelierContext,
    card: &CardEntry,
    group: u32,
) -> Result<VariantVoicePlan> {
    Ok(plan_for_slots(ctx, card, group, &slot_index(ctx, card)?)?.0)
}
fn plan_for_slots(
    ctx: &AtelierContext,
    card: &CardEntry,
    group: u32,
    slots: &[SlotDescriptor],
) -> Result<(VariantVoicePlan, Vec<u8>)> {
    ensure!(group > 0, "无效的异画分组");
    let face = variant_face(ctx, card, group)?;
    let voice = name(card);
    let variant = ctx
        .voice_resources
        .get(&face.resource_id()?)
        .map(|r| r.voice.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("dx_{}", face.art));
    ensure!(
        downloaded(ctx, &pack(&variant)),
        "这组异画没有独立语音，只能替换卡图与横幅"
    );
    ensure!(
        downloaded(ctx, &pack(&voice)),
        "这张卡在游戏里没有语音包，只能替换卡图与横幅"
    );
    let prefix = format!("Play_{voice}_");
    let suffixes = resource(ctx, card)
        .context("缺少该卡牌的资源数据")?
        .events
        .keys()
        .filter_map(|e| e.strip_prefix(&prefix))
        .collect();
    let mut by_clip = BTreeMap::new();
    for (suffix, clip) in resolve(
        &fs::read(&asset(ctx, &pack(&voice))?.path)?,
        &voice,
        &suffixes,
    )? {
        by_clip.entry(clip).or_insert(suffix);
    }
    let data = fs::read(&asset(ctx, &pack(&variant))?.path)?;
    let other = resolve(&data, &variant, &suffixes)?;
    let slots = slots
        .iter()
        .enumerate()
        .filter_map(|(slot, s)| {
            let suffix = by_clip.get(&s.clip?)?;
            Some(VoiceMatch {
                slot,
                media: clip_for(&other, suffix)?,
                label: s.label.clone(),
            })
        })
        .collect();
    Ok((
        VariantVoicePlan {
            voice,
            variant,
            slots,
        },
        data,
    ))
}

#[test]
fn event_fallbacks() {
    let map = BTreeMap::from([("1".into(), 1), ("7_2".into(), 2), ("3".into(), 3)]);
    assert_eq!(clip_for(&map, "7_2"), Some(2));
    for prefix in [1, 7, 8, 9, 11] {
        assert_eq!(clip_for(&map, &format!("{prefix}_99")), Some(1));
    }
    assert_eq!(clip_for(&map, "3_sp"), Some(3));
    assert_eq!(clip_for(&map, "5"), None);
}
