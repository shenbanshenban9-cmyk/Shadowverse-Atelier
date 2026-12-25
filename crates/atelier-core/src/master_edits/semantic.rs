//! Pure transformations for the four journal entry kinds.
use super::{EditKind, MasterEditEntry};
use crate::{AtelierContext, Result};
use anyhow::{ensure, Context};
use atelier_master::{
    battle_field::{self, Coordinates, FieldEdit, Target},
    catalog::CardEntry,
    master_memory::MasterMemory,
    rename,
    schema::MasterTextLabel,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Lines = BTreeMap<String, String>;
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
fn home_id(owner: &str) -> Option<u64> {
    owner
        .strip_prefix("主界面-")
        .filter(|id| digits(id))?
        .parse()
        .ok()
}
pub fn home_values(data: &[u8], id: u64) -> Result<Lines> {
    let prefix = format!("HomeIllustMessageText_dx_home_{id}_");
    Ok(MasterTextLabel::read(&MasterMemory::parse(data)?)?
        .into_iter()
        .filter_map(|row| {
            let key = row.key.strip_prefix(&prefix)?;
            digits(key).then(|| (key.to_owned(), row.text))
        })
        .collect())
}
pub fn patch_home(data: &[u8], id: u64, changes: &Lines) -> Result<Vec<u8>> {
    ensure!(
        changes
            .iter()
            .all(|(k, v)| digits(k) && v.chars().count() <= 4096),
        "无效的主界面点击台词配置"
    );
    let prefix = format!("HomeIllustMessageText_dx_home_{id}_");
    let master = MasterMemory::parse(data)?;
    let mut rows = MasterTextLabel::read(&master)?;
    let mut found = BTreeSet::new();
    let mut dirty = false;
    for row in &mut rows {
        if let Some(key) = row.key.strip_prefix(&prefix) {
            if let Some(value) = changes.get(key) {
                dirty |= row.text != *value;
                row.text.clone_from(value);
                found.insert(key.to_owned());
            }
        }
    }
    ensure!(
        found.len() == changes.len(),
        "游戏版本中的主界面点击台词记录已变化，请重新替换"
    );
    if dirty {
        Ok(rename::write_text_labels(&master, rows)?)
    } else {
        Ok(data.to_vec())
    }
}

struct Face {
    group: u32,
    art: String,
    target: Target,
}
// Only unevolved faces own editable coordinates. Numeric alternates precede styles.
fn faces(ctx: &AtelierContext, card: &CardEntry) -> Result<Vec<Face>> {
    crate::cards::variant_faces(ctx, card)
        .into_iter()
        .filter(|f| f.state == 0)
        .map(|f| {
            let target = if f.variant == 0 {
                Target::Card(card.id)
            } else {
                Target::Resource(f.resource_id()?)
            };
            Ok(Face {
                group: f.variant,
                art: f.art,
                target,
            })
        })
        .collect()
}

// Python serializes float32 coordinates as their exact double-precision values.
fn coords(data: &[u8], target: Target) -> Result<Value> {
    Ok(json!(battle_field::fields(data, target)?.map(f64::from)))
}
pub(crate) fn differences(
    ctx: &AtelierContext,
    owner: &str,
    old: &[u8],
    new: &[u8],
) -> Result<Vec<MasterEditEntry>> {
    let mut changes = vec![];
    if old == new {
        return Ok(changes);
    }
    let mut add = |kind, before: Value, after: Value, face: Option<Face>| {
        if before != after {
            changes.push(MasterEditEntry {
                owner: owner.to_owned(),
                kind,
                before,
                after,
                group: face.as_ref().map(|f| f.group),
                art: face.map(|f| f.art),
                source_variant: None,
            });
        }
    };
    if let Some(id) = owner.strip_prefix("主战者-") {
        let id = id.parse()?;
        let mut before = crate::leaders::lines(old, id)?;
        let mut after = crate::leaders::lines(new, id)?;
        before.retain(|k, v| after.get(k).is_some_and(|a| a != v));
        after.retain(|k, _| before.contains_key(k));
        add(EditKind::LeaderText, json!(before), json!(after), None);
    } else if let Some(id) = home_id(owner) {
        let mut before = home_values(old, id)?;
        let mut after = home_values(new, id)?;
        before.retain(|k, v| after.get(k).is_some_and(|a| a != v));
        after.retain(|k, _| before.contains_key(k));
        add(EditKind::HomeText, json!(before), json!(after), None);
    } else if let Some(card) = ctx.cards.iter().find(|c| c.id.to_string() == owner) {
        add(
            EditKind::CardName,
            rename::card_name(old, card.id)?.into(),
            rename::card_name(new, card.id)?.into(),
            None,
        );
        if card.id == 10734120 {
            add(
                EditKind::SummonName,
                rename::summon_name(old)?.into(),
                rename::summon_name(new)?.into(),
                None,
            );
        }
        if card.typ == 1 {
            for face in faces(ctx, card)? {
                add(
                    EditKind::Field,
                    coords(old, face.target)?,
                    coords(new, face.target)?,
                    Some(face),
                );
            }
        }
    }
    Ok(changes)
}

enum Binding {
    Card(i64),
    Summon,
    Field(Target),
    Home(u64),
    Leader(u32),
}
impl Binding {
    fn resolve(ctx: &AtelierContext, entry: &MasterEditEntry) -> Result<Self> {
        if entry.kind == EditKind::LeaderText {
            return Ok(Self::Leader(
                entry
                    .owner
                    .strip_prefix("主战者-")
                    .context("主战者编号无效")?
                    .parse()?,
            ));
        }
        if entry.kind == EditKind::HomeText {
            return Ok(Self::Home(home_id(&entry.owner).context("主界面编号无效")?));
        }
        let card = ctx
            .cards
            .iter()
            .find(|c| c.id.to_string() == entry.owner)
            .with_context(|| format!("当前版本缺少卡牌 {}", entry.owner))?;
        match entry.kind {
            EditKind::CardName => Ok(Self::Card(card.id)),
            EditKind::SummonName => {
                ensure!(card.id == 10734120, "召唤物编号无效");
                Ok(Self::Summon)
            }
            EditKind::Field => {
                let art = entry.art.as_deref().context("缺少取景对应卡面")?;
                let face = faces(ctx, card)?
                    .into_iter()
                    .find(|f| f.art == art)
                    .with_context(|| format!("当前版本缺少取景对应卡面 {art}"))?;
                Ok(Self::Field(face.target))
            }
            EditKind::LeaderText | EditKind::HomeText => unreachable!(),
        }
    }
    fn value(&self, data: &[u8], entry: &MasterEditEntry) -> Result<Value> {
        Ok(match *self {
            Self::Card(id) => rename::card_name(data, id)?.into(),
            Self::Summon => rename::summon_name(data)?.into(),
            Self::Field(target) => coords(data, target)?,
            Self::Leader(id) => {
                let keys = entry.after.as_object().context("主战者台词记录无效")?;
                let mut lines = crate::leaders::lines(data, id)?;
                lines.retain(|k, _| keys.contains_key(k));
                ensure!(lines.len() == keys.len(), "主战者台词记录已变化");
                json!(lines)
            }
            Self::Home(id) => {
                let keys = entry.after.as_object().context("主界面台词记录无效")?;
                let mut lines = home_values(data, id)?;
                lines.retain(|k, _| keys.contains_key(k));
                ensure!(lines.len() == keys.len(), "主界面台词记录已变化");
                json!(lines)
            }
        })
    }
    fn apply(
        &self,
        data: &[u8],
        value: &Value,
        guard: Option<&MasterEditEntry>,
    ) -> Result<Vec<u8>> {
        match *self {
            Self::Card(id) => Ok(rename::rename_card(
                data,
                id,
                value.as_str().context("卡名无效")?,
                None,
            )?),
            Self::Summon => Ok(rename::rename_summon(
                data,
                value.as_str().context("召唤物名称无效")?,
            )?),
            Self::Leader(id) => {
                crate::leaders::patch(data, id, &serde_json::from_value(value.clone())?)
            }
            Self::Home(id) => patch_home(data, id, &serde_json::from_value(value.clone())?),
            Self::Field(target) => {
                let parse = |v: &Value| serde_json::from_value::<Coordinates>(v.clone());
                let mut edit = FieldEdit::new(battle_field::fields(data, target)?, parse(value)?);
                let allowed;
                if let (Target::Card(_), Some(entry)) = (target, guard) {
                    allowed = [parse(&entry.before)?, parse(&entry.after)?];
                    edit.compatible = Some(&allowed);
                }
                Ok(battle_field::patch_fields(data, target, &edit)?)
            }
        }
    }
}

pub(super) fn replay(
    ctx: &AtelierContext,
    entry: &mut MasterEditEntry,
    patched: &mut Vec<u8>,
    official: &mut Vec<u8>,
    force: bool,
) -> Result<bool> {
    let binding = Binding::resolve(ctx, entry)?;
    let actual = binding.value(patched, entry)?;
    let guard = (!force).then_some(&*entry);
    if actual == entry.after {
        // Remove existing overlays from the new baseline. Upgrade pre-sharedFields journals.
        let clean = binding.apply(official, &entry.before, None)?;
        let mut repaired = false;
        if matches!(binding, Binding::Field(Target::Card(_))) {
            let data = binding.apply(patched, &entry.after, guard)?;
            repaired = data != *patched;
            *patched = data;
        }
        *official = clean;
        return Ok(repaired);
    }
    ensure!(
        force || actual == entry.before,
        "官方值或其他工具的修改与旧基线不同，需确认后恢复"
    );
    *patched = binding.apply(patched, &entry.after, guard)?;
    entry.before = actual;
    Ok(true)
}
