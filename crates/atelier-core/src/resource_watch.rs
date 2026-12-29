//! Lightweight, disposable record of which game index entries our card/stage
//! edits targeted. No file payloads or absolute paths. Never used for restoration.
use crate::{backup::reject_links, context::MASTER, transaction::atomic_write, AtelierContext};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

type Entries = BTreeMap<String, (String, String, i64)>;

fn file(ctx: &AtelierContext) -> PathBuf {
    ctx.cache_dir.join("mod-resources-v1.json")
}

fn read(ctx: &AtelierContext) -> Entries {
    let path = file(ctx);
    if ctx.persistent.is_none()
        || reject_links(&path).is_err()
        || !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024)
    {
        return Entries::new();
    }
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub(crate) fn watched_audio(ctx: &AtelierContext, owner: &str) -> BTreeSet<String> {
    read(ctx)
        .into_iter()
        .filter_map(|(name, (id, _, _))| (id == owner && name.ends_with(".pck")).then_some(name))
        .collect()
}

fn supported(owner: &str) -> bool {
    owner
        .strip_prefix("战场-")
        .unwrap_or(owner)
        .parse::<u64>()
        .is_ok_and(|id| id > 0)
}

pub(crate) fn record(ctx: &AtelierContext, updates: BTreeMap<String, Option<String>>) {
    if ctx.persistent.is_none() || updates.is_empty() {
        return;
    }
    let mut rows = read(ctx);
    let mut dirty = false;
    for (name, owner) in updates {
        if name == MASTER {
            continue;
        }
        if let Some(owner) = owner.filter(|s| supported(s)) {
            let Some(asset) = ctx.assets.get(&name) else {
                continue;
            };
            let Some(hash) = asset.path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let next = (owner, hash.to_owned(), asset.seed);
            if rows.get(&name) != Some(&next) {
                rows.insert(name, next);
                dirty = true;
            }
        } else if rows.remove(&name).is_some() {
            dirty = true;
        }
    }
    let path = file(ctx);
    if dirty && reject_links(&path).is_ok() {
        if let Ok(bytes) = serde_json::to_vec(&rows) {
            let _ = atomic_write(&path, &bytes);
        }
    }
}

// A shared master file's timestamp changes for every card name or crop edit.
// Record recency only for owners included in a successful game transaction.
fn clock_path(ctx: &AtelierContext) -> PathBuf {
    ctx.cache_dir.join("mod-edited-ms.json")
}
pub(crate) fn clocks(ctx: &AtelierContext) -> BTreeMap<String, u64> {
    let path = clock_path(ctx);
    if ctx.persistent.is_none()
        || reject_links(&path).is_err()
        || !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 4 << 20)
    {
        return BTreeMap::new();
    }
    fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}
pub fn touch(ctx: &AtelierContext, owners: impl IntoIterator<Item = String>) {
    let path = clock_path(ctx);
    if ctx.persistent.is_none() || reject_links(&path).is_err() {
        return;
    }
    let mut times = clocks(ctx);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    for owner in owners {
        times.insert(owner, now);
    }
    if let Ok(data) = serde_json::to_vec(&times) {
        let _ = atomic_write(&path, &data);
    }
}

// Called only after publication. A restored file has no new backup request.
pub(crate) fn published(ctx: &AtelierContext, paths: BTreeSet<PathBuf>, backups: &[PathBuf]) {
    if ctx.persistent.is_none() || paths.is_empty() {
        return;
    }
    touch(
        ctx,
        backups
            .iter()
            .filter_map(|p| Some(p.parent()?.file_name()?.to_str()?.to_owned())),
    );
    let owners: BTreeMap<_, _> = backups
        .iter()
        .filter_map(|p| Some((p.file_name()?, p.parent()?.file_name()?.to_str()?)))
        .collect();
    let mut updates = BTreeMap::new();
    for (name, asset) in &ctx.assets {
        if name == MASTER || !paths.contains(&asset.path) {
            continue;
        }
        let owner = asset
            .path
            .file_name()
            .and_then(|s| owners.get(s))
            .map(|s| s.to_string());
        updates.insert(name.clone(), owner);
    }
    record(ctx, updates);
}

pub fn changed(ctx: &AtelierContext) -> BTreeSet<String> {
    read(ctx)
        .into_iter()
        .filter_map(|(name, (owner, hash, seed))| {
            if !supported(&owner) {
                return None;
            }
            let same = ctx.assets.get(&name).is_some_and(|a| {
                a.seed == seed && a.path.file_name().and_then(|s| s.to_str()) == Some(&hash)
            });
            (!same).then_some(owner)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atelier_master::index::Asset;
    #[test]
    fn changed_assets_group_by_mod_and_restore_clears_watch() -> crate::Result<()> {
        let temp = crate::test_tempdir()?;
        let mut ctx = AtelierContext::open(temp.path().to_owned(), vec![])?;
        ctx.persistent = Some(temp.path().to_owned());
        for name in ["face", "header"] {
            let path = temp.path().join(name);
            ctx.assets.insert(
                name.into(),
                Asset {
                    path: path.clone(),
                    seed: 1,
                },
            );
            published(
                &ctx,
                [path].into(),
                &[temp.path().join("12345678").join(name)],
            );
        }
        assert!(changed(&ctx).is_empty());
        ctx.assets.get_mut("face").unwrap().seed = 5;
        ctx.assets.get_mut("header").unwrap().path = temp.path().join("new");
        assert_eq!(changed(&ctx), BTreeSet::from(["12345678".into()]));
        published(
            &ctx,
            ctx.assets.values().map(|a| a.path.clone()).collect(),
            &[],
        );
        assert!(changed(&ctx).is_empty());
        Ok(())
    }
}
