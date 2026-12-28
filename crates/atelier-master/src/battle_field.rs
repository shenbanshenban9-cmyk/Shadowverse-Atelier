//! 保留原始 MsgPack 编码，只修改目标 float32 的四字节负载。
use crate::{
    master_memory::MasterMemory,
    schema::{CardMaster, CardResourceMaster as Resource, CardStyleResource},
    Error, Result,
};
use rmpv::{
    decode::{read_value, read_value_ref},
    Value,
};
use std::collections::{BTreeMap, HashSet};

pub type Coordinates = [f32; Resource::UV_COUNT];
#[derive(Clone, Copy)]
pub enum Target {
    Card(i64),
    Resource(i64),
}

pub struct FieldEdit<'a> {
    pub before: Coordinates,
    pub after: Coordinates,
    pub compatible: Option<&'a [Coordinates]>,
    pub states: &'a [usize],
}
impl FieldEdit<'_> {
    pub fn new(before: Coordinates, after: Coordinates) -> Self {
        Self {
            before,
            after,
            compatible: None,
            states: &[0, 1, 2],
        }
    }
}

struct Row {
    id: i64,
    art: Value,
    base_uv: Value,
    offsets: [usize; Resource::UV_COUNT],
    values: Coordinates,
    valid: bool,
}
impl Row {
    fn coordinates(&self) -> Result<Coordinates> {
        if !self.valid {
            return Err(Error::Fields("不支持的坐标字段格式，需要 12 个 float32"));
        }
        Ok(self.values)
    }
    fn texture(&self) -> Option<(&Value, &Value)> {
        let present = |v: &Value| !v.is_nil() && v.as_i64() != Some(0) && v.as_str() != Some("");
        (present(&self.art) && present(&self.base_uv)).then_some((&self.art, &self.base_uv))
    }
}
fn scan(raw: &[u8]) -> Result<Vec<Row>> {
    use rmp::decode::read_array_len;
    let bad = || Error::Fields("资源行格式无效");
    let mut rest = raw;
    let mut rows = Vec::new();
    for _ in 0..read_array_len(&mut rest).map_err(|_| bad())? {
        let count = read_array_len(&mut rest).map_err(|_| bad())? as usize;
        if count <= Resource::BASE_UV {
            return Err(bad());
        }
        let mut row = Row {
            id: 0,
            art: Value::Nil,
            base_uv: Value::Nil,
            offsets: [0; Resource::UV_COUNT],
            values: [0.; Resource::UV_COUNT],
            valid: count >= Resource::VOICE,
        };
        for col in 0..count {
            match col {
                Resource::ID => row.id = read_value(&mut rest)?.as_i64().ok_or_else(bad)?,
                Resource::ART => row.art = read_value(&mut rest)?,
                Resource::BASE_UV => row.base_uv = read_value(&mut rest)?,
                Resource::UV_START..Resource::VOICE if rest.first() == Some(&0xca) => {
                    let i = col - Resource::UV_START;
                    row.offsets[i] = raw.len() - rest.len() + 1;
                    row.values[i] = rmp::decode::read_f32(&mut rest).map_err(|_| bad())?;
                }
                _ => {
                    if (Resource::UV_START..Resource::VOICE).contains(&col) {
                        row.valid = false;
                    }
                    read_value_ref(&mut rest)?;
                }
            }
        }
        rows.push(row);
    }
    if !rest.is_empty() {
        return Err(bad());
    }
    Ok(rows)
}

const MISSING: Error = Error::Fields("缺少随从取景坐标");

pub fn resource_fields(master: &MasterMemory<'_>) -> Result<BTreeMap<i64, Coordinates>> {
    scan(&master.raw(Resource::TABLE)?)?
        .iter()
        .map(|row| Ok((row.id, row.coordinates()?)))
        .collect()
}
fn resolve(
    cards: &[CardMaster],
    target: Target,
    rows: &[Row],
    edit: bool,
) -> Result<(i64, HashSet<i64>)> {
    match target {
        Target::Resource(rid) => {
            let mut linked = HashSet::from([rid]);
            linked.extend(
                rows.iter()
                    .filter(|r| r.base_uv.as_i64() == Some(rid))
                    .map(|r| r.id),
            );
            Ok((rid, linked))
        }
        Target::Card(cid) => {
            let card = cards
                .iter()
                .find(|c| c.id == cid)
                .ok_or(Error::Fields("找不到卡牌"))?;
            let mut linked: HashSet<_> = cards
                .iter()
                .filter(|c| (c.group, c.base) == (card.group, card.base))
                .map(|c| c.resource)
                .collect();
            if edit {
                let textures: Vec<_> = rows
                    .iter()
                    .filter(|r| linked.contains(&r.id))
                    .filter_map(Row::texture)
                    .collect();
                linked.extend(
                    rows.iter()
                        .filter(|r| textures.contains(&(&r.art, &r.base_uv)))
                        .map(|r| r.id),
                );
            }
            Ok((card.resource, linked))
        }
    }
}
/// Read multiple targets from one resource scan. Preserve file order and validate
/// only linked rows up to the first matching ID, just like a single lookup.
pub struct FieldReader(Vec<Row>);
impl FieldReader {
    pub fn read(master: &MasterMemory<'_>) -> Result<Self> {
        Ok(Self(scan(&master.raw(Resource::TABLE)?)?))
    }

    pub fn get(&self, cards: &[CardMaster], target: Target) -> Result<Coordinates> {
        let (rid, linked) = resolve(cards, target, &self.0, false)?;
        for row in self.0.iter().filter(|r| linked.contains(&r.id)) {
            let values = row.coordinates()?;
            if row.id == rid {
                return Ok(values);
            }
        }
        Err(MISSING)
    }
}
fn target_cards(master: &MasterMemory<'_>, target: Target) -> Result<Vec<CardMaster>> {
    match target {
        Target::Card(_) => CardMaster::read(master),
        Target::Resource(_) => Ok(Vec::new()),
    }
}
pub fn fields(data: &[u8], target: Target) -> Result<Coordinates> {
    let master = MasterMemory::parse(data)?;
    FieldReader::read(&master)?.get(&target_cards(&master, target)?, target)
}

pub fn patch_fields(data: &[u8], target: Target, edit: &FieldEdit<'_>) -> Result<Vec<u8>> {
    let master = MasterMemory::parse(data)?;
    let mut raw = master.raw(Resource::TABLE)?;
    let rows = scan(&raw)?;
    let (rid, mut linked) = resolve(&target_cards(&master, target)?, target, &rows, true)?;
    // A token or emblem can share a UV anchor without being the same printing.
    // Only declared style siblings and their matching textures belong to an alternate edit.
    if matches!(target, Target::Resource(_)) && master.toc().contains_key(CardStyleResource::TABLE)
    {
        let styles = CardStyleResource::read(&master)?;
        if styles.iter().any(|s| s.resource == rid) {
            let cards = CardMaster::read(&master)?;
            let owners: HashSet<_> = styles
                .iter()
                .filter(|s| s.resource == rid)
                .filter_map(|s| {
                    cards
                        .iter()
                        .find(|c| c.id == s.card)
                        .map(|c| (s.style, c.pair))
                })
                .collect();
            let siblings: HashSet<_> = styles
                .iter()
                .filter(|s| linked.contains(&s.resource) && owners.contains(&(s.style, s.card)))
                .map(|s| s.resource)
                .collect();
            let textures: Vec<_> = rows
                .iter()
                .filter(|r| r.id == rid || siblings.contains(&r.id))
                .filter_map(Row::texture)
                .collect();
            linked.retain(|id| {
                *id == rid
                    || rows.iter().any(|r| {
                        r.id == *id
                            && r.texture()
                                .is_some_and(|texture| textures.contains(&texture))
                    })
            });
        }
    }
    let current = rows
        .iter()
        .find(|r| r.id == rid)
        .ok_or(MISSING)?
        .coordinates()?;
    if current != edit.before {
        return Err(Error::Fields("取景参数已变更，请重新打开卡牌"));
    }
    if !edit.after.iter().all(|v| v.is_finite() && v.abs() <= 10.) {
        return Err(Error::Fields("无效的取景坐标"));
    }
    if edit.states.iter().any(|&s| s >= Resource::STATE_COUNT) {
        return Err(Error::Fields("无效的战场状态"));
    }
    for row in rows.iter().filter(|r| linked.contains(&r.id)) {
        let values = row.coordinates()?;
        if edit.compatible.is_some_and(|set| !set.contains(&values)) {
            return Err(Error::Fields("关联卡牌取景已变更，请确认后恢复"));
        }
        for &state in edit.states {
            let start = state * Resource::UV_PER_STATE;
            for i in start..start + Resource::UV_PER_STATE {
                let offset = row.offsets[i];
                raw[offset..offset + 4].copy_from_slice(&edit.after[i].to_be_bytes());
            }
        }
    }
    master.replace_table_block(Resource::TABLE, &raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MASTER;
    const CARD: Target = Target::Card(10734120);
    const TOKEN: Target = Target::Card(86534930);
    const CREST: Target = Target::Card(99000001);
    #[test]
    fn repeated_reads_preserve_row_order_and_skip_unrelated_invalid_rows() {
        let master = MasterMemory::parse(MASTER).unwrap();
        let cards = CardMaster::read(&master).unwrap();
        let mut reader = FieldReader::read(&master).unwrap();
        let original = fields(MASTER, CARD).unwrap();
        let mut extra = scan(&master.raw(Resource::TABLE).unwrap())
            .unwrap()
            .remove(0);
        extra.valid = false;
        reader.0.push(extra);
        assert_eq!(reader.get(&cards, CARD).unwrap(), original);
        assert_eq!(
            reader.get(&cards, Target::Resource(107341200)).unwrap(),
            original
        );
        reader.0.rotate_right(1);
        assert!(reader.get(&cards, CARD).is_err());
        assert_eq!(
            reader.get(&cards, CREST).unwrap(),
            fields(MASTER, CREST).unwrap()
        );
    }

    #[test]
    fn shared_art_and_partial_state() {
        let before = fields(MASTER, CARD).unwrap();
        let mut edit = FieldEdit::new(before, [-1.; 12]);
        edit.states = &[1];
        edit.compatible = Some(std::slice::from_ref(&before));
        let changed = patch_fields(MASTER, CARD, &edit).unwrap();
        let mut expected = before;
        expected[4..8].fill(-1.);
        for target in [CARD, TOKEN, Target::Card(10734121), Target::Card(86534931)] {
            assert_eq!(fields(&changed, target).unwrap(), expected);
        }
        assert_eq!(fields(&changed, CREST).unwrap(), before);
    }
    #[test]
    fn alternate_resource_scope_and_guards() {
        let target = Target::Resource(107341200);
        let before = fields(MASTER, target).unwrap();
        let mut edit = FieldEdit::new(before, [1.; 12]);
        let changed = patch_fields(MASTER, target, &edit).unwrap();
        for t in [CARD, TOKEN, CREST, target] {
            assert_eq!(fields(&changed, t).unwrap(), edit.after);
        }
        assert_eq!(fields(&changed, Target::Card(10734121)).unwrap(), before);
        assert!(patch_fields(&changed, CARD, &edit).is_err());
        edit.compatible = Some(&[[1.; 12]]);
        assert!(patch_fields(MASTER, CARD, &edit).is_err());
        edit.compatible = None;
        edit.states = &[3];
        assert!(patch_fields(MASTER, CARD, &edit).is_err());
        edit.states = &[0];
        for bad in [f32::NAN, f32::INFINITY, 10.1, -11.] {
            edit.after[0] = bad;
            assert!(patch_fields(MASTER, CARD, &edit).is_err());
        }
    }
    #[test]
    fn missing_texture_keys_never_propagate() {
        let master = MasterMemory::parse(MASTER).unwrap();
        for (column, missing) in [
            (Resource::ART, Value::from("")),
            (Resource::BASE_UV, Value::from(0)),
        ] {
            let mut rows = master.table(Resource::TABLE).unwrap();
            for row in &mut rows {
                let Value::Array(cells) = row else { panic!() };
                cells[column] = missing.clone();
            }
            let mut raw = vec![];
            rmpv::encode::write_value(&mut raw, &Value::Array(rows)).unwrap();
            let bytes = master.replace_table_block(Resource::TABLE, &raw).unwrap();
            let before = fields(&bytes, CARD).unwrap();
            let edit = FieldEdit::new(before, [1.; 12]);
            let changed = patch_fields(&bytes, CARD, &edit).unwrap();
            assert_eq!(fields(&changed, CARD).unwrap(), edit.after);
            assert_eq!(fields(&changed, TOKEN).unwrap(), before);
        }
    }
    #[test]
    fn rejects_integer_uv() {
        let master = MasterMemory::parse(MASTER).unwrap();
        let mut raw = master.raw(Resource::TABLE).unwrap();
        let first = scan(&raw).unwrap().first().unwrap().offsets[0];
        raw[first - 1] = 0xd2;
        let changed = master.replace_table_block(Resource::TABLE, &raw).unwrap();
        assert!(fields(&changed, CARD).is_err());
    }
}
