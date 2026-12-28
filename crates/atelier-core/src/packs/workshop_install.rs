//! A card can combine artwork, voices and other components from different works.
//! Store the last successfully imported version for each component, per game profile.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

type Parts = BTreeSet<String>;
type Ledger = BTreeMap<String, BTreeMap<String, Stamp>>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Stamp {
    id: String,
    #[serde(rename = "modVersion")]
    version: u64,
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_part(part: &str) -> bool {
    matches!(
        part,
        "卡面" | "卡名" | "召唤物" | "战场取景" | "横幅" | "纹章与信仰" | "语音" | "闪卡"
    )
}

#[derive(Serialize)]
pub struct WorkshopSelection {
    stamp: Stamp,
    parts: Option<BTreeMap<String, Parts>>,
}

impl WorkshopSelection {
    pub fn new(id: &str, version: u64, ordered: &[&str], value: Option<&Value>) -> Result<Self> {
        ensure!(valid_id(id) && version > 0, "作品编号或版本无效");
        let parts = match value {
            None => None, // Old clients request the complete package.
            Some(value) => {
                let cards = value.as_object().context("选装卡牌格式无效")?;
                ensure!(
                    !cards.is_empty() && cards.len() <= ordered.len(),
                    "请至少选择一张卡牌"
                );
                let mut selected = BTreeMap::new();
                for (owner, list) in cards {
                    ensure!(ordered.contains(&owner.as_str()), "选装卡牌不属于该作品");
                    let list = list.as_array().context("选装内容格式无效")?;
                    ensure!(!list.is_empty(), "请选择卡牌 {owner} 的改动项");
                    let mut labels = Parts::new();
                    for entry in list {
                        let label = entry.as_str().context("选装改动项无效")?;
                        ensure!(
                            valid_part(label) && labels.insert(label.to_owned()),
                            "选装改动项无效或重复"
                        );
                    }
                    selected.insert(owner.clone(), labels);
                }
                Some(selected)
            }
        };
        Ok(Self {
            stamp: Stamp {
                id: id.to_owned(),
                version,
            },
            parts,
        })
    }

    pub fn count(&self, total: usize) -> usize {
        self.parts.as_ref().map_or(total, BTreeMap::len)
    }

    pub(super) fn includes(&self, owner: &str) -> bool {
        self.parts
            .as_ref()
            .is_none_or(|cards| cards.contains_key(owner))
    }

    pub(super) fn wants(&self, owner: &str, part: &str) -> bool {
        self.parts
            .as_ref()
            .is_none_or(|cards| cards.get(owner).is_some_and(|s| s.contains(part)))
    }

    pub(super) fn annotate(&self, owner: &str, rows: &mut [Value]) -> Result<()> {
        let mut actual = Parts::new();
        for row in rows {
            let part = row["workshopPart"].as_str().context("缺少改动类型")?;
            actual.insert(part.to_owned());
            row["workshop"] = json!(self.stamp);
        }
        if let Some(parts) = &self.parts {
            ensure!(
                parts.get(owner) == Some(&actual),
                "卡牌 {owner} 的选装内容与作品不符，请刷新后重试"
            );
        }
        Ok(())
    }
}

pub(super) fn path(ctx: &AtelierContext) -> PathBuf {
    ctx.data_dir.join("workshop-installed.json")
}

fn read(ctx: &AtelierContext) -> Result<Ledger> {
    let file = path(ctx);
    reject_links(&file)?;
    if !file.try_exists()? {
        return Ok(Ledger::new());
    }
    ensure!(file.metadata()?.len() <= 16 << 20, "创意工坊安装记录过大");
    serde_json::from_slice(&fs::read(file)?).context("创意工坊安装记录损坏")
}

pub fn workshop_installed(ctx: &AtelierContext) -> Result<Value> {
    let mut by_work = BTreeMap::<String, BTreeMap<String, BTreeMap<String, u64>>>::new();
    for (owner, components) in read(ctx)? {
        for (part, stamp) in components {
            by_work
                .entry(stamp.id)
                .or_default()
                .entry(owner.clone())
                .or_default()
                .insert(part, stamp.version);
        }
    }
    let items: Vec<_> = by_work.into_iter().map(|(id, versions)| {
        let selection: BTreeMap<_, _> = versions.iter().map(|(owner, parts)| (owner, parts.keys().collect::<Vec<_>>())).collect();
        let version = versions.values().flat_map(|parts| parts.values()).min().copied();
        json!({"id":id,"modVersion":version,"cardIds":versions.keys().collect::<Vec<_>>(),"selection":selection,"versions":versions})
    }).collect();
    Ok(json!({"items":items}))
}

pub(super) fn snapshot(ctx: &AtelierContext, key: &str) -> Result<Value> {
    Ok(json!(read(ctx)?.get(key)))
}

// Local switches restore precisely this card's component ownership. Network
// imports still go through stage(), which rejects stale workshop revisions.
pub(super) fn restore_snapshot(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    key: &str,
    value: &Value,
) -> Result<()> {
    let mut ledger = read(ctx)?;
    if value.is_null() {
        if ledger.remove(key).is_none() {
            return Ok(());
        }
    } else {
        let parts: BTreeMap<String, Stamp> = serde_json::from_value(value.clone())?;
        ensure!(
            parts
                .iter()
                .all(|(part, stamp)| valid_part(part) && valid_id(&stamp.id) && stamp.version > 0),
            "本地版本的工坊记录无效"
        );
        ledger.insert(key.to_owned(), parts);
    }
    tx.put(path(ctx), serde_json::to_vec(&ledger)?)
}

pub(super) fn stage(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    rows: &[Value],
    selected: &BTreeSet<String>,
) -> Result<()> {
    let Some(first) = rows.iter().find_map(|row| row.get("workshop")) else {
        return Ok(());
    };
    let stamp: Stamp = serde_json::from_value(first.clone()).context("作品版本无效")?;
    ensure!(valid_id(&stamp.id) && stamp.version > 0, "作品版本无效");
    let mut ledger = read(ctx)?;
    for row in rows {
        ensure!(&row["workshop"] == first, "作品版本不一致");
        let owner = row["owner"].as_str().context("缺少卡牌编号")?;
        if !selected.contains(owner) {
            continue;
        }
        let part = row["workshopPart"]
            .as_str()
            .filter(|s| valid_part(s))
            .context("选装改动项无效")?;
        let parts = ledger.entry(owner.to_owned()).or_default();
        // Android represents the linked summon and card title as one edit.
        if row["kind"] == "summon-name" && part == "卡名" {
            parts.remove("召唤物");
        }
        if let Some(old) = parts.get(part) {
            ensure!(
                old.id != stamp.id || old.version <= stamp.version,
                "卡牌 {owner} 的{part}已安装更新版本，请重新下载"
            );
        }
        parts.insert(part.to_owned(), stamp.clone());
    }
    tx.put(path(ctx), serde_json::to_vec(&ledger)?)
}

pub(super) fn forget(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    owners: &BTreeSet<String>,
) -> Result<()> {
    if !owners.is_empty() && path(ctx).is_file() {
        let mut ledger = read(ctx)?;
        let count = ledger.len();
        ledger.retain(|owner, _| !owners.contains(owner));
        if count != ledger.len() {
            tx.put(path(ctx), serde_json::to_vec(&ledger)?)?;
        }
    }
    Ok(())
}
