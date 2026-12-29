//! Workshop ZIPs. A manifest addresses logical resources, never filesystem paths.
mod android;
mod export;
pub mod voice_inventory;
mod workshop_download;
mod workshop_export;
mod workshop_inbox;
mod workshop_install;
pub use android::export_android;
pub use workshop_download::{convert_workshop_card, convert_workshop_cards};
pub use workshop_export::workshop_payload;
pub use workshop_inbox::{queue_workshop, queue_workshop_selection, workshop_inbox_view};
pub use workshop_install::{workshop_installed, WorkshopSelection};
mod import;
pub use import::conflicts as import_conflicts;
mod incoming;
pub mod library;
#[cfg(test)]
mod stress;
pub mod suspended;
use crate::{
    backup::{owner_backup, reject_links},
    card_layers, cards,
    context::MASTER,
    home, master_edits, stages,
    texture_io::{asset, original_path, MATERIALS, TEXTURES},
    transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{bail, ensure, Context};
use atelier_master::{
    battle_field::{self, FieldEdit, Target},
    catalog::load_catalog,
    rename,
};
pub use incoming::apply_android_inbox;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, Default)]
pub struct PackScope {
    pub cards: bool,
    pub stages: bool,
    pub homes: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackAction {
    Export,
    Import,
    Restore,
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn id(owner: &str, prefix: &str) -> Option<u32> {
    let raw = owner.strip_prefix(prefix)?;
    let n = raw.parse::<u32>().ok()?;
    (raw == n.to_string()).then_some(n)
}
fn allowed(ctx: &AtelierContext, owner: &str) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    if let Some(n) = id(owner, "主界面-") {
        let name = home::resource(n);
        ensure!(
            n > 0 && ctx.assets.contains_key(&name),
            "当前游戏缺少主界面"
        );
        names.extend([name, MASTER.into()]);
        names.extend(home::resources(ctx, n).into_values());
        names.extend(home::previews::names(n));
    } else if let Some(n) = id(owner, "战场-") {
        ensure!(
            stages::discover_stage_ids(&ctx.assets).contains(&n),
            "未知场地"
        );
        names.extend(stages::resources(n));
    } else {
        let card_id = owner.parse::<i64>().ok().filter(|n| n.to_string() == owner);
        let card = ctx
            .cards
            .iter()
            .find(|c| Some(c.id) == card_id)
            .context("未知卡牌")?;
        names.insert(MASTER.into());
        names.extend(cards::voice_banks(ctx, card).into_values());
        let mut crests: BTreeSet<_> = card.links.iter().map(|(_, s)| s.clone()).collect();
        for f in cards::variant_faces(ctx, card) {
            let art = f.art;
            let material = format!("{MATERIALS}{art}_M");
            names.extend(card_layers::allowed_layer_resources(
                &ctx.assets,
                &ctx.deps,
                &art,
            ));
            names.extend(cards::foil_name(ctx, &art));
            names.extend(ctx.deps.get(&material).into_iter().flatten().cloned());
            names.extend([
                format!("{TEXTURES}{art}"),
                material,
                format!("Card/Header/log_{art}"),
            ]);
            crests.insert(art);
        }
        for art in crests {
            names.extend([
                format!("Card/IconCrest/CRT_{art}"),
                format!("UI/Emblem/utx_tex_em_{art}"),
            ]);
        }
    }
    Ok(names)
}
fn selected(
    ctx: &AtelierContext,
    scope: PackScope,
    single: Option<i64>,
) -> Result<BTreeSet<String>> {
    let mut owners = BTreeSet::new();
    let filter = single
        .map(|n| ctx.cards.iter().find(|c| c.id == n).context("未知卡牌"))
        .transpose()?;
    if scope.cards {
        for c in &ctx.cards {
            if filter.is_none_or(|f| f.id == c.id || f.catalog_ids.contains(&c.id)) {
                owners.insert(c.id.to_string());
            }
        }
    }
    if single.is_none() && scope.stages {
        owners.extend(
            stages::discover_stage_ids(&ctx.assets)
                .into_iter()
                .map(|n| format!("战场-{n}")),
        );
    }
    if single.is_none() && scope.homes {
        owners.extend(
            ctx.assets
                .keys()
                .filter_map(|n| id(n, "Prefabs/UI/HomeIllustration/hi_"))
                .map(|n| format!("主界面-{n}")),
        );
    }
    Ok(owners)
}
#[derive(Clone)]
struct Record {
    owner: String,
    name: String,
    backup: PathBuf,
}
fn legacy_master(ctx: &AtelierContext, owner: &str) -> Option<PathBuf> {
    ctx.backup_roots()
        .iter()
        .map(|p| p.join(owner))
        .filter(|p| reject_links(p).is_ok())
        .filter_map(|p| fs::read_dir(p).ok())
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !e.file_type().ok()?.is_file() || path.extension().is_some() {
                return None;
            }
            let data = fs::read(&path).ok()?;
            if let Some(n) = id(owner, "主界面-") {
                if home::home_text_values(&data, n).ok()?.is_empty() {
                    return None;
                }
            } else {
                rename::card_name(&data, owner.parse().ok()?).ok()?;
            }
            Some((e.metadata().ok()?.modified().ok()?, path))
        })
        .min()
        .map(|(_, p)| p)
}
fn records(
    ctx: &AtelierContext,
    scope: PackScope,
    single: Option<i64>,
    cross: bool,
) -> Result<Vec<Record>> {
    owner_records(ctx, selected(ctx, scope, single)?, single, cross)
}

fn owner_records(
    ctx: &AtelierContext,
    owners: impl IntoIterator<Item = String>,
    single: Option<i64>,
    cross: bool,
) -> Result<Vec<Record>> {
    let mut rows = vec![];
    let roots = ctx.backup_roots();
    // One consistent baseline for all owners in this request. Never cache it
    // across requests, since a game update may change the master path.
    let mut baseline = None;
    let tracked: BTreeSet<String> = if cross {
        BTreeSet::new()
    } else {
        master_edits::read_state(ctx)?
            .entries
            .into_values()
            .map(|edit| edit.owner)
            .collect()
    };
    for owner in owners {
        if cross && single.map(|i| i.to_string()).as_deref() != Some(&owner) {
            continue;
        }
        if !cross && !tracked.contains(&owner) && !roots.iter().any(|r| r.join(&owner).is_dir()) {
            continue;
        }
        for name in allowed(ctx, &owner)? {
            let Some(a) = ctx.assets.get(&name).filter(|a| a.path.is_file()) else {
                continue;
            };
            let mut backup = if cross {
                Some(original_path(ctx, &name)?)
            } else {
                owner_backup(ctx, &owner, &a.path)
            };
            if !cross && backup.is_none() {
                if let Some(n) = id(&owner, "主界面-").filter(|&n| name == home::resource(n)) {
                    backup = home::recovery::image_backup(ctx, n)?;
                }
            }
            if name == MASTER {
                let baseline = match &baseline {
                    Some(path) => path,
                    None => baseline.insert(master_edits::baseline_path(ctx)?),
                };
                if let Some(n) = id(&owner, "主界面-") {
                    // A previous release's translations are not a baseline for
                    // a newly downloaded master, even for the same home ID.
                    if backup.is_some()
                        || home::recovery::tracked_text(&master_edits::read_state(ctx)?, n)
                            .is_some()
                    {
                        backup = baseline.clone().or(backup);
                    }
                } else if let Some(current) = baseline {
                    // An old master can identify a previously edited card, but
                    // must never be used as the new game's name/crop baseline.
                    if backup.is_some()
                        || tracked.contains(&owner)
                        || legacy_master(ctx, &owner).is_some()
                    {
                        backup = Some(current.clone());
                    }
                }
            }
            if let Some(backup) = backup {
                rows.push(Record {
                    owner: owner.clone(),
                    name,
                    backup,
                });
            }
        }
    }
    Ok(rows)
}
fn patch(
    ctx: &AtelierContext,
    data: &[u8],
    owner: &str,
    kind: &str,
    group: Option<u32>,
    value: &Value,
) -> Result<Vec<u8>> {
    if kind == "home-text" {
        return home::apply_home_text(
            data,
            id(owner, "主界面-").context("主界面编号无效")?,
            &serde_json::from_value(value.clone())?,
        );
    }
    let card = ctx
        .cards
        .iter()
        .find(|c| c.id.to_string() == owner)
        .context("未知卡牌")?;
    Ok(match kind {
        "card-name" => {
            rename::rename_card(data, card.id, value.as_str().context("卡名无效")?, None)?
        }
        "summon-name" if card.id == 10734120 => {
            rename::rename_summon(data, value.as_str().context("召唤物名称无效")?)?
        }
        "field" if card.typ == 1 => {
            let target = match group.context("缺少取景分组")? {
                0 => Target::Card(card.id),
                n => Target::Resource(cards::variant_resource(ctx, card, n)?),
            };
            let edit = FieldEdit::new(
                battle_field::fields(data, target)?,
                serde_json::from_value(value.clone())?,
            );
            battle_field::patch_fields(data, target, &edit)?
        }
        _ => bail!("无效主表配置项 {kind}"),
    })
}
type Progress<'a> = dyn FnMut(f32, &str) + 'a;
fn commit(
    ctx: &mut AtelierContext,
    tx: &mut Transaction,
    owners: BTreeSet<String>,
    progress: &mut Progress<'_>,
) -> Result<usize> {
    let cards = if owners.is_empty() {
        None
    } else {
        master_edits::stage_edits(ctx, tx, &owners)?;
        Some(load_catalog(&tx.current(ctx.master_path()?)?)?)
    };
    let n = tx.commit_game(ctx, |p| progress(0.75 + p * 0.25, "正在写入游戏文件"))?;
    if let Some(cards) = cards {
        ctx.cards = cards;
    }
    Ok(n)
}
fn restore(
    ctx: &mut AtelierContext,
    rows: Vec<Record>,
    mut homes: BTreeSet<u32>,
    removing: bool,
    progress: &mut Progress<'_>,
) -> Result<usize> {
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    let mut owners = BTreeSet::new();
    let mut clear = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        progress(0.75 * i as f32 / rows.len() as f32, &row.owner);
        if let Some(n) = id(&row.owner, "主界面-") {
            homes.insert(n);
            continue;
        }
        let path = &asset(ctx, &row.name)?.path;
        let old = fs::read(&row.backup)?;
        let current = tx.current(path)?;
        if row.name == MASTER {
            owners.insert(row.owner.clone());
            let mut data = current.clone();
            for entry in master_edits::differences(ctx, &row.owner, &old, &current)? {
                let kind = serde_json::to_value(entry.kind)?;
                data = patch(
                    ctx,
                    &data,
                    &row.owner,
                    kind.as_str().unwrap(),
                    entry.group,
                    &entry.before,
                )?;
            }
            if data != current {
                tx.put(path.clone(), data)?;
            }
        } else if old != current {
            tx.put(path.clone(), old)?;
        }
        if let Some(n) = id(&row.owner, "战场-") {
            clear.insert(n);
        }
    }
    for n in homes {
        if home::prepare_restore(ctx, &mut tx, n)? {
            owners.insert(format!("主界面-{n}"));
        }
    }
    for n in clear {
        stages::clear_recipes(ctx, &mut tx, n)?;
    }
    if !owners.is_empty() && owners.iter().all(|key| id(key, "主界面-").is_some()) {
        master_edits::stage_home_removal(ctx, &mut tx, &owners)?;
        owners.clear();
    }
    if removing {
        let cards = rows
            .iter()
            .filter(|r| r.owner.parse::<u32>().is_ok())
            .map(|r| r.owner.clone())
            .collect();
        workshop_install::forget(ctx, &mut tx, &cards)?;
    }
    let tracked = tx.contains(&workshop_install::path(ctx));
    Ok(commit(ctx, &mut tx, owners, progress)?.saturating_sub(usize::from(tracked)))
}
pub fn execute_pack_transfer(
    ctx: &mut AtelierContext,
    action: PackAction,
    scope: PackScope,
    single_card: Option<i64>,
    archive_path: Option<&Path>,
    mut progress: impl FnMut(f32, &str),
) -> Result<usize> {
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(ctx.persistent.is_some(), "请先连接游戏");
    ensure!(
        scope.cards || scope.homes || scope.stages || action == PackAction::Import,
        "请选择卡牌或背景"
    );
    let archive = || archive_path.context("缺少配置包文件名");
    if action == PackAction::Export && scope.homes && single_card.is_none() {
        home::recovery::ensure_exportable(ctx, None)?;
    }
    let n = match action {
        PackAction::Export => export::write(
            ctx,
            {
                let mut rows = records(ctx, scope, single_card, false)?;
                if scope.cards {
                    let ids = selected(ctx, scope, single_card)?;
                    voice_inventory::supplement(ctx, &mut rows, Some(&ids))?;
                }
                rows
            },
            archive()?,
            None,
            &mut progress,
        )?,
        PackAction::Import => {
            import::read(ctx, scope, single_card, archive()?, false, &mut progress)?
        }
        PackAction::Restore => {
            let homes = if scope.homes && single_card.is_none() {
                home::recovery::pending(ctx)?.into_iter().collect()
            } else {
                BTreeSet::new()
            };
            restore(
                ctx,
                records(ctx, scope, single_card, false)?,
                homes,
                true,
                &mut progress,
            )?
        }
    };
    progress(1., "完成");
    Ok(n)
}
const CARDS: PackScope = PackScope {
    cards: true,
    homes: false,
    stages: false,
};
pub(crate) fn export_card(
    ctx: &AtelierContext,
    id: i64,
    path: &Path,
    tx: &Transaction,
) -> Result<usize> {
    export::write(
        ctx,
        records(ctx, CARDS, Some(id), true)?,
        path,
        Some(tx),
        &mut |_, _| {},
    )
}
pub(crate) fn import_cross(ctx: &mut AtelierContext, path: &Path) -> Result<usize> {
    import::read(ctx, CARDS, None, path, true, &mut |_, _| {})
}

/// A shelf selection refers to exact backup owners, never an expanded catalogue group.
pub fn transfer_selection(
    ctx: &mut AtelierContext,
    scope: PackScope,
    keys: &BTreeSet<String>,
    path: Option<&Path>,
) -> Result<usize> {
    ensure!(
        !keys.is_empty() && (path.is_some() || keys.len() == 1),
        "请选择要处理的模组"
    );
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if path.is_some() && scope.homes {
        home::recovery::ensure_exportable(ctx, Some(keys))?;
    }
    let mut rows: Vec<_> = records(ctx, scope, None, false)?
        .into_iter()
        .filter(|r| keys.contains(&r.owner))
        .collect();
    if path.is_none() && scope.homes {
        if let Some(n) = keys.iter().next().and_then(|key| id(key, "主界面-")) {
            return restore(ctx, rows, BTreeSet::from([n]), true, &mut |_, _| {});
        }
    }
    if path.is_some() && scope.cards {
        voice_inventory::supplement(ctx, &mut rows, Some(keys))?;
    }
    ensure!(
        rows.iter()
            .map(|r| r.owner.clone())
            .collect::<BTreeSet<_>>()
            == *keys,
        "模组已变化，请刷新"
    );
    match path {
        Some(zip) => export::write(ctx, rows, zip, None, &mut |_, _| {}),
        None => restore(ctx, rows, BTreeSet::new(), true, &mut |_, _| {}),
    }
}
pub fn save_favorites(ctx: &AtelierContext, keys: &[String]) -> Result<()> {
    ensure!(keys.iter().all(|s| s.len() <= 40), "无效的收藏项");
    crate::transaction::atomic_write(
        &ctx.data_dir.join("mod-favorites.json"),
        &serde_json::to_vec(keys)?,
    )
}

fn resource_tag(ctx: &AtelierContext, owner: &str, name: &str) -> &'static str {
    if name.ends_with(".pck") {
        "语音"
    } else if owner.starts_with("战场-") {
        "战斗背景"
    } else if owner.starts_with("主界面-") {
        "主界面画面"
    } else if name.contains("Header/") {
        "横幅"
    } else if name.contains("IconCrest/") || name.contains("Emblem/") {
        "纹章与信仰"
    } else if name.starts_with(MATERIALS)
        && owner
            .parse::<i64>()
            .ok()
            .and_then(|id| ctx.cards.iter().find(|c| c.id == id))
            .is_some_and(|c| {
                cards::variant_faces(ctx, c)
                    .iter()
                    .any(|f| cards::foil_name(ctx, &f.art).as_deref() == Some(name))
            })
    {
        "闪卡"
    } else {
        "卡面"
    }
}

pub fn installed(
    ctx: &AtelierContext,
    only: Option<&str>,
) -> Result<std::collections::BTreeMap<String, (u64, BTreeSet<&'static str>)>> {
    let scope = PackScope {
        cards: true,
        homes: true,
        stages: true,
    };
    let mut rows = match only {
        Some(key) => {
            ensure!(
                ["", "战场-", "主界面-"]
                    .iter()
                    .any(|p| id(key, p).is_some_and(|n| n > 0)),
                "模组编号无效"
            );
            owner_records(ctx, [key.to_owned()], None, false)?
        }
        None => records(ctx, scope, None, false)?,
    };
    let filter = only.map(|k| BTreeSet::from([k.to_owned()]));
    voice_inventory::supplement(ctx, &mut rows, filter.as_ref())?;
    let mut out = installed_records(ctx, rows)?;
    if only.is_none_or(|k| k.starts_with("主界面-")) {
        for n in home::recovery::pending(ctx)? {
            let key = format!("主界面-{n}");
            if only.is_none_or(|k| k == key) {
                out.entry(key)
                    .or_insert_with(|| (0, BTreeSet::new()))
                    .1
                    .insert("主界面待恢复");
            }
        }
    }
    Ok(out)
}

// A single installed master can be shared by an entire library. Index the
// journal once and compare untracked owners in groups with the same baseline.
fn installed_master_tags(
    ctx: &AtelierContext,
    rows: &[Record],
) -> Result<std::collections::BTreeMap<String, BTreeSet<&'static str>>> {
    use master_edits::EditKind;
    use std::collections::BTreeMap;
    let mut tags = BTreeMap::<String, BTreeSet<_>>::new();
    let mut masters = rows.iter().filter(|r| r.name == MASTER).peekable();
    if masters.peek().is_none() {
        return Ok(tags);
    }
    let tag = |kind| match kind {
        EditKind::CardName => "卡名",
        EditKind::SummonName => "召唤物",
        EditKind::LeaderText | EditKind::HomeText => "台词",
        EditKind::Field => "战场取景",
    };
    let current = fs::read(ctx.master_path()?)?;
    let state = master_edits::read_state(ctx)?;
    if !state.entries.is_empty() && state.applied_sha == digest(&current) {
        for edit in state.entries.into_values() {
            tags.entry(edit.owner).or_default().insert(tag(edit.kind));
        }
    }
    let mut groups = BTreeMap::<&Path, Vec<&str>>::new();
    for row in masters {
        // A journal recovered from an older version can contain only the name.
        // Compare framing against the matching master even when a name is tracked.
        groups.entry(&row.backup).or_default().push(&row.owner);
    }
    for (baseline, owners) in groups {
        let old = fs::read(baseline)?;
        if old == current {
            continue;
        }
        let mut batch = (owners.len() > 1).then(|| master_edits::Differences::new(&old, &current));
        for owner in owners {
            let edits = match &mut batch {
                Some(batch) => batch.for_owner(ctx, owner)?,
                None => master_edits::differences(ctx, owner, &old, &current)?,
            };
            if !edits.is_empty() {
                tags.entry(owner.to_owned())
                    .or_default()
                    .extend(edits.into_iter().map(|e| tag(e.kind)));
            }
        }
    }
    Ok(tags)
}

fn installed_records(
    ctx: &AtelierContext,
    rows: Vec<Record>,
) -> Result<std::collections::BTreeMap<String, (u64, BTreeSet<&'static str>)>> {
    use std::collections::BTreeMap;
    let mut out = BTreeMap::new();
    let times = crate::resource_watch::clocks(ctx);
    let mut master_tags = installed_master_tags(ctx, &rows)?;
    let mut observed = BTreeMap::new();
    for row in rows {
        let path = &asset(ctx, &row.name)?.path;
        let mut labels = BTreeSet::new();
        if row.name == MASTER {
            labels = master_tags.remove(&row.owner).unwrap_or_default();
        } else {
            if row.name.ends_with(".pck") && row.owner.parse::<i64>().is_ok() {
                if voice_inventory::changes(ctx, &row.owner, &row.name)?.is_empty() {
                    continue;
                }
            } else if crate::transaction::files_equal(path, &row.backup)? {
                continue;
            }
            labels.insert(resource_tag(ctx, &row.owner, &row.name));
            observed.insert(row.name.clone(), Some(row.owner.clone()));
        }
        if !labels.is_empty() {
            let disk = if row.name == MASTER {
                0
            } else {
                fs::metadata(path)?
                    .modified()?
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis() as u64
            };
            let t = disk.max(times.get(&row.owner).copied().unwrap_or_default());
            let (stamp, tags) = out.entry(row.owner).or_insert((0, BTreeSet::new()));
            *stamp = t.max(*stamp);
            tags.extend(labels);
        }
    }
    crate::resource_watch::record(ctx, observed);
    Ok(out)
}
