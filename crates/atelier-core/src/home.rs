//! Home illustrations, spoken lines and shared master subtitles.
pub(crate) mod bundle;
pub(crate) mod previews;
pub mod recovery;
use crate::{
    backup::owner_backup,
    bundles::put_asset,
    context::MASTER,
    master_edits,
    texture_io::{asset, crypt, original_path},
    transaction::{fingerprint, Transaction},
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::pck;
use atelier_master::{
    master_memory::MasterMemory,
    schema::{HomeIllustrationMaster, MasterTextLabel},
};
pub use bundle::{
    build_home_replacement, embed_home_dependencies, home_cover_png, home_preview_png,
    installed_home_donor, original_home_cover_png, retarget_home_bundle, validate_home_bundle,
};
use serde::Serialize;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

#[derive(Debug, Serialize)]
pub struct HomeEntry {
    pub id: u32,
    pub name: String,
    pub available: bool,
    pub has_voice: bool,
    pub modified: bool,
}
pub(crate) fn resource(id: u32) -> String {
    format!("Prefabs/UI/HomeIllustration/hi_{id}")
}
pub(crate) fn resources(ctx: &AtelierContext, id: u32) -> BTreeMap<String, String> {
    let prefix = "sound/Windows/d/";
    let suffix = format!("/dx_home_{id}.pck");
    ctx.assets
        .range(prefix.to_owned()..)
        .map_while(|(n, _)| Some((n, n.strip_prefix(prefix)?)))
        .filter_map(|(n, s)| {
            let lang = s.strip_suffix(&suffix)?;
            (!lang.is_empty() && !lang.contains('/')).then(|| (lang.to_owned(), n.clone()))
        })
        .collect()
}
pub fn list_home_entries(ctx: &AtelierContext) -> Result<Vec<HomeEntry>> {
    if ctx.persistent.is_none() {
        return Ok(vec![]);
    }
    let raw = fs::read(ctx.master_path()?)?;
    let master = MasterMemory::parse(&raw)?;
    let mut labels: BTreeMap<_, _> = MasterTextLabel::read(&master)?
        .into_iter()
        .map(|r| (r.key, r.text))
        .collect();
    let mut result = vec![];
    let state = master_edits::read_state(ctx)?;
    for row in HomeIllustrationMaster::read(&master)? {
        let id = row.id.try_into()?;
        let res = resource(id);
        let Some(a) = ctx.assets.get(&res) else {
            continue;
        };
        let available = a.path.is_file();
        let old = original_path(ctx, &res)?;
        let modified = (available && old != a.path && fingerprint(&old)? != fingerprint(&a.path)?)
            || recovery::has_record(ctx, id)?
            || recovery::tracked_text(&state, id).is_some()
            || recovery::voice_changed(ctx, id)?;
        let has_voice = resources(ctx, id)
            .values()
            .any(|n| ctx.assets[n].path.is_file());
        let name = labels
            .remove(&format!("HomeIllustrationName_{id}"))
            .unwrap_or_else(|| format!("主界面 {id}"));
        result.push(HomeEntry {
            id,
            name,
            available,
            has_voice,
            modified,
        });
    }
    Ok(result)
}
type Lines = BTreeMap<String, String>;
pub fn home_text_values(data: &[u8], id: u32) -> Result<Lines> {
    master_edits::home_values(data, id.into())
}
pub fn apply_home_text(data: &[u8], id: u32, changes: &Lines) -> Result<Vec<u8>> {
    master_edits::patch_home(data, id.into(), changes)
}
pub fn prepare_home_text_patch(
    ctx: &AtelierContext,
    id: u32,
    donor: Option<u32>,
    restore: bool,
) -> Result<Option<Vec<u8>>> {
    let path = ctx.master_path()?;
    let current = fs::read(path)?;
    if restore {
        return restore_text(ctx, id, &current);
    }
    let changes = {
        let mut source = match donor {
            Some(d) => home_text_values(&fs::read(original_path(ctx, MASTER)?)?, d)?,
            None => Lines::new(),
        };
        home_text_values(&current, id)?
            .into_keys()
            .map(|key| {
                let value = source.remove(&key).unwrap_or_default();
                (key, value)
            })
            .collect()
    };
    let updated = apply_home_text(&current, id, &changes)?;
    Ok((current != updated).then_some(updated))
}
fn restore_text(ctx: &AtelierContext, id: u32, current: &[u8]) -> Result<Option<Vec<u8>>> {
    let state = master_edits::read_state(ctx)?;
    let changes = if let Some(entry) = recovery::tracked_text(&state, id) {
        let before: Lines = serde_json::from_value(entry.before.clone())?;
        let after: Lines = serde_json::from_value(entry.after.clone())?;
        let actual = home_text_values(current, id)?;
        // Leave newly translated or unrelated lines intact.
        before
            .into_iter()
            .filter(|(k, _)| actual.contains_key(k) && actual.get(k) == after.get(k))
            .collect()
    } else {
        let Some(backup) = owner_backup(ctx, &format!("主界面-{id}"), ctx.master_path()?) else {
            return Ok(None);
        };
        home_text_values(
            &fs::read(master_edits::baseline_path(ctx)?.unwrap_or(backup))?,
            id,
        )?
    };
    let updated = apply_home_text(current, id, &changes)?;
    Ok((updated != current).then_some(updated))
}

pub(crate) fn prepare_restore(ctx: &AtelierContext, tx: &mut Transaction, id: u32) -> Result<bool> {
    let owner = format!("主界面-{id}");
    let name = resource(id);
    let path = &asset(ctx, &name)?.path;
    let original = recovery::current_original(ctx, id)?;
    if original != *path && fingerprint(&original)? != fingerprint(path)? {
        tx.put(path.clone(), fs::read(original)?)?;
    }
    recovery::restore_previews(ctx, tx, id)?;
    recovery::restore_voices(ctx, tx, id)?;
    let master = ctx.master_path()?;
    let active = recovery::tracked_text(&master_edits::read_state(ctx)?, id).is_some();
    let patch = restore_text(ctx, id, &tx.current(master)?)?;
    let text = active || patch.is_some();
    if let Some(bytes) = patch {
        put_asset(ctx, tx, &owner, MASTER, bytes)?;
    }
    recovery::clear(ctx, tx, id)?;
    Ok(text)
}
pub(crate) fn event_slots(
    data: &[u8],
    id: u32,
) -> Result<BTreeMap<usize, (pck::MediaKey, Vec<u8>)>> {
    let slots = pck::ordered_media(data)?;
    let names: Vec<_> = (1..=32).map(|i| format!("Play_dx_home_{id}_{i}")).collect();
    let events = pck::event_media(data, &names.iter().map(String::as_str).collect::<Vec<_>>());
    let mut mapped = BTreeMap::new();
    for (i, n) in names.iter().enumerate() {
        if let Some(value) = events.get(n) {
            let index = value
                .parse::<usize>()?
                .checked_sub(1)
                .context("语音编号无效")?;
            mapped.insert(i, slots.get(index).context("语音索引越界")?.clone());
        }
    }
    Ok(mapped)
}
pub struct HomeCommit {
    pub writes: usize,
    pub voice_clips: usize,
    pub subtitles_updated: bool,
}

fn commit(ctx: &AtelierContext, id: u32, donor: Option<u32>) -> Result<HomeCommit> {
    let _guard = ctx.operation_lock.lock().unwrap_or_else(|e| e.into_inner());
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    let (voice_clips, subtitles_updated) = prepare_replacement(ctx, &mut tx, id, donor)?;
    if subtitles_updated {
        let owners = BTreeSet::from([format!("主界面-{id}")]);
        if donor.is_none() {
            master_edits::stage_home_removal(ctx, &mut tx, &owners)?;
        } else {
            master_edits::stage_edits(ctx, &mut tx, &owners)?;
        }
    }
    Ok(HomeCommit {
        writes: tx.commit(|_| {})?,
        voice_clips,
        subtitles_updated,
    })
}

pub(crate) fn prepare_replacement(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    id: u32,
    donor: Option<u32>,
) -> Result<(usize, bool)> {
    ensure!(donor != Some(id), "不能使用目标自身作为来源");
    let Some(d) = donor else {
        return Ok((0, prepare_restore(ctx, tx, id)?));
    };
    let mut voice_clips = 0;
    let owner = format!("主界面-{id}");
    let name = resource(id);
    let payload = crypt(ctx, &name, &build_home_replacement(ctx, id, d)?)?;
    put_asset(ctx, tx, &owner, &name, payload)?;
    let sources = resources(ctx, d);
    for (lang, name) in resources(ctx, id) {
        let path = &asset(ctx, &name)?.path;
        let old = original_path(ctx, &name)?;
        let Some(src) = sources.get(&lang).filter(|n| ctx.assets[*n].path.is_file()) else {
            if &old != path && path.is_file() {
                put_asset(ctx, tx, &owner, &name, fs::read(old)?)?;
            }
            continue;
        };
        let base = fs::read(old)?;
        let source = fs::read(original_path(ctx, src)?)?;
        let mut audio = event_slots(&source, d)?;
        let mut changes = BTreeMap::new();
        for (i, (key, _)) in event_slots(&base, id)? {
            if let Some((_, clip)) = audio.remove(&i) {
                changes.insert(key, clip);
            }
        }
        ensure!(!changes.is_empty(), "主界面语音事件格式不兼容 {lang}");
        voice_clips += changes.len();
        put_asset(ctx, tx, &owner, &name, pck::replace_media(&base, &changes)?)?;
    }
    let patch = {
        let cur = tx.current(ctx.master_path()?)?;
        let source = fs::read(original_path(ctx, MASTER)?)?;
        let values = home_text_values(&source, d)?;
        let changes = home_text_values(&cur, id)?
            .into_keys()
            .map(|key| {
                let value = values.get(&key).cloned().unwrap_or_default();
                (key, value)
            })
            .collect();
        let updated = apply_home_text(&cur, id, &changes)?;
        (updated != cur).then_some(updated)
    };
    let subtitles_updated = patch.is_some();
    if let Some(data) = patch {
        put_asset(ctx, tx, &owner, MASTER, data)?;
    }
    recovery::stage(ctx, tx, id, donor)?;
    Ok((voice_clips, subtitles_updated))
}
pub fn commit_home_replacement_report(
    ctx: &AtelierContext,
    target: u32,
    donor: u32,
) -> Result<HomeCommit> {
    commit(ctx, target, Some(donor))
}
pub fn commit_home_replacement(
    ctx: &AtelierContext,
    target_id: u32,
    donor_id: u32,
) -> Result<usize> {
    Ok(commit_home_replacement_report(ctx, target_id, donor_id)?.writes)
}
pub fn restore_home(ctx: &AtelierContext, target_id: u32) -> Result<usize> {
    Ok(commit(ctx, target_id, None)?.writes)
}

pub(crate) fn home_source_path(ctx: &AtelierContext, id: u32) -> std::path::PathBuf {
    ctx.data_dir.join("home-source").join(format!("{id}.json"))
}

pub(crate) fn saved_home_source(ctx: &AtelierContext, id: u32) -> Result<Option<u32>> {
    let file = home_source_path(ctx, id);
    if !file.is_file() {
        return Ok(None);
    }
    let recipe: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
    let hash = hex::encode(fingerprint(&asset(ctx, &resource(id))?.path)?);
    Ok(if recipe["sha256"] == hash {
        recipe["source"]
            .as_u64()
            .and_then(|source| u32::try_from(source).ok())
    } else {
        None
    })
}
