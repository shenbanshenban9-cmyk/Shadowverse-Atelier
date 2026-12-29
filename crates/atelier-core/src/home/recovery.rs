//! A home is one logical edit, even though the client stores its art, speech
//! and subtitles in different files. Never publish a generation's encrypted
//! backup under the filename of a different generation.
use super::{event_slots, previews, resource, resources, validate_home_bundle};
use crate::{
    backup::{owner_backup, reject_links},
    bundles::put_asset,
    master_edits::{self, EditKind, MasterEditsState},
    texture_io::{asset, crypt, original_path},
    transaction::{fingerprint, Transaction},
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::pck;
use atelier_master::{master_memory::MasterMemory, schema::MasterTextLabel};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Voice {
    applied: String,
    original: String,
    // Click numbers survive a bank rebuild even if the media keys change.
    clips: BTreeMap<usize, String>,
}
#[derive(Serialize, Deserialize)]
struct Edit {
    name: String,
    filename: String,
    seed: i64,
    source: Option<u32>,
    applied: String,
    plain: String,
    voices: BTreeMap<String, Voice>,
    #[serde(default)]
    previews: Option<previews::Stamps>,
}

pub(super) fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn path(ctx: &AtelierContext, id: u32) -> Result<PathBuf> {
    let file = master_edits::directory(ctx)?
        .join("homes")
        .join(format!("{id}.json"));
    reject_links(&file)?;
    Ok(file)
}
fn load(ctx: &AtelierContext, id: u32) -> Result<Option<Edit>> {
    let file = path(ctx, id)?;
    if !file.try_exists()? {
        return Ok(None);
    }
    let record: Option<Edit> = serde_json::from_slice(&fs::read(file)?)
        .with_context(|| format!("主界面 {id} 修改记录损坏，请导入原模组 ZIP"))?;
    if let Some(v) = &record {
        ensure!(
            v.name == resource(id) && v.source != Some(id),
            "主界面 {id} 修改记录与目标不符"
        );
    }
    Ok(record)
}
pub(crate) fn has_record(ctx: &AtelierContext, id: u32) -> Result<bool> {
    Ok(path(ctx, id)?.metadata().is_ok_and(|m| m.len() > 4))
}
fn filename(file: &Path) -> Result<&str> {
    file.file_name()
        .and_then(|f| f.to_str())
        .context("主界面资源文件名无效")
}

// The client's 26-character name is the Base32 content ID of the stored
// illustration. This is a file identity check, not a signature check.
pub(crate) fn matches_file(file: &Path, expected: &str) -> Result<bool> {
    if expected.len() != 26 || !file.is_file() {
        return Ok(false);
    }
    let mut hash = md5::Md5::new();
    std::io::copy(&mut fs::File::open(file)?, &mut hash)?;
    Ok(data_encoding::BASE32_NOPAD.encode(&hash.finalize()) == expected)
}

pub(crate) fn image_backup(ctx: &AtelierContext, id: u32) -> Result<Option<PathBuf>> {
    let owner = format!("主界面-{id}");
    let current = &asset(ctx, &resource(id))?.path;
    let expected = filename(current)?;
    if let Some(p) = owner_backup(ctx, &owner, current) {
        if matches_file(&p, expected)? {
            return Ok(Some(p));
        }
    }
    // A migrated or renamed copy can still be byte-identical. Old-generation
    // bundles, PCK files and master snapshots must never be used as the image.
    for root in ctx.backup_roots() {
        let dir = root.join(&owner);
        if !dir.is_dir() {
            continue;
        }
        reject_links(&dir)?;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() || entry.path().extension().is_some() {
                continue;
            }
            reject_links(&entry.path())?;
            if matches_file(&entry.path(), expected)? {
                return Ok(Some(entry.path()));
            }
        }
    }
    Ok(None)
}

pub(crate) fn current_original(ctx: &AtelierContext, id: u32) -> Result<PathBuf> {
    let current = &asset(ctx, &resource(id))?.path;
    ensure!(
        current.is_file(),
        "主界面 {id} 画面缺失，请在游戏中重新下载后再试"
    );
    if let Some(p) = image_backup(ctx, id)? {
        return Ok(p);
    }
    ensure!(matches_file(current,filename(current)?)?,
        "主界面 {id} 缺少当前版本的原始画面，无法确认现有文件。请先在游戏中修复资源或重新下载，未更改画面、语音和台词");
    Ok(current.clone())
}

pub(crate) fn backup_source(ctx: &AtelierContext, id: u32) -> Result<PathBuf> {
    let current = &asset(ctx, &resource(id))?.path;
    let p = current_original(ctx, id)?;
    let target = ctx
        .settings
        .path
        .join(format!("主界面-{id}"))
        .join(filename(current)?);
    reject_links(&target)?;
    ensure!(
        !target.exists() || target == p || matches_file(&target, filename(current)?)?,
        "主界面 {id} 当前版本的画面备份校验失败，请核对原件后重试"
    );
    Ok(p)
}

pub(crate) fn stage(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    id: u32,
    source: Option<u32>,
) -> Result<()> {
    stage_with_previews(ctx, tx, id, source, |_| false)
}

pub(crate) fn stage_with_previews(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    id: u32,
    source: Option<u32>,
    supplied: impl Fn(&str) -> bool,
) -> Result<()> {
    let name = resource(id);
    let a = asset(ctx, &name)?;
    let current = tx.current(&a.path)?;
    let original = current_original(ctx, id)?;
    if fs::read(&original)? == current {
        return clear(ctx, tx, id);
    }
    let plain = crypt(ctx, &name, &current)?;
    let (source, previews) = previews::stage(ctx, tx, id, source, &plain, supplied)
        .with_context(|| format!("生成主界面 {id} 的预览图"))?;
    let mut voices = BTreeMap::new();
    for (lang, n) in resources(ctx, id) {
        let p = &asset(ctx, &n)?.path;
        if !p.is_file() {
            continue;
        }
        let base = fs::read(original_path(ctx, &n)?)?;
        let sound = tx.current(p)?;
        if base == sound {
            continue;
        }
        let slots = event_slots(&base, id)?;
        let mut clips = BTreeMap::new();
        for (event, (_, data)) in event_slots(&sound, id)? {
            if slots.get(&event).is_some_and(|(_, old)| *old != data) {
                clips.insert(event, STANDARD.encode(data));
            }
        }
        if !clips.is_empty() {
            voices.insert(
                lang,
                Voice {
                    applied: sha(&sound),
                    original: sha(&base),
                    clips,
                },
            );
        }
    }
    let file = path(ctx, id)?;
    let binary = file.with_extension("bundle");
    reject_links(&binary)?;
    let edit = Edit {
        name,
        filename: filename(&a.path)?.to_owned(),
        seed: a.seed,
        source,
        applied: sha(&current),
        plain: sha(&plain),
        voices,
        previews: Some(previews),
    };
    tx.put(binary, plain)?;
    tx.put(file, serde_json::to_vec(&edit)?)?;
    // Continue to support older clients that use this preview hint. It is
    // deliberately never used as proof that an uninstalled mod is active.
    let hint = super::home_source_path(ctx, id);
    if source.is_some() || hint.exists() {
        tx.put(
            hint,
            serde_json::to_vec(&serde_json::json!({"source":source,"sha256":edit.applied}))?,
        )?;
    }
    Ok(())
}
pub(crate) fn clear(ctx: &AtelierContext, tx: &mut Transaction, id: u32) -> Result<()> {
    let file = path(ctx, id)?;
    let binary = file.with_extension("bundle");
    reject_links(&binary)?;
    // Tombstones are published and rolled back by the same transaction as
    // the game files. Inactive entries keep no copy of the previous artwork.
    if file.is_file() {
        tx.put(file, b"null".to_vec())?;
    }
    if binary.is_file() {
        tx.put(binary, vec![])?;
    }
    let hint = super::home_source_path(ctx, id);
    if hint.is_file() && super::saved_home_source(ctx, id).ok().flatten().is_some() {
        tx.put(hint, b"{}".to_vec())?;
    }
    Ok(())
}
pub(crate) fn tracked_text(
    state: &MasterEditsState,
    id: u32,
) -> Option<&master_edits::MasterEditEntry> {
    let owner = format!("主界面-{id}");
    state
        .entries
        .values()
        .find(|e| e.kind == EditKind::HomeText && e.owner == owner)
}
pub(crate) fn voice_changed(ctx: &AtelierContext, id: u32) -> Result<bool> {
    let owner = format!("主界面-{id}");
    for name in resources(ctx, id).values() {
        let file = &asset(ctx, name)?.path;
        if let Some(p) = owner_backup(ctx, &owner, file) {
            if file.is_file() && fingerprint(file)? != fingerprint(&p)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn restore_previews(ctx: &AtelierContext, tx: &mut Transaction, id: u32) -> Result<()> {
    let record = load(ctx, id)?;
    previews::check(
        ctx,
        id,
        record.as_ref().and_then(|e| e.previews.as_ref()),
        Some(tx),
    )
}

pub(crate) fn restore_voices(ctx: &AtelierContext, tx: &mut Transaction, id: u32) -> Result<()> {
    let owner = format!("主界面-{id}");
    let record = load(ctx, id)?;
    let voices = resources(ctx, id);
    if let Some(edit) = &record {
        for lang in edit.voices.keys() {
            ensure!(
                voices.contains_key(lang),
                "主界面 {id} 缺少 {lang} 语音资源，请先下载"
            );
        }
    }
    for (lang, n) in voices {
        let file = &asset(ctx, &n)?.path;
        let voice = record.as_ref().and_then(|edit| edit.voices.get(&lang));
        ensure!(
            voice.is_none() || file.is_file(),
            "主界面 {id} 缺少 {lang} 语音，请先下载"
        );
        if let Some(original) = owner_backup(ctx, &owner, file) {
            if file.is_file() && fingerprint(file)? != fingerprint(&original)? {
                if let Some(v) = voice {
                    ensure!(
                        hex::encode(fingerprint(file)?) == v.applied,
                        "主界面 {id} 的 {lang} 语音已有其他修改，未覆盖"
                    );
                    ensure!(
                        hex::encode(fingerprint(&original)?) == v.original,
                        "主界面 {id} 的 {lang} 语音原件校验失败"
                    );
                }
                tx.put(file.clone(), fs::read(original)?)?;
            }
        } else if let Some(v) = voice {
            ensure!(
                file.is_file() && hex::encode(fingerprint(file)?) == v.original,
                "主界面 {id} 缺少当前版本的 {lang} 语音原件，请先在游戏中修复资源"
            );
        }
    }
    Ok(())
}

// Cheap startup inspection. Only owners with evidence of an active edit are
// candidates; old backup folders and old preview hints alone are not evidence.
pub fn pending(ctx: &AtelierContext) -> Result<Vec<u32>> {
    if ctx.persistent.is_none() {
        return Ok(vec![]);
    }
    let state = master_edits::read_state(ctx)?;
    let mut ids = BTreeSet::new();
    for entry in state
        .entries
        .values()
        .filter(|e| e.kind == EditKind::HomeText)
    {
        if let Some(id) = entry
            .owner
            .strip_prefix("主界面-")
            .and_then(|s| s.parse::<u32>().ok())
        {
            ids.insert(id);
        }
    }
    // Older profiles can retain only the replaced click bank. Never infer a
    // donor from it alone, but do report it so a restore cannot skip the art.
    for root in ctx.backup_roots() {
        if !root.is_dir() || reject_links(&root).is_err() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.strip_prefix("主界面-"))
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            if ids.contains(&id) || !entry.file_type()?.is_dir() {
                continue;
            }
            if let Some(a) = ctx.assets.get(&resource(id)) {
                if owner_backup(ctx, &format!("主界面-{id}"), &a.path).is_none()
                    && voice_changed(ctx, id)?
                {
                    ids.insert(id);
                }
            }
        }
    }
    let dir = master_edits::directory(ctx)?.join("homes");
    reject_links(&dir)?;
    if dir.is_dir() {
        for e in fs::read_dir(&dir)? {
            let e = e?;
            if !e.file_type()?.is_file() || e.metadata()?.len() <= 4 {
                continue;
            }
            if let Some(n) = e
                .file_name()
                .to_str()
                .and_then(|s| s.strip_suffix(".json"))
                .and_then(|s| s.parse::<u32>().ok())
            {
                ids.insert(n);
            }
        }
    }
    let mut out = Vec::new();
    for id in ids {
        let Some(a) = ctx.assets.get(&resource(id)) else {
            if has_record(ctx, id)? {
                out.push(id);
            }
            continue;
        };
        let owner = format!("主界面-{id}");
        let missing = match load(ctx, id) {
            Ok(Some(edit)) => {
                let voices = resources(ctx, id);
                !a.path.is_file()
                    || filename(&a.path)? != edit.filename
                    || a.seed != edit.seed
                    || hex::encode(fingerprint(&a.path)?) != edit.applied
                    || previews::pending(ctx, id, edit.source, edit.previews.as_ref())
                    || edit.voices.iter().any(|(lang, v)| {
                        voices.get(lang).is_none_or(|n| {
                            fingerprint(&ctx.assets[n].path)
                                .map(hex::encode)
                                .ok()
                                .as_ref()
                                != Some(&v.applied)
                        })
                    })
            }
            Ok(None) => {
                !a.path.is_file()
                    || owner_backup(ctx, &owner, &a.path).is_none()
                    || matches_file(&a.path, filename(&a.path)?)?
            }
            Err(_) => true,
        };
        if missing {
            out.push(id);
        }
    }
    Ok(out)
}

pub(crate) fn ensure_exportable(
    ctx: &AtelierContext,
    keys: Option<&BTreeSet<String>>,
) -> Result<()> {
    if let Some(id) = pending(ctx)?
        .into_iter()
        .find(|id| keys.is_none_or(|keys| keys.contains(&format!("主界面-{id}"))))
    {
        anyhow::bail!("主界面 {id} 有尚未恢复的修改。请先在设置中恢复更新后的主界面，再导出或停用，以免遗漏画面或语音");
    }
    Ok(())
}

// v1.1.1 retained only the changed subtitle rows and the modified click
// bank. A matching name or one shared line is not enough to identify a donor.
fn legacy_source(
    ctx: &AtelierContext,
    state: &MasterEditsState,
    id: u32,
    raw: &[u8],
) -> Result<u32> {
    let reason = "旧版没有保存画面来源，无法唯一确认。请导入原模组 ZIP 或重新选择替换来源";
    let change = tracked_text(state, id).context(reason)?;
    let wanted: BTreeMap<String, String> = serde_json::from_value(change.after.clone())?;
    ensure!(wanted.values().any(|s| !s.trim().is_empty()), "{reason}");
    let mut lines = BTreeMap::<u32, BTreeMap<String, String>>::new();
    for row in MasterTextLabel::read(&MasterMemory::parse(raw)?)? {
        if let Some((owner, key)) = row
            .key
            .strip_prefix("HomeIllustMessageText_dx_home_")
            .and_then(|s| s.split_once('_'))
        {
            if let Ok(n) = owner.parse() {
                lines
                    .entry(n)
                    .or_default()
                    .insert(key.to_string(), row.text);
            }
        }
    }
    // Remove text overlays on other active targets before matching the source.
    for entry in state
        .entries
        .values()
        .filter(|e| e.kind == EditKind::HomeText)
    {
        if let Some(n) = entry
            .owner
            .strip_prefix("主界面-")
            .and_then(|s| s.parse::<u32>().ok())
        {
            if let Some(row) = lines.get_mut(&n) {
                let before: BTreeMap<String, String> =
                    serde_json::from_value(entry.before.clone())?;
                let after: BTreeMap<String, String> = serde_json::from_value(entry.after.clone())?;
                for (k, v) in before {
                    if row.get(&k) == after.get(&k) {
                        row.insert(k, v);
                    }
                }
            }
        }
    }
    let mut found = Vec::new();
    'candidate: for (candidate, row) in lines {
        if candidate == id
            || !ctx.assets.contains_key(&resource(candidate))
            || !wanted
                .iter()
                .all(|(k, v)| row.get(k).map_or("", String::as_str) == v)
        {
            continue;
        }
        let mut matched = false;
        let donors = resources(ctx, candidate);
        for (lang, n) in resources(ctx, id) {
            let file = &ctx.assets[&n].path;
            let Some(backup) = owner_backup(ctx, &format!("主界面-{id}"), file) else {
                continue;
            };
            if !file.is_file() || fingerprint(file)? == fingerprint(&backup)? {
                continue;
            }
            let Some(source) = donors.get(&lang) else {
                continue 'candidate;
            };
            let donor = event_slots(&fs::read(original_path(ctx, source)?)?, candidate)?;
            let base = event_slots(&fs::read(backup)?, id)?;
            for (k, (_, clip)) in event_slots(&fs::read(file)?, id)? {
                if base.get(&k).is_some_and(|(_, original)| *original != clip) {
                    if !donor.get(&k).is_some_and(|(_, src)| *src == clip) {
                        continue 'candidate;
                    }
                    matched = true;
                }
            }
        }
        if matched {
            found.push(candidate);
        }
    }
    ensure!(found.len() == 1, "{reason}");
    Ok(found[0])
}

pub(crate) struct Replay {
    id: u32,
    source: Option<u32>,
    changes: BTreeMap<String, Vec<u8>>,
}
impl Replay {
    pub(crate) fn stage(self, ctx: &AtelierContext, tx: &mut Transaction) -> Result<()> {
        let owner = format!("主界面-{}", self.id);
        for (name, data) in self.changes {
            put_asset(ctx, tx, &owner, &name, data)?;
        }
        stage(ctx, tx, self.id, self.source)
    }
}
pub(crate) fn prepare(
    ctx: &AtelierContext,
    id: u32,
    state: &MasterEditsState,
    master: &[u8],
) -> Result<Replay> {
    let name = resource(id);
    let current = &asset(ctx, &name)?.path;
    let original = current_original(ctx, id)?;
    let mut changes = BTreeMap::new();
    let current_sha = hex::encode(fingerprint(current)?);
    let reset = current == &original || current_sha == hex::encode(fingerprint(&original)?);
    let source = if let Some(edit) = load(ctx, id)? {
        previews::check(ctx, id, edit.previews.as_ref(), None)?;
        ensure!(
            reset || current_sha == edit.applied,
            "画面已有其他修改，未覆盖，请先核实当前模组"
        );
        if reset {
            let file = path(ctx, id)?.with_extension("bundle");
            reject_links(&file)?;
            let plain = fs::read(file).context("修改后的画面记录缺失，请重新导入原模组 ZIP")?;
            ensure!(
                sha(&plain) == edit.plain,
                "画面记录校验失败，请重新导入原模组 ZIP"
            );
            let verified = match validate_home_bundle(ctx, id, &plain) {
                Ok(()) => plain,
                Err(error) => {
                    if let Some(d) = edit.source {
                        super::build_home_replacement(ctx, id, d)
                            .context("旧画面与新版依赖不兼容，重新生成失败")?
                    } else {
                        return Err(error.context("旧画面与新版依赖不兼容"));
                    }
                }
            };
            changes.insert(name.clone(), crypt(ctx, &name, &verified)?);
        }
        let voices = resources(ctx, id);
        for (lang, voice) in edit.voices {
            let n = voices
                .get(&lang)
                .with_context(|| format!("{lang} 语音资源未下载"))?;
            let target = &ctx.assets[n].path;
            let current = fs::read(target).with_context(|| format!("{lang} 语音包未下载"))?;
            if sha(&current) == voice.applied {
                continue;
            }
            let base = original_path(ctx, n)?;
            ensure!(
                sha(&current) == voice.original || (base != *target && fs::read(base)? == current),
                "{lang} 语音包已变化，未覆盖，请重新选择替换来源"
            );
            let slots = event_slots(&current, id)?;
            let mut media = BTreeMap::new();
            for (event, clip) in voice.clips {
                let (key, _) = slots.get(&event).context("主界面点击语音事件已变化")?;
                media.insert(*key, STANDARD.decode(clip)?);
            }
            changes.insert(n.clone(), pck::replace_media(&current, &media)?);
        }
        edit.source
    } else {
        ensure!(reset, "画面已有其他修改，未覆盖");
        let donor = legacy_source(ctx, state, id, master)?;
        let plain = super::build_home_replacement(ctx, id, donor)?;
        changes.insert(name.clone(), crypt(ctx, &name, &plain)?);
        Some(donor)
    };
    Ok(Replay {
        id,
        source,
        changes,
    })
}
