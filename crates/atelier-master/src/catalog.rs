//! 卡库保留每条原始记录，展示时仅筛选 catalog_hidden=false。
use crate::{master_memory::MasterMemory, schema::*, Result};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardEntry {
    pub id: i64,
    #[serde(skip)]
    pub printing_id: Option<i64>,
    pub pack: String,
    pub pack_id: i64,
    pub name: String,
    pub typ: i64,
    pub job: i64,
    pub cost: i64,
    pub rar: i64,
    pub art: String,
    pub evo: String,
    pub voice: String,
    pub links: Vec<(i64, String)>,
    pub actions: BTreeMap<String, String>,
    pub catalog_stats: [Value; 4],
    pub catalog_rules: String,
    pub catalog_ids: Vec<i64>,
    pub catalog_packs: Vec<String>,
    pub catalog_names: Vec<String>,
    pub catalog_hidden: bool,
}

// Python json.dumps(..., ensure_ascii=False) 使用逗号加空格分隔，空格参与哈希。
fn rule_hash(rules: &[(&str, &str)]) -> Result<String> {
    let mut parts = Vec::new();
    for (key, text) in rules {
        parts.push(format!(
            "[{}, {}]",
            serde_json::to_string(key)?,
            serde_json::to_string(text)?
        ));
    }
    Ok(format!(
        "{:x}",
        Sha256::digest(format!("[{}]", parts.join(", ")))
    ))
}

pub fn load_catalog(master_bytes: &[u8]) -> Result<Vec<CardEntry>> {
    let master = MasterMemory::parse(master_bytes)?;
    let labels: BTreeMap<_, _> = MasterTextLabel::read(&master)?
        .into_iter()
        .map(|r| (r.key, r.text))
        .collect();
    let texts: HashMap<_, _> = CardText::read(&master)?
        .into_iter()
        .map(|r| (r.id, r.name))
        .collect();
    let mut rules = HashMap::<i64, Vec<(&str, &str)>>::new();
    for (key, text) in &labels {
        if let Some((id, suffix)) = key.strip_prefix("SD_").and_then(|s| s.split_once('_')) {
            if !suffix.is_empty()
                && !suffix.contains('\n')
                && id.bytes().all(|b| b.is_ascii_digit())
            {
                if let Ok(id) = id.parse() {
                    rules.entry(id).or_default().push((suffix, text));
                }
            }
        }
    }
    for rules in rules.values_mut() {
        rules.sort_unstable();
    }
    let cards: HashMap<_, _> = CardMaster::read(&master)?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let resources: HashMap<_, _> = CardResourceMaster::read(&master)?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let resource = |id: &i64| cards.get(id).and_then(|c| resources.get(&c.resource));
    let art = |id: &i64| {
        resource(id)
            .map(CardResourceMaster::art_name)
            .unwrap_or_default()
    };
    let mut entries = Vec::new();
    for base in BaseCardMaster::catalog_rows(&master, &cards)? {
        let id = base.id;
        let Some(card) = cards.get(&id) else { continue };
        let pack_id = card.pack;
        let name = labels
            .get(
                texts
                    .get(&card.text)
                    .map(String::as_str)
                    .unwrap_or_default(),
            )
            .or_else(|| labels.get(&format!("CN_{id}")))
            .cloned()
            .unwrap_or_else(|| id.to_string());
        let linked = base.catalog_links().chain([id]).collect::<BTreeSet<_>>();
        entries.push(CardEntry {
            id,
            printing_id: (card.base != id && pack_id < 80000).then_some(id),
            pack_id,
            name,
            pack: labels
                .get(&format!("CPN_{pack_id}"))
                .cloned()
                .unwrap_or_else(|| format!("卡组编号 {pack_id}")),
            typ: base.typ,
            job: base.job,
            cost: base.cost,
            rar: base.rar,
            art: art(&id),
            evo: art(&card.pair),
            voice: resource(&id).map(|r| r.voice.clone()).unwrap_or_default(),
            links: linked
                .into_iter()
                .filter(|j| cards.contains_key(j))
                .map(|j| (j, art(&j)))
                .collect(),
            actions: BTreeMap::new(),
            catalog_stats: base.stats,
            catalog_rules: rule_hash(
                rules
                    .get(&id)
                    .or_else(|| rules.get(&card.base))
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            )?,
            catalog_ids: vec![],
            catalog_packs: vec![],
            catalog_names: vec![],
            catalog_hidden: false,
        });
    }
    update_catalog(&mut entries);
    Ok(entries)
}

pub fn update_catalog(cards: &mut [CardEntry]) {
    let mut icons = Vec::new();
    let mut groups = HashMap::<Value, Vec<usize>>::new();
    for (i, c) in cards.iter_mut().enumerate() {
        c.catalog_ids = vec![c.id];
        c.catalog_names = vec![c.name.clone()];
        c.catalog_packs = vec![c.pack.clone()];
        c.catalog_hidden = true;
        if matches!(c.typ, 5..=7) {
            icons.push(i);
            continue;
        }
        let key = json!([
            c.printing_id,
            c.name,
            c.typ,
            c.job,
            c.cost,
            c.rar,
            c.art,
            c.evo,
            c.voice,
            c.catalog_stats,
            c.catalog_rules
        ]);
        groups.entry(key).or_default().push(i);
    }
    for group in groups.values() {
        let &primary = group
            .iter()
            .min_by_key(|&&i| (cards[i].pack_id >= 80000, cards[i].id))
            .unwrap();
        let card = &cards[primary];
        let mut ids = Vec::new();
        let mut packs = Vec::new();
        let mut names = vec![card.name.clone()];
        for &i in group {
            if !ids.contains(&cards[i].id) {
                ids.push(cards[i].id);
            }
            if !packs.contains(&cards[i].pack) {
                packs.push(cards[i].pack.clone());
            }
        }
        for &i in &icons {
            let icon = &cards[i];
            if icon.art == card.art || card.links.iter().any(|(id, _)| *id == icon.id) {
                if !ids.contains(&icon.id) {
                    ids.push(icon.id);
                }
                names.push(icon.name.clone());
            }
        }
        let card = &mut cards[primary];
        card.catalog_hidden = false;
        card.catalog_ids = ids;
        card.catalog_names = names;
        card.catalog_packs = packs;
    }
}

fn named(names: &BTreeMap<String, String>, id: &str) -> String {
    if let Some(name) = names.get(id) {
        return name.clone();
    }
    let mut key = id;
    for _ in 0..2 {
        key = key
            .char_indices()
            .next_back()
            .map(|(i, _)| &key[..i])
            .unwrap_or_default();
        if let Some(name) = names.get(key) {
            return format!("{name}（{id}）");
        }
    }
    format!("{id}（{id}）")
}

pub fn voice_label(
    event: &str,
    voice: &str,
    title: &str,
    card_names: &BTreeMap<String, String>,
) -> String {
    let Some(rest) = event.strip_prefix(&format!("Play_{voice}_")) else {
        return title.into();
    };
    let parts: Vec<_> = rest.split('_').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return title.into();
    }
    let (kind, parts) = parts.split_first().unwrap();
    if matches!(*kind, "7" | "8" | "9" | "11") {
        let ids = parts
            .iter()
            .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
            .map(|s| named(card_names, s))
            .collect::<Vec<_>>();
        return if ids.is_empty() {
            title.into()
        } else {
            format!("{title} · 联动 {}", ids.join(" 与 "))
        };
    }
    let mut out = if parts.contains(&"sp") {
        "超进化时"
    } else {
        title
    }
    .to_owned();
    let mut iter = parts.iter().copied().peekable();
    while let Some(part) = iter.next() {
        let text = match part {
            "sp" | "evo" | "token" => continue,
            "enh" => "增强".into(),
            s if s.starts_with("enh") => format!("增强 {}", &s[3..]),
            s if s.starts_with("mode") => format!("模式 {}", &s[4..]),
            "skill" if iter.peek().is_some() => {
                format!("联动 {}", named(card_names, iter.next().unwrap()))
            }
            "lottery" if iter.peek().is_some() => format!("抽选 {}", iter.next().unwrap()),
            "super" if iter.next_if_eq(&"sky").is_some() => "超级天空".into(),
            "sky" => "天空".into(),
            other => other.to_owned(),
        };
        out.push_str(" · ");
        out.push_str(&text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MASTER;
    #[test]
    fn shared_base_only_adds_the_collectible_group_head() {
        use rmpv::Value as Cell;
        let master = MasterMemory::parse(MASTER).unwrap();
        let mut rows = master.table(CardMaster::TABLE).unwrap();
        let first = rows
            .iter()
            .find(|r| r[0].as_i64() == Some(10734120))
            .unwrap()
            .clone();
        // Even a reprint that reuses the entire art and text must stay selectable.
        for (id, group, state, pack) in [
            (10834120, 10834120, 0, 10008),
            (10834121, 10834120, 1, 10008),
            (70834120, 10834120, 3, 10008),
            (86834120, 86834120, 0, 81001),
        ] {
            let Cell::Array(mut row) = first.clone() else {
                panic!()
            };
            row[CardMaster::ID] = Cell::from(id);
            row[CardMaster::GROUP] = Cell::from(group);
            row[CardMaster::STATE] = Cell::from(state);
            row[CardMaster::PACK] = Cell::from(pack);
            rows.push(Cell::Array(row));
        }
        let mut raw = Vec::new();
        rmpv::encode::write_value(&mut raw, &Cell::Array(rows)).unwrap();
        let data = master.replace_table_block(CardMaster::TABLE, &raw).unwrap();
        let cards = load_catalog(&data).unwrap();
        assert_eq!(cards.len(), 4);
        let print = &cards[3];
        assert_eq!(print.id, 10834120);
        assert_eq!(print.pack_id, 10008);
        assert_eq!(print.name, cards[0].name);
        assert_eq!(print.catalog_stats, cards[0].catalog_stats);
        assert_eq!(print.catalog_rules, cards[0].catalog_rules);
        assert!(!print.catalog_hidden && !cards[0].catalog_hidden);
        assert!(!print.catalog_ids.contains(&cards[0].id));
    }

    #[test]
    fn catalog_primary_icons_and_reset() {
        let mut cards = load_catalog(MASTER).unwrap();
        assert_eq!(cards.len(), 3);
        assert!(cards[2].catalog_hidden);
        assert_eq!(cards[0].voice, "dx_fixture");
        assert_eq!(
            cards[0].catalog_stats,
            json!([[], 2, 2, 0]).as_array().unwrap().as_slice()
        );
        let mut internal = cards[0].clone();
        internal.id = 1;
        internal.pack_id = 80000;
        internal.pack = "模式".into();
        let mut normal = cards[0].clone();
        normal.id = 2;
        normal.links.push((cards[2].id, String::new()));
        cards.extend([internal, normal]);
        update_catalog(&mut cards);
        update_catalog(&mut cards);
        assert!(cards[0].catalog_hidden && cards[3].catalog_hidden && !cards[4].catalog_hidden);
        assert_eq!(cards[4].catalog_packs, ["测试卡包", "模式"]);
        assert_eq!(cards[4].catalog_ids, [10734120, 1, 2, 99000001]);
        assert_eq!(cards[4].catalog_names, ["测试随从", "测试纹章"]);
        cards[0].catalog_rules.clear();
        update_catalog(&mut cards);
        assert!(!cards[0].catalog_hidden);
    }
    #[test]
    fn voice_suffixes() {
        let names = BTreeMap::from([("123".into(), "随从".into())]);
        let label = |s| voice_label(s, "dx_x", "攻击时", &names);
        assert_eq!(label("Play_dx_x_1"), "攻击时");
        assert_eq!(
            label("Play_dx_x_11_123_12399_4"),
            "攻击时 · 联动 随从 与 随从（12399） 与 4（4）"
        );
        assert_eq!(
            label("Play_dx_x_1_sp_enh2_evo_mode3_skill_123_lottery_4_super_sky_token_sky"),
            "超进化时 · 增强 2 · 模式 3 · 联动 随从 · 抽选 4 · 超级天空 · 天空"
        );
    }
}
