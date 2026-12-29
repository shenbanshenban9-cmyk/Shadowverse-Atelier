//! A card edit records the per-track baseline in the same transaction as the bank.
//! Receipts are never restore sources. A different bank revision must not reuse them.
use super::*;
use atelier_audio::pck::{self, MediaKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
struct Receipt {
    path: String,
    filename: String,
    seed: i64,
    live: String,
    slots: Vec<(MediaKey, String)>,
}

pub(super) fn receipt_path(ctx: &AtelierContext, owner: &str, name: &str) -> PathBuf {
    ctx.data_dir
        .join(format!("voice-{}-{}.json", owner, digest(name.as_bytes())))
}

fn baseline(data: &[u8]) -> Result<Vec<(MediaKey, String)>> {
    Ok(pck::media_slots(data)?
        .into_iter()
        .map(|(k, v)| (k, digest(&v)))
        .collect())
}

fn saved(ctx: &AtelierContext, owner: &str, name: &str, live: &[u8]) -> Result<Option<Receipt>> {
    let path = receipt_path(ctx, owner, name);
    if !path.try_exists()? {
        return Ok(None);
    }
    reject_links(&path)?;
    ensure!(path.metadata()?.len() <= 1 << 20, "语音记录过大");
    let row: Receipt = serde_json::from_slice(&fs::read(path)?)?;
    let a = asset(ctx, name)?;
    Ok((row.path == name
        && a.seed == row.seed
        && a.path.file_name().and_then(|f| f.to_str()) == Some(row.filename.as_str())
        && row.live == digest(live))
    .then_some(row))
}

pub(crate) fn record(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    owner: &str,
    names: &[String],
) -> Result<()> {
    for name in names.iter().filter(|n| n.ends_with(".pck")) {
        let a = asset(ctx, name)?;
        let before = tx.original(&a.path)?;
        let current = tx.current(&a.path)?;
        let slots = if let Some(old) = saved(ctx, owner, name, &before)? {
            old.slots
        } else {
            baseline(&fs::read(original_path(ctx, name)?)?)?
        };
        let row = Receipt {
            path: name.clone(),
            filename: a
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .context("语音文件名无效")?
                .to_owned(),
            seed: a.seed,
            live: digest(&current),
            slots,
        };
        let path = receipt_path(ctx, owner, name);
        reject_links(&path)?;
        tx.put(path, serde_json::to_vec(&row)?)?;
    }
    Ok(())
}

pub type Clips = BTreeMap<MediaKey, (String, Vec<u8>)>;
fn compare(slots: Vec<(MediaKey, String)>, live: &[u8]) -> Result<Clips> {
    let mut old: BTreeMap<_, _> = slots.into_iter().collect();
    let mut out = Clips::new();
    for (key, data) in pck::media_slots(live)? {
        let base = old.remove(&key).context("语音槽位已变化，请核对游戏版本")?;
        if digest(&data) != base {
            pck::validate_wem(&data)?;
            out.insert(key, (base, data));
        }
    }
    ensure!(old.is_empty(), "语音槽位缺失，请核对游戏版本");
    Ok(out)
}

// Never infer ownership from a shared PCK alone.
pub fn changes(ctx: &AtelierContext, owner: &str, name: &str) -> Result<Clips> {
    let a = asset(ctx, name)?;
    let backup = owner_backup(ctx, owner, &a.path);
    let proof = receipt_path(ctx, owner, name);
    if backup.is_none() && !proof.try_exists()? {
        return Ok(Clips::new());
    }
    let live = fs::read(&a.path)?;
    if let Some(row) = saved(ctx, owner, name, &live)? {
        return compare(row.slots, &live);
    }
    if let Some(path) = backup {
        let bytes = fs::read(path)?;
        if live != bytes {
            return compare(baseline(&bytes)?, &live);
        }
    } else {
        bail!("卡牌 {owner} 的语音文件已变化且原始备份缺失，请重新保存语音");
    }
    Ok(Clips::new())
}

// Only list/export paths can use a receipt. Never pass a receipt to restore or pause.
pub(super) fn supplement(
    ctx: &AtelierContext,
    rows: &mut Vec<Record>,
    only: Option<&BTreeSet<String>>,
) -> Result<()> {
    let mut owners = BTreeSet::new();
    if !ctx.data_dir.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(&ctx.data_dir)? {
        let entry = entry?;
        let file = entry.file_name();
        let Some(owner) = file
            .to_str()
            .and_then(|f| f.strip_prefix("voice-"))
            .and_then(|f| f.split_once('-'))
            .map(|p| p.0)
        else {
            continue;
        };
        if owner.parse::<i64>().is_ok() && only.is_none_or(|s| s.contains(owner)) {
            owners.insert(owner.to_owned());
        }
    }
    for owner in owners {
        let Some(card) = ctx.cards.iter().find(|c| Some(c.id) == owner.parse().ok()) else {
            continue;
        };
        for name in cards::voice_banks(ctx, card)
            .into_values()
            .collect::<BTreeSet<_>>()
        {
            let backup = receipt_path(ctx, &owner, &name);
            if !backup.is_file() || rows.iter().any(|r| r.name == name && r.owner == owner) {
                continue;
            }
            let Some(a) = ctx.assets.get(&name) else {
                continue;
            };
            if a.path.is_file()
                && saved(ctx, &owner, &name, &fs::read(&a.path)?)
                    .ok()
                    .flatten()
                    .is_some()
            {
                rows.push(Record {
                    owner: owner.clone(),
                    name,
                    backup,
                });
            }
        }
    }
    Ok(())
}

pub fn expected(ctx: &AtelierContext, owner: &str) -> Result<BTreeSet<(String, MediaKey)>> {
    let card = ctx
        .cards
        .iter()
        .find(|c| Some(c.id) == owner.parse().ok())
        .context("未知卡牌")?;
    let mut keys = BTreeSet::new();
    let names = cards::voice_banks(ctx, card)
        .into_values()
        .collect::<BTreeSet<_>>();
    for name in crate::resource_watch::watched_audio(ctx, owner) {
        ensure!(
            names.contains(&name)
                && ctx.assets.get(&name).is_some_and(|a| a.path.is_file()
                    && (owner_backup(ctx, owner, &a.path).is_some()
                        || receipt_path(ctx, owner, &name).is_file())),
            "卡牌 {owner} 有语音改动记录，但当前缺少对应语音或原始记录，请核对后重新保存"
        );
    }
    for name in names {
        let Some(a) = ctx.assets.get(&name) else {
            continue;
        };
        if !a.path.is_file()
            && !receipt_path(ctx, owner, &name).exists()
            && owner_backup(ctx, owner, &a.path).is_none()
        {
            continue;
        }
        for key in changes(ctx, owner, &name)?.into_keys() {
            keys.insert((name.clone(), key));
        }
    }
    Ok(keys)
}
