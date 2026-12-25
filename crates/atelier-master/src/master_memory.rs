//! MasterMemory 的目录与压缩块。偏移相对目录末尾，回写不重编码目录。
use crate::{Error, Result};
use rmp::decode::{read_array_len, read_ext_meta, read_int, read_map_len};
use rmpv::{decode::read_value, Value};
use std::collections::BTreeMap;

const EXT: i8 = 99;
const INT32: u8 = 0xd2;
const BAD_TOC: Error = Error::Format("不支持的主表目录格式");
const BAD_EXT: Error = Error::Format("不支持的主表压缩格式或大小");

#[derive(Debug)]
pub struct TableInfo {
    pub offset: usize,
    pub length: usize,
    offset_pos: usize,
    length_pos: usize,
}

pub struct MasterMemory<'a> {
    data: &'a [u8],
    data_start: usize,
    toc: BTreeMap<String, TableInfo>,
}
impl<'a> MasterMemory<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        let mut rest = data;
        let mut toc = BTreeMap::new();
        for _ in 0..read_map_len(&mut rest).map_err(|_| BAD_TOC)? {
            let name = read_value(&mut rest)?.as_str().ok_or(BAD_TOC)?.to_owned();
            if read_array_len(&mut rest).map_err(|_| BAD_TOC)? != 2 {
                return Err(BAD_TOC);
            }
            let offset_pos = data.len() - rest.len();
            let offset = read_int(&mut rest).map_err(|_| BAD_TOC)?;
            let length_pos = data.len() - rest.len();
            let length = read_int(&mut rest).map_err(|_| BAD_TOC)?;
            if toc
                .insert(
                    name,
                    TableInfo {
                        offset,
                        length,
                        offset_pos,
                        length_pos,
                    },
                )
                .is_some()
            {
                return Err(BAD_TOC);
            }
        }
        let mut sorted = toc.values().collect::<Vec<_>>();
        sorted.sort_unstable_by_key(|t| t.offset);
        let mut end = 0;
        for t in sorted {
            if t.offset < end || t.length == 0 || t.length > rest.len().saturating_sub(t.offset) {
                return Err(BAD_TOC);
            }
            end = t.offset + t.length;
        }
        Ok(Self {
            data,
            data_start: data.len() - rest.len(),
            toc,
        })
    }
    pub fn toc(&self) -> &BTreeMap<String, TableInfo> {
        &self.toc
    }
    pub fn data_start(&self) -> usize {
        self.data_start
    }
    fn entry(&self, name: &str) -> Result<&TableInfo> {
        self.toc
            .get(name)
            .ok_or_else(|| Error::MissingTable(name.into()))
    }
    pub fn block(&self, name: &str) -> Result<&'a [u8]> {
        let t = self.entry(name)?;
        let start = self.data_start + t.offset;
        Ok(&self.data[start..start + t.length])
    }
    pub fn raw(&self, name: &str) -> Result<Vec<u8>> {
        let mut payload = self.block(name)?;
        let meta = read_ext_meta(&mut payload).map_err(|_| BAD_EXT)?;
        if meta.typeid != EXT
            || meta.size as usize != payload.len()
            || payload.len() < 6
            || payload[0] != INT32
        {
            return Err(BAD_EXT);
        }
        let len = u32::from_be_bytes(payload[1..5].try_into().unwrap()) as usize;
        // LZ4 最大膨胀比约为 255，拒绝伪造的超大长度。
        if len > payload.len().saturating_mul(256) {
            return Err(BAD_EXT);
        }
        let bytes = lz4_flex::block::decompress(&payload[5..], len)?;
        if bytes.len() != len {
            return Err(BAD_EXT);
        }
        Ok(bytes)
    }
    pub fn table(&self, name: &str) -> Result<Vec<Value>> {
        let bytes = self.raw(name)?;
        let mut rest = bytes.as_slice();
        match read_value(&mut rest)? {
            Value::Array(rows) if rest.is_empty() => Ok(rows),
            _ => Err(Error::Format("主表不是单个 MsgPack 数组")),
        }
    }
    pub fn row_count(&self, name: &str) -> Result<u32> {
        read_array_len(&mut self.raw(name)?.as_slice()).map_err(|_| Error::Format("主表不是数组"))
    }
    /// `raw` 为解压后的完整 MsgPack 表。
    pub fn replace_table_block(&self, name: &str, raw: &[u8]) -> Result<Vec<u8>> {
        let raw_len = u32::try_from(raw.len()).map_err(|_| BAD_EXT)?;
        let packed = lz4_flex::block::compress(raw);
        let size = u32::try_from(5 + packed.len()).map_err(|_| BAD_EXT)?;
        let mut block = Vec::new();
        rmp::encode::write_ext_meta(&mut block, size, EXT).map_err(|_| BAD_EXT)?;
        block.push(INT32);
        block.extend(raw_len.to_be_bytes());
        block.extend(packed);
        self.with_block(name, &block)
    }
    pub fn restore_matching_table(&self, name: &str, original: &Self) -> Result<Vec<u8>> {
        if self.table(name)? == original.table(name)? {
            self.with_block(name, original.block(name)?)
        } else {
            Ok(self.data.to_vec())
        }
    }
    fn with_block(&self, name: &str, block: &[u8]) -> Result<Vec<u8>> {
        let target = self.entry(name)?;
        let mut out = self.data[..self.data_start].to_vec();
        for (key, t) in &self.toc {
            if out[t.offset_pos] != INT32 || out[t.length_pos] != INT32 {
                return Err(BAD_TOC);
            }
            let patch = |out: &mut [u8], pos: usize, n: usize| -> Result<()> {
                let value = i32::try_from(n).map_err(|_| BAD_TOC)?;
                out[pos + 1..pos + 5].copy_from_slice(&value.to_be_bytes());
                Ok(())
            };
            if t.offset > target.offset {
                patch(
                    &mut out,
                    t.offset_pos,
                    t.offset - target.length + block.len(),
                )?;
            }
            if key == name {
                patch(&mut out, t.length_pos, block.len())?;
            }
        }
        let start = self.data_start + target.offset;
        out.extend_from_slice(&self.data[self.data_start..start]);
        out.extend(block);
        out.extend_from_slice(&self.data[start + target.length..]);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{schema::CardResourceMaster, MASTER};
    #[test]
    fn replace_preserves_neighbors_and_relocates() {
        let master = MasterMemory::parse(MASTER).unwrap();
        let name = CardResourceMaster::TABLE;
        let bytes = master.replace_table_block(name, &[0x90]).unwrap();
        let edited = MasterMemory::parse(&bytes).unwrap();
        assert_eq!(edited.data_start(), master.data_start());
        assert!(edited.table(name).unwrap().is_empty());
        for key in master.toc().keys().filter(|k| *k != name) {
            assert_eq!(master.block(key).unwrap(), edited.block(key).unwrap());
        }
    }
    #[test]
    fn rejects_truncation_invalid_ext_and_unsigned_toc_write() {
        let master = MasterMemory::parse(MASTER).unwrap();
        let name = CardResourceMaster::TABLE;
        let entry = &master.toc()[name];
        let mut bad = MASTER.to_vec();
        bad[entry.offset_pos] = 0xce;
        assert!(MasterMemory::parse(&bad)
            .unwrap()
            .replace_table_block(name, &[0x90])
            .is_err());
        let mut payload = master.block(name).unwrap();
        read_ext_meta(&mut payload).unwrap();
        let marker = master.data_start() + entry.offset + entry.length - payload.len();
        for pos in [marker - 1, marker] {
            let mut bad = MASTER.to_vec();
            bad[pos] = 0;
            assert!(MasterMemory::parse(&bad).unwrap().raw(name).is_err());
        }
        assert!(MasterMemory::parse(&MASTER[..MASTER.len() - 1]).is_err());
    }
}
