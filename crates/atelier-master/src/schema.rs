//! 只投影旧版编辑器使用的列，保留未知的尾列兼容性。
use crate::{master_memory::MasterMemory, Error, Result};
use rmpv::Value;
use serde_json::Value as Json;
use std::collections::HashMap;

struct Row<'a> {
    table: &'static str,
    cells: &'a [Value],
}
impl Row<'_> {
    fn error(&self, column: usize) -> Error {
        Error::Column {
            table: self.table,
            column,
        }
    }
    fn get(&self, col: usize) -> Result<&Value> {
        self.cells.get(col).ok_or_else(|| self.error(col))
    }
    fn int(&self, col: usize) -> Result<i64> {
        self.get(col)?.as_i64().ok_or_else(|| self.error(col))
    }
    fn text(&self, col: usize) -> Result<String> {
        self.get(col)?
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| self.error(col))
    }
    fn opt_text(&self, col: usize) -> Result<String> {
        match self.get(col)? {
            Value::Nil => Ok(String::new()),
            value => value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| self.error(col)),
        }
    }
    fn ids(&self, col: usize) -> Result<Vec<i64>> {
        self.get(col)?
            .as_array()
            .ok_or_else(|| self.error(col))?
            .iter()
            .map(|v| v.as_i64().ok_or_else(|| self.error(col)))
            .collect()
    }
    fn json(&self, col: usize) -> Result<Json> {
        Ok(serde_json::to_value(self.get(col)?)?)
    }
}

macro_rules! table {
    ($name:ident, $row:ident, $($field:ident : $ty:ty = $expr:expr),+ $(,)?) => {
        #[derive(Debug, Clone)]
        pub struct $name {
            $(pub $field: $ty),+
        }
        impl $name {
            pub const TABLE: &'static str = stringify!($name);

            pub fn read(master: &MasterMemory<'_>) -> Result<Vec<Self>> {
                master.table(Self::TABLE)?.iter().map(|v| {
                    let $row = Row {
                        table: Self::TABLE,
                        cells: v.as_array().ok_or(Error::Format(concat!(stringify!($name), " 行不是数组")))?,
                    };
                    Ok(Self { $($field: $expr),+ })
                }).collect()
            }
        }
    };
}

table!(BaseCardMaster, r,
    id: i64 = r.int(Self::ID)?,
    typ: i64 = r.int(Self::TYPE)?,
    job: i64 = r.int(Self::JOB)?,
    cost: i64 = r.int(Self::COST)?,
    rar: i64 = r.int(Self::RARITY)?,
    stats: [Json; 4] = [r.json(Self::TRAITS)?, r.json(Self::ATTACK)?, r.json(Self::HP)?, r.json(Self::UNUSED)?],
    links: Vec<i64> = r.ids(Self::LINKS)?,
    secondary: Vec<i64> = r.ids(Self::SECONDARY)?,
    references: Vec<i64> = r.ids(Self::REFERENCES)?,
);
impl BaseCardMaster {
    pub const ID: usize = 0;
    pub const TYPE: usize = 1;
    pub const JOB: usize = 2;
    pub const TRAITS: usize = 3;
    pub const COST: usize = 4;
    pub const ATTACK: usize = 5;
    pub const HP: usize = 6;
    pub const UNUSED: usize = 7;
    pub const RARITY: usize = 8;
    pub const LINKS: usize = 9;
    pub const SECONDARY: usize = 10;
    pub const REFERENCES: usize = 11;
    pub fn catalog_links(&self) -> impl Iterator<Item = i64> + '_ {
        self.links.iter().chain(&self.secondary).copied()
    }

    /// A new printing may have its own CardMaster group but reuse another
    /// printing's stats. Keep the original indices and append only group heads.
    pub fn catalog_rows(
        master: &MasterMemory<'_>,
        cards: &HashMap<i64, CardMaster>,
    ) -> Result<Vec<Self>> {
        let mut rows = Self::read(master)?;
        let bases: HashMap<_, _> = rows.iter().map(|b| (b.id, b)).collect();
        let mut prints = Vec::new();
        for card in cards.values() {
            if card.pack >= 80000
                || card.state != 0
                || card.group != card.id
                || bases.contains_key(&card.id)
            {
                continue;
            }
            if let Some(&base) = bases.get(&card.base) {
                prints.push(Self {
                    id: card.id,
                    ..base.clone()
                });
            }
        }
        prints.sort_by_key(|b| b.id);
        rows.extend(prints);
        Ok(rows)
    }
}

table!(CardMaster, r,
    id: i64 = r.int(Self::ID)?,
    base: i64 = r.int(Self::BASE)?,
    resource: i64 = r.int(Self::RESOURCE)?,
    pack: i64 = r.int(Self::PACK)?,
    text: i64 = r.int(Self::TEXT)?,
    state: i64 = r.int(Self::STATE)?,
    group: i64 = r.int(Self::GROUP)?,
    pair: i64 = r.int(Self::PAIR)?,
);
impl CardMaster {
    pub const ID: usize = 0;
    pub const BASE: usize = 1;
    pub const RESOURCE: usize = 2;
    pub const PACK: usize = 3;
    pub const TEXT: usize = 4;
    pub const STATE: usize = 5;
    pub const GROUP: usize = 6;
    pub const PAIR: usize = 7;
}

table!(CardResourceMaster, r,
    id: i64 = r.int(Self::ID)?,
    art: Value = r.get(Self::ART)?.clone(),
    base_uv: Value = r.get(Self::BASE_UV)?.clone(),
    voice: String = r.opt_text(Self::VOICE)?,
);
impl CardResourceMaster {
    pub const ID: usize = 0;
    pub const ART: usize = 1;
    pub const BASE_UV: usize = 2;
    pub const UV_START: usize = 26;
    pub const STATE_COUNT: usize = 3;
    pub const UV_PER_STATE: usize = 4;
    pub const UV_COUNT: usize = Self::STATE_COUNT * Self::UV_PER_STATE;
    pub const VOICE: usize = Self::UV_START + Self::UV_COUNT;
    pub const PLAY: usize = 39;
    pub const ATTACK: usize = 41;
    pub const EVO_ATTACK: usize = 42;
    pub const EVOLVE: usize = 43;
    pub const DESTROY: usize = 45;
    pub const EVO_DESTROY: usize = 46;
    pub const TOKEN_DESTROY: usize = 47;
    pub const SKILL: usize = 48;
    pub const EVO_SKILL: usize = 49;
    pub const ACTION: usize = 50;
    pub fn art_name(&self) -> String {
        self.art
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| self.art.to_string())
    }
}

table!(CardText, r,
    id: i64 = r.int(Self::ID)?,
    name: String = r.text(Self::NAME)?,
    description: String = r.opt_text(Self::DESCRIPTION)?,
);
impl CardText {
    pub const ID: usize = 0;
    pub const NAME: usize = 1;
    pub const DESCRIPTION: usize = 2;
}

table!(MasterTextLabel, r,
    key: String = r.text(Self::KEY)?,
    text: String = r.opt_text(Self::TEXT)?,
);
impl MasterTextLabel {
    pub const KEY: usize = 0;
    pub const TEXT: usize = 1;
}

table!(SkillMaster, r, id: i64 = r.int(Self::ID)?, owner: i64 = r.int(Self::OWNER)?);
impl SkillMaster {
    pub const ID: usize = 0;
    pub const OWNER: usize = 4;
}

table!(HomeIllustrationMaster, r, id: i64 = r.int(Self::ID)?);
impl HomeIllustrationMaster {
    pub const ID: usize = 0;
}

table!(CardStyleResource, r,
    style: i64 = r.int(Self::STYLE)?,
    card: i64 = r.int(Self::CARD)?,
    resource: i64 = r.int(Self::RESOURCE)?,
);
impl CardStyleResource {
    pub const STYLE: usize = 0;
    pub const CARD: usize = 1;
    pub const RESOURCE: usize = 2;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_cell(table: &str, column: usize, value: Value) -> Vec<u8> {
        let master = MasterMemory::parse(crate::MASTER).unwrap();
        let mut rows = master.table(table).unwrap();
        let Value::Array(cells) = &mut rows[0] else {
            panic!()
        };
        cells[column] = value;
        let mut raw = Vec::new();
        rmpv::encode::write_value(&mut raw, &Value::Array(rows)).unwrap();
        master.replace_table_block(table, &raw).unwrap()
    }

    #[test]
    fn optional_text_accepts_nil_or_string_only() {
        macro_rules! check {
            ($ty:ident, $col:ident, $field:ident) => {{
                let table = $ty::TABLE;
                let column = $ty::$col;
                for (value, expected) in [(Value::Nil, ""), (Value::from("文本"), "文本")] {
                    let bytes = with_cell(table, column, value);
                    let rows = $ty::read(&MasterMemory::parse(&bytes).unwrap()).unwrap();
                    assert_eq!(rows[0].$field, expected);
                }
                let bytes = with_cell(table, column, 42.into());
                assert!(matches!(
                    $ty::read(&MasterMemory::parse(&bytes).unwrap()),
                    Err(Error::Column { table: t, column: c }) if (t, c) == (table, column)
                ));
            }};
        }
        check!(CardResourceMaster, VOICE, voice);
        check!(CardText, DESCRIPTION, description);
        check!(MasterTextLabel, TEXT, text);
    }
}
