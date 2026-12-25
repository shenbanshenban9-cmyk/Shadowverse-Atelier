//! Semantic master edits survive game updates, even when the asset hash is reused.
mod semantic;
use crate::{
    backup::prior_backup,
    profiles::{python_path, ServerMode},
    transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_master::catalog::load_catalog;
pub(crate) use semantic::differences;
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
    for owner in owners {
        if !owner.starts_with("主界面-") && !ctx.cards.iter().any(|c| c.id.to_string() == *owner)
        {
            continue;
        }
        let mut changes = semantic::differences(ctx, owner, &original, &current)?;
        for entry in changes.iter_mut().filter(|e| e.kind == EditKind::Field) {
            entry.source_variant = sources.get(owner).copied().map(Value::from).or_else(|| {
                state
                    .entries
                    .values()
                    .find(|old| {
                        old.owner == *owner && old.art == entry.art && old.after == entry.after
                    })
                    .and_then(|old| old.source_variant.clone())
            });
        }
        state.entries.retain(|_, e| e.owner != *owner);
        for entry in changes {
            let kind = serde_json::to_value(entry.kind)?;
            let group = entry.group.map(|g| g.to_string()).unwrap_or_default();
            state
                .entries
                .insert(format!("{owner}|{}|{group}", kind.as_str().unwrap()), entry);
        }
    }
    state.pending.retain(|p| !owners.contains(&p.owner));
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
    if directory(ctx)?.join("state.json").try_exists()? {
        return Ok(());
    }
    let roots = ctx.backup_roots();
    let name = filename(ctx.master_path()?)?;
    ensure!(
        prior_backup(&roots, name).is_some(),
        "未找到与当前主数据匹配的旧备份，请导入原配置包"
    );
    let mut owners = BTreeSet::new();
    for root in roots {
        if !root.try_exists()? {
            continue;
        }
        crate::backup::reject_links(&root)?;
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
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    stage_edits(ctx, &mut tx, &owners)?;
    tx.commit(|_| {})?;
    Ok(())
}

pub fn synchronize(ctx: &mut AtelierContext, force: bool) -> Result<MasterRecoveryReport> {
    let mut state = read_state(ctx)?;
    let master = ctx.master_path()?;
    let name = filename(master)?;
    let tracked = state.entries.len();
    if tracked == 0 {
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
    if !force && !upgrade && state.master == name && state.applied_sha == digest(&raw) {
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
    for entry in state.entries.values_mut() {
        match semantic::replay(ctx, entry, &mut patched, &mut official, force) {
            Ok(changed) => report.restored += usize::from(changed),
            Err(e) => report.pending.push(PendingEdit {
                owner: entry.owner.clone(),
                kind: entry.kind,
                reason: e.to_string(),
            }),
        }
    }
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    let mut cards = None;
    if patched != raw {
        cards = Some(load_catalog(&patched)?);
        for entry in state.entries.values() {
            // Never turn an untrusted journal owner into a relative path.
            let id = entry.owner.strip_prefix("主界面-").unwrap_or(&entry.owner);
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
    if upgrade && state.applied_sha == digest(&raw) {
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
