//! Semantic master edits survive game updates, even when the asset hash is reused.
mod legacy;
mod semantic;
use crate::{
    backup::prior_backup,
    profiles::{python_path, ServerMode},
    transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_master::{catalog::load_catalog, rename::token_name_peers};
pub(crate) use semantic::{differences, Differences};
pub use semantic::{home_values, patch_home};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EditKind {
    CardName,
    SummonName,
    Field,
    HomeText,
    LeaderText,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MasterEditEntry {
    pub owner: String,
    pub kind: EditKind,
    pub before: Value,
    pub after: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art: Option<String>,
    #[serde(rename = "sourceVariant", skip_serializing_if = "Option::is_none")]
    pub source_variant: Option<Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingEdit {
    pub owner: String,
    pub kind: EditKind,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MasterEditsState {
    pub schema: u32,
    pub entries: BTreeMap<String, MasterEditEntry>,
    #[serde(default)]
    pub master: String,
    #[serde(default)]
    pub applied_sha: String,
    #[serde(default)]
    pub baseline: String,
    #[serde(default)]
    pub pending: Vec<PendingEdit>,
    #[serde(default)]
    pub server: ServerMode,
    #[serde(default, rename = "sharedFields")]
    pub shared_fields: bool,
    #[serde(default)]
    pub updated: String,
}
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MasterRecoveryReport {
    pub update_detected: bool,
    pub home_ids: Vec<u32>,
    pub home_issues: BTreeMap<u32, String>,
    pub homes_restored: usize,
    pub text_count: usize,
    pub field_count: usize,
    pub restored: usize,
    pub pending: Vec<PendingEdit>,
    pub tracked: usize,
    pub legacy_available: bool,
}
fn digest(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}
pub(crate) fn persistent_key(persistent: &Path) -> Result<String> {
    Ok(digest(python_path(&persistent.canonicalize()?)?.as_bytes())[..16].to_owned())
}
pub fn directory(ctx: &AtelierContext) -> Result<PathBuf> {
    let path = ctx.persistent.as_deref().context("未连接游戏")?;
    Ok(ctx
        .data_dir
        .join("master-edits")
        .join(persistent_key(path)?))
}
pub fn read_state(ctx: &AtelierContext) -> Result<MasterEditsState> {
    let path = directory(ctx)?.join("state.json");
    let message = "主数据编辑记录格式不受支持，请保留数据并导出错误日志";
    let state: MasterEditsState = if path.try_exists()? {
        serde_json::from_slice(&fs::read(path)?).context(message)?
    } else {
        serde_json::from_value(json!({"schema":1,"entries":{},"server":ctx.server}))?
    };
    ensure!(state.schema == 1, message);
    Ok(state)
}
fn filename(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .context("主数据文件名无效")
}
pub fn baseline_path(ctx: &AtelierContext) -> Result<Option<PathBuf>> {
    if ctx.persistent.is_none() {
        return Ok(None);
    }
    let state = read_state(ctx)?;
    let name = &state.baseline;
    if filename(ctx.master_path()?)? != state.master
        || name.is_empty()
        || name.contains(['/', '\\', ':'])
    {
        return Ok(None);
    }
    let file = directory(ctx)?.join("versions").join(name);
    Ok((file.is_file() && !file.is_symlink()).then_some(file))
}
fn save(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    mut state: MasterEditsState,
    original: Vec<u8>,
    current: &[u8],
) -> Result<()> {
    let dir = directory(ctx)?;
    state.master = filename(ctx.master_path()?)?.to_owned();
    state.applied_sha = digest(current);
    state.server = ctx.server;
    state.updated = crate::diagnostics::now();
    state.baseline = format!("{}-{}.bytes", state.master, &digest(&original)[..20]);
    let file = dir.join("versions").join(&state.baseline);
    if file.try_exists()? {
        ensure!(fs::read(file)? == original, "主数据基线校验失败");
    } else {
        tx.put(file, original)?;
    }
    tx.put(dir.join("state.json"), serde_json::to_vec_pretty(&state)?)
}

// Reuse the baseline compression only when no other edit would be lost.
fn same_tables(current: &[u8], original: &[u8]) -> Result<bool> {
    use atelier_master::master_memory::MasterMemory;
    let a = MasterMemory::parse(current)?;
    let b = MasterMemory::parse(original)?;
    if a.toc().keys().ne(b.toc().keys()) {
        return Ok(false);
    }
    for name in a.toc().keys() {
        if a.block(name)? != b.block(name)? && a.table(name)? != b.table(name)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A user can choose "Later" in the update dialog and uninstall a home.
/// Keep the other pending changes and their old baseline intact until
/// explicit recovery. The updated master is not a new baseline yet.
pub(crate) fn stage_home_removal(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    owners: &BTreeSet<String>,
) -> Result<()> {
    ensure!(
        owners.iter().all(|key| key.starts_with("主界面-")),
        "无效的主界面编号"
    );
    if !ctx.master_recovery.update_detected && inspect_update(ctx)?.is_none() {
        return stage_edits(ctx, tx, owners);
    }
    let mut state = read_state(ctx)?;
    state
        .entries
        .retain(|_, entry| !owners.contains(&entry.owner));
    state.pending.retain(|entry| !owners.contains(&entry.owner));
    state.updated = crate::diagnostics::now();
    tx.put(
        directory(ctx)?.join("state.json"),
        serde_json::to_vec_pretty(&state)?,
    )
}

/// Call after staging the master, before committing the same transaction.
pub fn stage_edits(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    owners: &BTreeSet<String>,
) -> Result<()> {
    stage_edits_with_sources(ctx, tx, owners, &BTreeMap::new())
}

/// A crop copied from a variant can retain the source group in the v1 journal.
pub fn stage_edits_with_sources(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    owners: &BTreeSet<String>,
    sources: &BTreeMap<String, u32>,
) -> Result<()> {
    ensure!(
        !ctx.master_recovery.update_detected,
        "游戏资源已更新，请先在“更改管理”中恢复文本、取景与主界面"
    );
    let master = ctx.master_path()?;
    let name = filename(master)?;
    let mut current = tx.current(master)?;
    let original = match baseline_path(ctx)?.or_else(|| prior_backup(&ctx.backup_roots(), name)) {
        Some(p) => fs::read(p)?,
        None => tx.original(master)?,
    };
    if current != original && same_tables(&current, &original)? {
        current.clone_from(&original);
        tx.put(master.to_owned(), current.clone())?;
    }
    let mut state = read_state(ctx)?;
    let selected: BTreeSet<&str> = owners
        .iter()
        .map(String::as_str)
        .filter(|owner| {
            owner.starts_with("主战者-")
                || owner.starts_with("主界面-")
                || owner.parse::<i64>().is_ok_and(|id| {
                    id.to_string() == *owner && ctx.cards.iter().any(|c| c.id == id)
                })
        })
        .collect();
    let mut batch = (selected.len() > 1).then(|| Differences::new(&original, &current));
    let mut previous = BTreeMap::<&str, Vec<&MasterEditEntry>>::new();
    for old in state.entries.values() {
        if selected.contains(old.owner.as_str()) {
            previous.entry(&old.owner).or_default().push(old);
        }
    }
    let mut replacements = BTreeMap::new();
    for &owner in &selected {
        let mut changes = match &mut batch {
            Some(shared) => shared.for_owner(ctx, owner)?,
            None => differences(ctx, owner, &original, &current)?,
        };
        for entry in changes.iter_mut().filter(|e| e.kind == EditKind::Field) {
            entry.source_variant = sources.get(owner).copied().map(Value::from).or_else(|| {
                previous
                    .get(owner)?
                    .iter()
                    .find(|old| old.art == entry.art && old.after == entry.after)
                    .and_then(|old| old.source_variant.clone())
            });
        }
        for entry in changes {
            let kind = serde_json::to_value(entry.kind)?;
            let group = entry.group.map(|g| g.to_string()).unwrap_or_default();
            replacements.insert(format!("{owner}|{}|{group}", kind.as_str().unwrap()), entry);
        }
    }
    drop(batch);
    // An old package may use the other ID. Once both labels have actually
    // been synchronized, don't let its stale title win on the next replay.
    // Keep both owners' UVs and all unrelated history intact.
    let mut retired_names = BTreeSet::new();
    if state
        .entries
        .values()
        .any(|e| e.kind == EditKind::CardName && !selected.contains(e.owner.as_str()))
    {
        let peers = token_name_peers(&ctx.cards);
        for old in state
            .entries
            .values()
            .filter(|e| e.kind == EditKind::CardName)
        {
            let Some(id) = old.owner.parse::<i64>().ok() else {
                continue;
            };
            let Some(other) = peers.get(&id) else {
                continue;
            };
            if selected.contains(old.owner.as_str())
                || !selected.contains(other.to_string().as_str())
            {
                continue;
            }
            let title = atelier_master::rename::card_name(&current, id)?;
            if title == atelier_master::rename::card_name(&current, *other)?
                && (title == old.before
                    || replacements.values().any(|e| {
                        e.kind == EditKind::CardName
                            && e.owner == other.to_string()
                            && e.after == title
                    }))
            {
                retired_names.insert(old.owner.clone());
            }
        }
    }
    state.entries.retain(|_, e| {
        !selected.contains(e.owner.as_str())
            && !(e.kind == EditKind::CardName && retired_names.contains(&e.owner))
    });
    state.entries.extend(replacements);
    state.pending.retain(|p| {
        !owners.contains(&p.owner)
            && !(p.kind == EditKind::CardName && retired_names.contains(&p.owner))
    });
    save(ctx, tx, state, original, &current)
}

fn legacy_available(ctx: &AtelierContext) -> bool {
    ctx.backup_roots()
        .iter()
        .filter_map(|root| fs::read_dir(root).ok())
        .flatten()
        .flatten()
        .any(|f| {
            let name = f.file_name();
            let s = name.to_string_lossy();
            (s.starts_with("主界面-") || s.bytes().all(|b| b.is_ascii_digit())) && f.path().is_dir()
        })
}

/// Explicitly capture still-present legacy text and framing edits. An existing
/// journal is authoritative. Never infer erased edits from a different master.
pub fn migrate_legacy(ctx: &AtelierContext) -> Result<()> {
    migrate_legacy_impl(ctx, None).map(|_| ())
}

pub fn migrate_legacy_exact(ctx: &AtelierContext, encoder: &legacy::Encode<'_>) -> Result<usize> {
    migrate_legacy_impl(ctx, Some(encoder))
}

fn migrate_legacy_impl(
    ctx: &AtelierContext,
    encoder: Option<&legacy::Encode<'_>>,
) -> Result<usize> {
    if directory(ctx)?.join("state.json").try_exists()? {
        return Ok(0);
    }
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let roots = ctx.backup_roots();
    let mut owners = BTreeSet::new();
    for root in &roots {
        if !root.try_exists()? {
            continue;
        }
        crate::backup::reject_links(root)?;
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let owner = entry.file_name().to_string_lossy().into_owned();
            let id = owner.strip_prefix("主界面-").unwrap_or(&owner);
            if !id.is_empty()
                && id.bytes().all(|b| b.is_ascii_digit())
                && entry.file_type()?.is_dir()
            {
                owners.insert(owner);
            }
        }
    }
    if owners.is_empty() {
        return Ok(0);
    }
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    let restored = if let Some(encoder) = encoder {
        legacy::migrate(ctx, &mut tx, &owners, encoder)?
    } else {
        let name = filename(ctx.master_path()?)?;
        ensure!(
            prior_backup(&roots, name).is_some(),
            "未找到与当前主数据匹配的旧备份，请导入原配置包"
        );
        stage_edits(ctx, &mut tx, &owners)?;
        0
    };
    tx.commit(|_| {})?;
    Ok(restored)
}

/// Interactive clients show a read-only first step. The filename alone is
/// insufficient because a repair may overwrite the same master in place.
pub fn inspect_update(ctx: &AtelierContext) -> Result<Option<MasterRecoveryReport>> {
    let state = read_state(ctx)?;
    if state.entries.is_empty() {
        return Ok(None);
    }
    let path = ctx.master_path()?;
    if state.master == filename(path)? && state.applied_sha == digest(&fs::read(path)?) {
        return Ok(None);
    }
    let field_count = state
        .entries
        .values()
        .filter(|e| e.kind == EditKind::Field)
        .count();
    Ok(Some(MasterRecoveryReport {
        update_detected: true,
        tracked: state.entries.len(),
        text_count: state.entries.len() - field_count,
        field_count,
        ..Default::default()
    }))
}

pub fn synchronize(ctx: &mut AtelierContext, force: bool) -> Result<MasterRecoveryReport> {
    synchronize_inner(ctx, force, vec![], false)
}

/// Only the explicit recovery command may reinstate a reset illustration.
pub fn recover_edits(ctx: &mut AtelierContext, force: bool) -> Result<MasterRecoveryReport> {
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    synchronize_inner(ctx, force, crate::home::recovery::pending(ctx)?, true)
}

fn synchronize_inner(
    ctx: &mut AtelierContext,
    force: bool,
    homes: Vec<u32>,
    explicit: bool,
) -> Result<MasterRecoveryReport> {
    let mut state = read_state(ctx)?;
    let master = ctx.master_path()?;
    let name = filename(master)?;
    let tracked = state.entries.len();
    if tracked == 0 && homes.is_empty() {
        return Ok(MasterRecoveryReport {
            legacy_available: !directory(ctx)?.join("state.json").is_file()
                && legacy_available(ctx),
            ..Default::default()
        });
    }
    let raw = fs::read(master)?;
    let upgrade = !state.shared_fields
        && state
            .entries
            .values()
            .any(|e| e.kind == EditKind::Field && e.group.unwrap_or(0) == 0);
    let unchanged = state.master == name && state.applied_sha == digest(&raw);
    // A legacy client may already have marked a one-sided rename as applied.
    // Only a user-requested recovery should repair that unchanged game file.
    let repair_names = explicit && unchanged && {
        let peers = token_name_peers(&ctx.cards);
        state.entries.values().any(|e| {
            e.kind == EditKind::CardName
                && e.owner
                    .parse::<i64>()
                    .ok()
                    .and_then(|id| peers.get(&id))
                    .and_then(|id| ctx.cards.iter().find(|c| c.id == *id))
                    .is_some_and(|c| e.after != c.name)
        })
    };
    if !force && !upgrade && !repair_names && unchanged && homes.is_empty() {
        return Ok(MasterRecoveryReport {
            tracked,
            pending: state.pending,
            ..Default::default()
        });
    }
    let mut report = MasterRecoveryReport {
        tracked,
        ..Default::default()
    };
    let mut patched = raw.clone();
    let mut official = raw.clone();
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    let mut handled = BTreeSet::new();
    for id in homes {
        let owner = format!("主界面-{id}");
        handled.insert(owner.clone());
        let plan = match crate::home::recovery::prepare(ctx, id, &state, &raw) {
            Ok(plan) => plan,
            Err(error) => {
                report.home_issues.insert(id, format!("{error:#}"));
                report.home_ids.push(id);
                // Keep an existing overlay out of the official master baseline,
                // but never install subtitles when the artwork cannot be prepared.
                if let Some(entry) = crate::home::recovery::tracked_text(&state, id) {
                    let mut temp = raw.clone();
                    let _ =
                        semantic::replay(ctx, &mut entry.clone(), &mut temp, &mut official, false);
                }
                continue;
            }
        };
        if let Some(entry) = state
            .entries
            .values_mut()
            .find(|e| e.owner == owner && e.kind == EditKind::HomeText)
        {
            if let Err(error) = semantic::replay(ctx, entry, &mut patched, &mut official, force) {
                report.pending.push(PendingEdit {
                    owner,
                    kind: EditKind::HomeText,
                    reason: error.to_string(),
                });
                report.home_ids.push(id);
                continue;
            }
        }
        plan.stage(ctx, &mut tx)?;
        report.homes_restored += 1;
        report.restored += 1;
    }
    for entry in state.entries.values_mut() {
        if handled.contains(&entry.owner) {
            continue;
        }
        match semantic::replay(ctx, entry, &mut patched, &mut official, force) {
            Ok(changed) => report.restored += usize::from(changed),
            Err(e) => report.pending.push(PendingEdit {
                owner: entry.owner.clone(),
                kind: entry.kind,
                reason: e.to_string(),
            }),
        }
    }
    let mut cards = None;
    if patched != raw {
        cards = Some(load_catalog(&patched)?);
        for entry in state.entries.values() {
            // Never turn an untrusted journal owner into a relative path.
            let id = entry.owner.strip_prefix("主界面-").unwrap_or(&entry.owner);
            let id = id.strip_prefix("主战者-").unwrap_or(id);
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                tx.add_backup(
                    ctx.settings.path.join(&entry.owner).join(name),
                    master.to_owned(),
                );
            }
        }
        tx.put(master.to_owned(), patched.clone())?;
        ensure!(tx.original(master)? == raw, "资源已发生变化，请重试");
    }
    // A sharedFields upgrade can re-encode identical tables. Preserve the
    // original LZ4 layout for byte-exact restore when the client hasn't changed.
    if unchanged {
        if let Some(path) = baseline_path(ctx)? {
            let baseline = fs::read(path)?;
            if same_tables(&official, &baseline)? {
                official = baseline;
            }
        }
    }
    state.shared_fields = true;
    state.pending.clone_from(&report.pending);
    save(ctx, &mut tx, state, official, &patched)?;
    tx.commit(|_| {})?;
    if let Some(cards) = cards {
        ctx.cards = cards;
    }
    let level = if report.pending.is_empty() {
        "INFO"
    } else {
        "WARN"
    };
    let _ = ctx.diagnostics.record(
        "检查游戏更新后的主数据编辑",
        level,
        "master-edits",
        "I_MASTER_REPLAY",
        json!(report),
    );
    Ok(report)
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    use atelier_master::{
        battle_field::{self, FieldEdit, Target},
        index::Asset,
        master_memory::MasterMemory,
        rename,
        schema::MasterTextLabel,
    };

    const SAMPLE: &[u8] = include_bytes!("../../../shared/fixtures/generated/master_memory.bytes");

    #[test]
    fn batch_matches_individual_edits_and_retains_other_owners() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), vec![])?;
        ctx.settings.path = tmp.path().join("backup");
        ctx.persistent = Some(tmp.path().join("game"));
        fs::create_dir_all(tmp.path().join("game"))?;
        let master = tmp.path().join("game/ABmaster");
        let memory = MasterMemory::parse(SAMPLE)?;
        let mut rows = MasterTextLabel::read(&memory)?;
        for key in ["HomeIllustMessageText_dx_home_1_0", "ET_play_1004"] {
            rows.push(MasterTextLabel {
                key: key.into(),
                text: "before".into(),
            });
        }
        let original = rename::write_text_labels(&memory, rows)?;
        fs::write(&master, &original)?;
        ctx.assets.insert(
            crate::context::MASTER.into(),
            Asset {
                path: master.clone(),
                seed: 0,
            },
        );
        ctx.cards = load_catalog(&original)?;
        let target = Target::Card(10734120);
        let field = FieldEdit::new(battle_field::fields(&original, target)?, [0.75; 12]);
        let changed = battle_field::patch_fields(&original, target, &field)?;
        let changed = rename::rename_card(&changed, 10734120, "new card", None)?;
        let changed = rename::rename_summon(&changed, "new summon")?;
        let changed = patch_home(
            &changed,
            1,
            &BTreeMap::from([("0".into(), "new home".into())]),
        )?;
        let changed = crate::leaders::patch(
            &changed,
            1004,
            &BTreeMap::from([("play".into(), "new line".into())]),
        )?;
        let all = BTreeSet::from([
            "10734120".to_owned(),
            "主界面-1".into(),
            "主战者-1004".into(),
        ]);
        let mut batch = Differences::new(&original, &changed);
        for owner in all.iter().chain(all.iter().rev()) {
            let expected = differences(&ctx, owner, &original, &changed)?;
            assert!(!expected.is_empty());
            assert_eq!(
                serde_json::to_value(batch.for_owner(&ctx, owner)?)?,
                serde_json::to_value(expected)?,
            );
        }
        let mut tx = Transaction::new(tmp.path());
        tx.put(master.clone(), changed.clone())?;
        stage_edits_with_sources(
            &ctx,
            &mut tx,
            &all,
            &BTreeMap::from([("10734120".into(), 7)]),
        )?;
        tx.commit(|_| {})?;
        let first = read_state(&ctx)?;
        assert_eq!(first.entries.len(), 5);
        let mut tx = Transaction::new(tmp.path());
        tx.put(master, changed)?;
        let subset = BTreeSet::from(["10734120".to_owned(), "主界面-1".into()]);
        stage_edits(&ctx, &mut tx, &subset)?;
        tx.commit(|_| {})?;
        let second = read_state(&ctx)?;
        assert_eq!(
            serde_json::to_value(first.entries)?,
            serde_json::to_value(&second.entries)?
        );
        let field = second
            .entries
            .values()
            .find(|e| e.kind == EditKind::Field)
            .unwrap();
        assert_eq!(field.source_variant, Some(json!(7)));
        Ok(())
    }
}
