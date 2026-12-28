use super::{downloaded, lookup, slot_index, variant_resource, voice, SlotKind, CREST, EMBLEM};
use crate::{
    card_layers,
    context::MASTER,
    master_edits,
    texture_io::{self, asset, leaf, original_path},
    transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::pck::{self, MediaKey};
use atelier_master::{
    battle_field::{self, Coordinates, FieldEdit, Target},
    catalog::{load_catalog, CardEntry},
    rename,
};
use atelier_tex::{read_png, resize_lanczos3, write_png};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

#[derive(Clone)]
pub struct ImageEdit {
    pub png: Vec<u8>,
    pub donor_asset: Option<String>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CropEdit {
    pub before: Coordinates,
    pub after: Coordinates,
    pub states: Option<Vec<usize>>,
    pub compatible: Option<Vec<Coordinates>>,
}
impl CropEdit {
    fn patch(&self, data: &[u8], target: Target) -> Result<Vec<u8>> {
        let mut edit = FieldEdit::new(self.before, self.after);
        if let Some(states) = &self.states {
            edit.states = states;
        }
        edit.compatible = self.compatible.as_deref();
        Ok(battle_field::patch_fields(data, target, &edit)?)
    }
}
#[derive(Clone)]
pub enum Rename {
    Set(String),
    Restore,
}
#[derive(Clone, Default)]
pub struct CardApplyRequest {
    pub foils: BTreeMap<String, crate::foil::FoilAction>,
    pub images: BTreeMap<String, ImageEdit>,
    pub voices: BTreeMap<MediaKey, Vec<u8>>,
    pub voice_variant: Option<u32>,
    pub style_voices: BTreeMap<u32, BTreeMap<MediaKey, Vec<u8>>>,
    pub field: Option<CropEdit>,
    pub variant_fields: BTreeMap<u32, CropEdit>,
    pub source_variant: Option<u32>,
    pub rename: Option<Rename>,
}
#[derive(Serialize)]
pub struct CardApplyReport {
    pub card_id: i64,
    pub name: String,
    pub assets: Vec<String>,
}

struct Batch<'a> {
    ctx: &'a AtelierContext,
    owner: String,
    tx: Transaction,
    staged: BTreeSet<String>,
}
impl Batch<'_> {
    fn stage(&mut self, name: &str, patch: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<()> {
        let path = &asset(self.ctx, name)?.path;
        let raw = self.tx.current(path)?;
        let output = patch(&raw)?;
        self.tx.put(path.clone(), output)?;
        if self.staged.insert(name.to_owned()) {
            ensure!(self.tx.original(path)? == raw, "资源已发生变化，请重试");
            let backup = self
                .ctx
                .settings
                .path
                .join(&self.owner)
                .join(path.file_name().context("资源文件名无效")?);
            self.tx.add_backup(backup, original_path(self.ctx, name)?);
        }
        Ok(())
    }
    fn image(&mut self, name: &str, edit: ImageEdit) -> Result<()> {
        let ctx = self.ctx;
        if let Some(art) = name.strip_prefix(CREST) {
            let target = format!("{EMBLEM}{art}");
            if downloaded(ctx, &target) {
                let image = read_png(&edit.png)?;
                let template = texture_io::original_rgba(ctx, &target)?;
                let resized = if image == texture_io::original_rgba(ctx, name)? {
                    template
                } else {
                    resize_lanczos3(&image, template.width(), template.height())?
                };
                self.stage(&target, |raw| {
                    texture_io::encode_texture_asset(
                        ctx,
                        &target,
                        raw,
                        &[(leaf(&target).into(), write_png(&resized)?)],
                        None,
                    )
                })?;
            }
        }
        for low in card_layers::low_materials(&ctx.assets, &ctx.deps, name) {
            if downloaded(ctx, &low) {
                self.stage(&low, |raw| {
                    card_layers::encode_low_layer(ctx, &low, raw, &edit.png, leaf(name))
                })?;
            }
        }
        self.stage(name, |raw| {
            texture_io::encode_texture_asset(
                ctx,
                name,
                raw,
                &[(leaf(name).into(), edit.png)],
                edit.donor_asset.as_deref(),
            )
        })
    }
    fn master(&mut self, card: &CardEntry, req: &CardApplyRequest) -> Result<Vec<CardEntry>> {
        let ctx = self.ctx;
        let has_fields = req.field.is_some() || !req.variant_fields.is_empty();
        ensure!(!has_fields || card.typ == 1, "只有随从可以编辑战场取景");
        self.stage(MASTER, |raw| {
            let mut data = raw.to_vec();
            if let Some(change) = &req.rename {
                let base = fs::read(original_path(ctx, MASTER)?)?;
                let original = rename::card_name(&base, card.id)?;
                let name = match change {
                    Rename::Set(text) => text,
                    Rename::Restore => &original,
                };
                data = rename::rename_card(&data, card.id, name, Some(&original))?;
                if card.id == 10734120 {
                    let summon = match change {
                        Rename::Set(text) => text.clone(),
                        Rename::Restore => rename::summon_name(&base)?,
                    };
                    data = rename::rename_summon(&data, &summon)?;
                }
            }
            if let Some(edit) = &req.field {
                data = edit.patch(&data, Target::Card(card.id))?;
            }
            for (&group, edit) in &req.variant_fields {
                data = edit.patch(&data, Target::Resource(variant_resource(ctx, card, group)?))?;
            }
            Ok(data)
        })?;
        let owners = BTreeSet::from([self.owner.clone()]);
        if let Some(group) = req.source_variant {
            master_edits::stage_edits_with_sources(
                ctx,
                &mut self.tx,
                &owners,
                &BTreeMap::from([(self.owner.clone(), group)]),
            )?;
        } else {
            master_edits::stage_edits(ctx, &mut self.tx, &owners)?;
        }
        Ok(load_catalog(&self.tx.current(ctx.master_path()?)?)?)
    }
}

pub fn apply_card_edits(
    ctx: &mut AtelierContext,
    card_id: i64,
    request: CardApplyRequest,
) -> Result<CardApplyReport> {
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let (mut tx, report, updated) =
        stage_card_edits(ctx, card_id, request, Transaction::new(scratch.path()))?;
    crate::packs::library::capture_before(ctx, &mut tx, &card_id.to_string(), false)?;
    tx.commit_game(ctx, |_| {})?;
    if let Some(cards) = updated {
        ctx.cards = cards;
    }
    Ok(report)
}

pub(crate) fn stage_card_edits(
    ctx: &AtelierContext,
    card_id: i64,
    mut request: CardApplyRequest,
    tx: Transaction,
) -> Result<(Transaction, CardApplyReport, Option<Vec<CardEntry>>)> {
    let card = lookup(ctx, card_id)?;
    let mut batch = Batch {
        ctx,
        owner: card_id.to_string(),
        tx,
        staged: BTreeSet::new(),
    };
    if !request.images.is_empty() || request.voice_variant.is_some() {
        let slots = slot_index(ctx, card)?;
        if let Some(group) = request.voice_variant {
            for (slot, wem) in voice::load_for_slots(ctx, card, group, &slots)?.audio {
                let key = slots[slot].media_key.context("语音槽无效")?;
                request.voices.entry(key).or_insert(wem);
            }
        }
        for (name, edit) in std::mem::take(&mut request.images) {
            ensure!(
                slots
                    .iter()
                    .any(|s| s.asset == name && s.kind != SlotKind::Voice),
                "无效的卡图槽位 {name}"
            );
            batch.image(&name, edit)?;
        }
    }
    for (art, action) in &request.foils {
        ensure!(
            super::variant_faces(ctx, card)
                .iter()
                .any(|f| &f.art == art),
            "无效的闪卡卡面"
        );
        let name = super::foil_name(ctx, art).context("闪卡编号无效")?;
        batch.stage(&name, |_| {
            crate::foil::build_foil_replacement(ctx, art, action)
        })?;
    }
    if !batch.staged.is_empty() {
        batch
            .staged
            .extend(crate::foil::sync_card_faces(ctx, &mut batch.tx, card)?);
    }
    if !request.voices.is_empty() {
        let name = voice::pack(&voice::name(card));
        batch.stage(&name, |raw| Ok(pck::replace_media(raw, &request.voices)?))?;
    }
    if !request.style_voices.is_empty() {
        let banks = voice::voice_banks(ctx, card);
        for (group, clips) in &request.style_voices {
            let path = banks.get(group).context("该异画没有独立语音包")?;
            ensure!(
                *group > 0 && !banks.range(..*group).any(|(_, p)| p == path),
                "共用语音包不能作为异画单独写入"
            );
            batch.stage(path, |raw| Ok(pck::replace_media(raw, clips)?))?;
        }
    }
    let updated = if request.rename.is_some()
        || request.field.is_some()
        || !request.variant_fields.is_empty()
    {
        Some(batch.master(card, &request)?)
    } else {
        None
    };
    ensure!(!batch.staged.is_empty(), "没有待写入的修改");
    let name = updated
        .as_deref()
        .unwrap_or(&ctx.cards)
        .iter()
        .find(|c| c.id == card_id)
        .context("主表中缺少卡牌")?
        .name
        .clone();
    let assets = batch.staged.into_iter().collect();
    Ok((
        batch.tx,
        CardApplyReport {
            card_id,
            name,
            assets,
        },
        updated,
    ))
}
pub fn rename_card_and_commit(
    ctx: &mut AtelierContext,
    card_id: i64,
    new_name: &str,
    restore: bool,
) -> Result<String> {
    let rename = if restore {
        Rename::Restore
    } else {
        Rename::Set(new_name.into())
    };
    Ok(apply_card_edits(
        ctx,
        card_id,
        CardApplyRequest {
            rename: Some(rename),
            ..Default::default()
        },
    )?
    .name)
}
