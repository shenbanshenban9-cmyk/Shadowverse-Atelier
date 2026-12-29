//! 卡名与召唤物名的作用域由引用关系和指定标签限定。
use crate::{
    catalog::{load_catalog, CardEntry},
    master_memory::MasterMemory,
    schema::*,
    Error, Result,
};
use regex::{Captures, Regex};
use rmpv::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const SUMMON: &str = "ENT_107341200";
const SUMMON_ALT: &str = "ENT_107341250";
const SUMMON_REFERENCES: [&str; 5] = [
    "SD_10734120_01",
    "SD_86534930_01",
    "SSL_107341205",
    "SSL_865349302",
    "CN_86534930",
];

fn validate(title: &str) -> Result<&str> {
    if title.trim().is_empty()
        || title.chars().count() > 60
        || title.chars().any(|c| "<>『』".contains(c) || c < ' ')
    {
        return Err(Error::Rename("请输入 1–60 个字符的单行名称，不含 <>『』"));
    }
    Ok(title.trim())
}
fn name_key(texts: &[CardText], labels: &[MasterTextLabel], cid: i64, text_id: i64) -> String {
    texts
        .iter()
        .rev()
        .find(|t| t.id == text_id)
        .filter(|t| labels.iter().any(|l| l.key == t.name))
        .map(|t| t.name.clone())
        .unwrap_or_else(|| format!("CN_{cid}"))
}
fn text_id(master: &MasterMemory<'_>, cid: i64) -> Result<i64> {
    Ok(CardMaster::read(master)?
        .into_iter()
        .find(|c| c.id == cid)
        .map(|c| c.text)
        .unwrap_or(cid))
}
pub fn card_name_key(data: &[u8], cid: i64) -> Result<String> {
    let master = MasterMemory::parse(data)?;
    Ok(name_key(
        &CardText::read(&master)?,
        &MasterTextLabel::read(&master)?,
        cid,
        text_id(&master, cid)?,
    ))
}
pub fn card_name(data: &[u8], cid: i64) -> Result<String> {
    let master = MasterMemory::parse(data)?;
    let labels = MasterTextLabel::read(&master)?;
    let key = name_key(
        &CardText::read(&master)?,
        &labels,
        cid,
        text_id(&master, cid)?,
    );
    Ok(labels
        .into_iter()
        .rev()
        .find(|l| l.key == key)
        .map(|l| l.text)
        .unwrap_or_else(|| cid.to_string()))
}

/// The 81002 copy and the 90000 token may have distinct CN_ labels. Do not
/// derive this relation from a displayed name, a mutable skill description or
/// catalog_ids (which also contains crests, icons and ordinary reprints).
pub fn token_name_peers(cards: &[CardEntry]) -> HashMap<i64, i64> {
    let mut by_art = HashMap::<&str, Vec<&CardEntry>>::new();
    for card in cards {
        if matches!(card.pack_id, 81002 | 90000)
            && (1..=4).contains(&card.typ)
            && !card.art.is_empty()
        {
            by_art.entry(&card.art).or_default().push(card);
        }
    }
    let mut pairs = HashMap::new();
    for rows in by_art.values() {
        let &[a, b] = rows.as_slice() else { continue };
        let (token, copy) = if a.pack_id == 90000 { (a, b) } else { (b, a) };
        if token.pack_id == 90000
            && copy.pack_id == 81002
            && token.art == format!("{}0", token.id)
            && !token.evo.is_empty()
            && token.evo != "0"
            && token.evo == copy.evo
            && token.voice == copy.voice
            && token.typ == copy.typ
            && token.cost == copy.cost
            && token.job == copy.job
            && token.rar == copy.rar
            && token.catalog_stats == copy.catalog_stats
        {
            pairs.insert(copy.id, token.id);
            pairs.insert(token.id, copy.id);
        }
    }
    pairs
}

pub fn rename_card(
    data: &[u8],
    cid: i64,
    title: &str,
    original_title: Option<&str>,
) -> Result<Vec<u8>> {
    rename_in_order(data, [(cid, title, original_title)])
}

/// Apply the same scoped replacements as successive rename_card(..., None)
/// calls. The caller's order matters for shared labels, aliases and conflicts.
pub fn rename_cards(data: &[u8], changes: &[(i64, String)]) -> Result<Vec<u8>> {
    rename_in_order(
        data,
        changes
            .iter()
            .map(|(id, title)| (*id, title.as_str(), None)),
    )
}

fn rename_in_order<'a>(
    data: &[u8],
    changes: impl IntoIterator<Item = (i64, &'a str, Option<&'a str>)>,
) -> Result<Vec<u8>> {
    let mut changes = changes.into_iter().peekable();
    let Some((_, first, _)) = changes.peek() else {
        return Ok(data.to_vec());
    };
    validate(first)?;
    let master = MasterMemory::parse(data)?;
    let mut rows = MasterTextLabel::read(&master)?;
    let texts: HashMap<_, _> = CardText::read(&master)?
        .into_iter()
        .map(|t| (t.id, t))
        .collect();
    let card_rows = CardMaster::read(&master)?;
    let cards: HashMap<_, _> = card_rows.iter().map(|c| (c.id, c.text)).collect();
    let token_heads: HashMap<_, _> = card_rows
        .iter()
        .filter(|c| matches!(c.pack, 81002 | 90000) && cards.get(&c.base) == Some(&c.text))
        .map(|c| (c.id, c.base))
        .collect();
    let mut peers = None;
    // Label keys never change. The first occurrence is renamed, the last one
    // supplies a linked card's name, and all matching descriptions are edited.
    let mut positions = HashMap::<String, Vec<usize>>::new();
    for (index, label) in rows.iter().enumerate() {
        positions.entry(label.key.clone()).or_default().push(index);
    }
    let text_for = |id: &i64| cards.get(id).and_then(|key| texts.get(key));
    let mut bases: Option<Vec<(i64, BTreeSet<i64>)>> = None;
    let mut skills = None;
    let mut changed = false;
    for (cid, title, original_title) in changes {
        let title = validate(title)?;
        // A previous version can already have changed one side. A save of
        // that very same title must still reach the other label and its links.
        let mut targets = BTreeSet::from([cid]);
        if let Some(&head) = token_heads.get(&cid) {
            if peers.is_none() {
                peers = Some(token_name_peers(&load_catalog(data)?));
            }
            if let Some(&other) = peers.as_ref().and_then(|p| p.get(&head)) {
                targets.extend([head, other]);
            }
        }
        let mut indices = BTreeSet::new();
        for id in &targets {
            let text_id = cards.get(id).unwrap_or(id);
            let index = texts
                .get(text_id)
                .and_then(|t| positions.get(&t.name))
                .or_else(|| positions.get(&format!("CN_{id}")))
                .ok_or(Error::Rename("找不到游戏中的卡名记录"))?[0];
            indices.insert(index);
        }
        let aliases: BTreeSet<String> = indices
            .iter()
            .map(|&i| rows[i].text.as_str())
            .chain(original_title)
            .filter(|&n| !n.is_empty() && n != title)
            .map(str::to_owned)
            .collect();
        if aliases.is_empty() {
            continue;
        }
        // Delay these reads for no-op edits, just like the single-card path.
        if bases.is_none() {
            bases = Some(
                BaseCardMaster::read(&master)?
                    .into_iter()
                    .map(|base| {
                        let links = base
                            .catalog_links()
                            .chain(base.references.iter().copied())
                            .collect();
                        (base.id, links)
                    })
                    .collect(),
            );
        }
        let mut owners = BTreeMap::new();
        let mut references = HashMap::new();
        for (base, linked) in bases.iter().flatten() {
            if linked.is_disjoint(&targets) {
                continue;
            }
            let other: BTreeSet<_> = linked
                .iter()
                .filter(|id| !targets.contains(id))
                .filter_map(text_for)
                .filter_map(|t| positions.get(&t.name)?.last())
                .map(|&i| rows[i].text.as_str())
                .collect();
            let unique: Vec<_> = aliases
                .iter()
                .filter(|name| !other.contains(name.as_str()))
                .map(|name| regex::escape(name))
                .collect();
            if unique.is_empty() {
                continue;
            }
            if other.contains(title) {
                return Err(Error::Rename(
                    "部分效果说明同时引用了这个名字，请使用不同的名称",
                ));
            }
            let pattern = Regex::new(&format!(
                r"(『(?:<color=[^>]+>)?)(?:{})((?:</color>)?』)",
                unique.join("|")
            ))?;
            owners.insert(*base, pattern);
            if let Some(text) = text_for(base) {
                references.insert(text.description.clone(), *base);
            }
        }
        if skills.is_none() {
            skills = Some(SkillMaster::read(&master)?);
        }
        for skill in skills.iter().flatten() {
            if owners.contains_key(&skill.owner) {
                references.insert(format!("SSL_{}", skill.id), skill.owner);
            }
        }
        for (key, owner) in references {
            for &i in positions.get(&key).into_iter().flatten() {
                rows[i].text = owners[&owner]
                    .replace_all(&rows[i].text, |m: &Captures<'_>| {
                        format!("{}{}{}", &m[1], title, &m[2])
                    })
                    .into_owned();
            }
        }
        for index in indices {
            rows[index].text = title.to_owned();
        }
        changed = true;
    }
    if changed {
        write_text_labels(&master, rows)
    } else {
        Ok(data.to_vec())
    }
}

pub fn summon_name(data: &[u8]) -> Result<String> {
    MasterTextLabel::read(&MasterMemory::parse(data)?)?
        .into_iter()
        .rev()
        .find(|l| l.key == SUMMON)
        .map(|l| l.text)
        .ok_or(Error::Rename("找不到召唤物名称"))
}
pub fn rename_summon(data: &[u8], title: &str) -> Result<Vec<u8>> {
    let title = validate(title)?;
    let master = MasterMemory::parse(data)?;
    let mut rows = MasterTextLabel::read(&master)?;
    let old = rows
        .iter()
        .find(|l| l.key == SUMMON)
        .ok_or(Error::Rename("找不到召唤物名称"))?
        .text
        .clone();
    for row in &mut rows {
        match row.key.as_str() {
            SUMMON | SUMMON_ALT => row.text = title.to_owned(),
            key if SUMMON_REFERENCES.contains(&key) => row.text = row.text.replace(&old, title),
            _ => (),
        }
    }
    write_text_labels(&master, rows)
}

pub fn write_text_labels(master: &MasterMemory<'_>, rows: Vec<MasterTextLabel>) -> Result<Vec<u8>> {
    let labels = Value::Array(
        rows.into_iter()
            .map(|l| Value::Array(vec![l.key.into(), l.text.into()]))
            .collect(),
    );
    let mut raw = Vec::new();
    rmpv::encode::write_value(&mut raw, &labels)?;
    master.replace_table_block(MasterTextLabel::TABLE, &raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MASTER;
    const CARD: i64 = 10734120;

    #[test]
    fn token_pairs_ignore_user_titles_but_require_unique_identical_resources() {
        let mut token = load_catalog(MASTER).unwrap().remove(0);
        token.pack_id = 90000;
        token.art = format!("{}0", token.id);
        token.evo = format!("{}1", token.id);
        let mut copy = token.clone();
        copy.pack_id = 81002;
        copy.id = 86204130;
        copy.name = "previously renamed".into();
        copy.catalog_rules.clear();
        let pairs = token_name_peers(&[token.clone(), copy.clone()]);
        assert_eq!(pairs[&token.id], copy.id);
        assert_eq!(pairs[&copy.id], token.id);
        let mut extra = copy.clone();
        extra.id += 1;
        assert!(token_name_peers(&[token.clone(), copy.clone(), extra]).is_empty());
        for mut other in [copy.clone(), token.clone()] {
            other.pack_id = 10001;
            assert!(token_name_peers(&[token.clone(), other]).is_empty());
        }
        let invalid = [
            CardEntry {
                typ: 5,
                ..copy.clone()
            },
            CardEntry {
                cost: copy.cost + 1,
                ..copy.clone()
            },
            CardEntry {
                voice: "other".into(),
                ..copy.clone()
            },
            CardEntry {
                evo: "".into(),
                ..copy
            },
        ];
        for other in invalid {
            assert!(token_name_peers(&[token.clone(), other]).is_empty());
        }
    }

    fn sequential(data: &[u8], changes: &[(i64, String)]) -> Result<Vec<u8>> {
        changes
            .iter()
            .try_fold(data.to_vec(), |bytes, (cid, title)| {
                rename_card(&bytes, *cid, title, None)
            })
    }

    #[test]
    fn batch_matches_sequential_references_and_repeated_names() {
        let edits = [
            (CARD, " 第一张 ".to_owned()),
            (99000001, "第二张".to_owned()),
            (CARD, "新$1(名)".to_owned()),
            (CARD, "新$1(名)".to_owned()),
            (CARD, "最后的名称".to_owned()),
        ];
        let result = rename_cards(MASTER, &edits).unwrap();
        assert_eq!(result, sequential(MASTER, &edits).unwrap());
        assert_eq!(card_name(&result, CARD).unwrap(), "最后的名称");
        assert_eq!(rename_cards(MASTER, &[]).unwrap(), MASTER);
        assert_eq!(
            rename_cards(MASTER, &[(CARD, "测试随从".into())]).unwrap(),
            MASTER
        );
    }

    #[test]
    fn batch_stops_at_the_first_invalid_edit() {
        for bad in [(CARD, "<bad>"), (777, "缺失")] {
            let edits = [
                (CARD, "第一项".to_owned()),
                (bad.0, bad.1.to_owned()),
                (CARD, "".to_owned()),
            ];
            let expected = sequential(MASTER, &edits).unwrap_err().to_string();
            assert_eq!(
                rename_cards(MASTER, &edits).unwrap_err().to_string(),
                expected
            );
        }
        assert!(rename_cards(b"bad table", &[(CARD, "正常名字".into())]).is_err());
    }
    #[test]
    fn linked_descriptions_color_and_summon() {
        let renamed = rename_card(MASTER, CARD, " 新$1(名) ", None).unwrap();
        assert_eq!(card_name(&renamed, CARD).unwrap(), "新$1(名)");
        let renamed = rename_card(&renamed, CARD, "改名后的随从", Some("测试随从")).unwrap();
        let result = rename_summon(&renamed, "蓝纸偶").unwrap();
        assert_eq!(summon_name(&result).unwrap(), "蓝纸偶");
        let golden: serde_json::Value = serde_json::from_str(include_str!(
            "../../../shared/fixtures/generated/golden.json"
        ))
        .unwrap();
        let rows = MasterTextLabel::read(&MasterMemory::parse(&result).unwrap()).unwrap();
        for (key, want) in golden["master"]["renamed_labels"].as_object().unwrap() {
            assert_eq!(&rows.iter().find(|l| &l.key == key).unwrap().text, want);
        }
    }
    #[test]
    fn ambiguous_and_conflicting_names() {
        let master = MasterMemory::parse(MASTER).unwrap();
        let mut bases = master.table(BaseCardMaster::TABLE).unwrap();
        for base in &mut bases {
            let Value::Array(row) = base else { panic!() };
            if row[BaseCardMaster::ID].as_i64() == Some(86534930) {
                row[BaseCardMaster::REFERENCES] = Value::Array(vec![99000001.into()]);
            }
        }
        let mut raw = Vec::new();
        rmpv::encode::write_value(&mut raw, &Value::Array(bases)).unwrap();
        let data = master
            .replace_table_block(BaseCardMaster::TABLE, &raw)
            .unwrap();
        assert!(rename_card(&data, CARD, "测试纹章", None).is_err());
        let conflict = [(99000001, "新纹章".into()), (CARD, "新纹章".into())];
        assert_eq!(
            rename_cards(&data, &conflict).unwrap_err().to_string(),
            sequential(&data, &conflict).unwrap_err().to_string()
        );
        let edited = MasterMemory::parse(&data).unwrap();
        let mut labels = MasterTextLabel::read(&edited).unwrap();
        labels
            .iter_mut()
            .find(|l| l.key == "CN_99000001")
            .unwrap()
            .text = "测试随从".into();
        let ambiguous = write_text_labels(&edited, labels).unwrap();
        let changed = rename_card(&ambiguous, CARD, "新卡", None).unwrap();
        let edits = [(CARD, "新卡".into()), (99000001, "另一个名字".into())];
        assert_eq!(
            rename_cards(&ambiguous, &edits).unwrap(),
            sequential(&ambiguous, &edits).unwrap()
        );
        let rows = MasterTextLabel::read(&MasterMemory::parse(&changed).unwrap()).unwrap();
        assert!(rows
            .iter()
            .any(|r| r.key == "SD_86534930_01" && r.text.contains("『测试随从』")));
    }
    #[test]
    fn validation_and_no_op() {
        for bad in ["", "   ", "a\nb", "<x>", "『卡』", &"卡".repeat(61)] {
            assert!(rename_card(MASTER, CARD, bad, None).is_err());
            assert!(rename_summon(MASTER, bad).is_err());
        }
        assert_eq!(rename_card(MASTER, CARD, "测试随从", None).unwrap(), MASTER);
        assert_eq!(card_name(MASTER, 777).unwrap(), "777");
        assert_eq!(card_name_key(MASTER, 777).unwrap(), "CN_777");
    }
}
