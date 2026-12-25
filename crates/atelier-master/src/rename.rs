//! 卡名与召唤物名的作用域由引用关系和指定标签限定。
use crate::{master_memory::MasterMemory, schema::*, Error, Result};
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

pub fn rename_card(
    data: &[u8],
    cid: i64,
    title: &str,
    original_title: Option<&str>,
) -> Result<Vec<u8>> {
    let title = validate(title)?;
    let master = MasterMemory::parse(data)?;
    let mut rows = MasterTextLabel::read(&master)?;
    let texts = CardText::read(&master)?;
    let cards: HashMap<_, _> = CardMaster::read(&master)?
        .into_iter()
        .map(|c| (c.id, c.text))
        .collect();
    let key = name_key(&texts, &rows, cid, cards.get(&cid).copied().unwrap_or(cid));
    let index = rows
        .iter()
        .position(|r| r.key == key)
        .ok_or(Error::Rename("找不到游戏中的卡名记录"))?;
    let old = rows[index].text.clone();
    let aliases: BTreeSet<_> = [Some(old.as_str()), original_title]
        .into_iter()
        .flatten()
        .filter(|&n| !n.is_empty() && n != title)
        .collect();
    if aliases.is_empty() {
        return Ok(data.to_vec());
    }
    let labels: HashMap<_, _> = rows.iter().map(|r| (&r.key, r.text.as_str())).collect();
    let texts: HashMap<_, _> = texts.into_iter().map(|t| (t.id, t)).collect();
    let text_for = |id: &i64| cards.get(id).and_then(|key| texts.get(key));
    let mut owners = BTreeMap::new();
    let mut references = HashMap::new();
    for base in BaseCardMaster::read(&master)? {
        let linked: BTreeSet<_> = base
            .catalog_links()
            .chain(base.references.iter().copied())
            .collect();
        if !linked.contains(&cid) {
            continue;
        }
        let other: BTreeSet<_> = linked
            .iter()
            .filter(|&&id| id != cid)
            .filter_map(text_for)
            .filter_map(|t| labels.get(&t.name).copied())
            .collect();
        let unique: Vec<_> = aliases
            .difference(&other)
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
        owners.insert(base.id, pattern);
        if let Some(text) = text_for(&base.id) {
            references.insert(text.description.clone(), base.id);
        }
    }
    for skill in SkillMaster::read(&master)? {
        if owners.contains_key(&skill.owner) {
            references.insert(format!("SSL_{}", skill.id), skill.owner);
        }
    }
    for row in &mut rows {
        if let Some(owner) = references.get(&row.key) {
            row.text = owners[owner]
                .replace_all(&row.text, |m: &Captures<'_>| {
                    format!("{}{}{}", &m[1], title, &m[2])
                })
                .into_owned();
        }
    }
    rows[index].text = title.to_owned();
    write_text_labels(&master, rows)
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
        let edited = MasterMemory::parse(&data).unwrap();
        let mut labels = MasterTextLabel::read(&edited).unwrap();
        labels
            .iter_mut()
            .find(|l| l.key == "CN_99000001")
            .unwrap()
            .text = "测试随从".into();
        let ambiguous = write_text_labels(&edited, labels).unwrap();
        let changed = rename_card(&ambiguous, CARD, "新卡", None).unwrap();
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
