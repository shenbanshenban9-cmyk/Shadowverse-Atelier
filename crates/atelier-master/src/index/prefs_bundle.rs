//! 仅展开 UnityFS 中序列化节点涉及的块，优先 globalgamemanagers.assets。
use crate::{rijndael256::parse_project_prefs, Error, Result};
use byteorder::{BigEndian as Be, ReadBytesExt};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const LIMIT: usize = 64 * 1024 * 1024;
const OBJECT_LIMIT: usize = 8 * 1024 * 1024;
const BAD: Error = Error::Prefs("UnityFS 目录或分块越界");

fn cstring(r: &mut impl Read) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for _ in 0..4096 {
        let b = r.read_u8()?;
        if b == 0 {
            return Ok(out);
        }
        out.push(b);
    }
    Err(BAD)
}
struct Block {
    physical: u64,
    offset: u64,
    compressed: usize,
    size: usize,
    flags: u32,
}
impl Block {
    fn unpack(&self, file: &mut File) -> Result<Vec<u8>> {
        if !(1..=LIMIT).contains(&self.compressed) || !(1..=LIMIT).contains(&self.size) {
            return Err(BAD);
        }
        file.seek(SeekFrom::Start(self.physical))?;
        let mut raw = vec![0; self.compressed];
        file.read_exact(&mut raw)?;
        let data = match self.flags & 0x3f {
            0 => raw,
            1 => {
                use lzma_rs::decompress::{Options, UnpackedSize};
                let mut out = Vec::new();
                let opts = Options {
                    unpacked_size: UnpackedSize::UseProvided(Some(self.size as u64)),
                    memlimit: Some(LIMIT),
                    ..Default::default()
                };
                lzma_rs::lzma_decompress_with_options(&mut raw.as_slice(), &mut out, &opts)
                    .map_err(|_| Error::Prefs("UnityFS LZMA 解压失败"))?;
                out
            }
            2 | 3 => lz4_flex::block::decompress(&raw, self.size)?,
            _ => return Err(Error::Prefs("UnityFS 压缩格式不受支持")),
        };
        if data.len() != self.size {
            return Err(BAD);
        }
        Ok(data)
    }
}

pub(super) fn preferences(path: &Path) -> Result<BTreeMap<String, String>> {
    let mut file = File::open(path)?;
    if cstring(&mut file)? != b"UnityFS" || file.read_u32::<Be>()? < 7 {
        return Err(Error::Prefs("不支持的 UnityFS 版本"));
    }
    cstring(&mut file)?;
    cstring(&mut file)?;
    let len = file.read_u64::<Be>()?;
    let compressed = file.read_u32::<Be>()? as usize;
    let size = file.read_u32::<Be>()? as usize;
    let flags = file.read_u32::<Be>()?;
    if file.metadata()?.len() != len || flags & 0x1400 != 0 {
        return Err(BAD);
    }
    let start = file.stream_position()?.next_multiple_of(16);
    let at_end = flags & 0x80 != 0;
    let directory = Block {
        physical: if at_end {
            len.checked_sub(compressed as u64).ok_or(BAD)?
        } else {
            start
        },
        offset: 0,
        compressed,
        size,
        flags,
    };
    let bytes = directory.unpack(&mut file)?;
    let mut table = bytes.get(16..).ok_or(BAD)?;
    let count = table.read_u32::<Be>()? as usize;
    if count == 0 || count > table.len() / 10 {
        return Err(BAD);
    }
    let mut physical = if at_end {
        start
    } else {
        start + compressed as u64
    };
    if flags & 0x200 != 0 {
        physical = physical.next_multiple_of(16);
    }
    let mut offset = 0;
    let mut blocks = Vec::new();
    for _ in 0..count {
        let size = table.read_u32::<Be>()? as usize;
        let compressed = table.read_u32::<Be>()? as usize;
        let flags = table.read_u16::<Be>()? as u32;
        if !(1..=LIMIT).contains(&size) || !(1..=LIMIT).contains(&compressed) {
            return Err(BAD);
        }
        blocks.push(Block {
            physical,
            offset,
            size,
            compressed,
            flags,
        });
        physical += compressed as u64;
        offset += size as u64;
    }
    if physical > if at_end { directory.physical } else { len } {
        return Err(BAD);
    }
    let mut nodes = Vec::new();
    for _ in 0..table.read_u32::<Be>()? {
        let begin = table.read_u64::<Be>()?;
        let end = begin.checked_add(table.read_u64::<Be>()?).ok_or(BAD)?;
        if end > offset {
            return Err(BAD);
        }
        let mode = table.read_u32::<Be>()?;
        let name = cstring(&mut table)?;
        if mode & 4 != 0 && !name.ends_with(b".resS") && !name.ends_with(b".resource") {
            nodes.push((
                !name.ends_with(b"globalgamemanagers.assets"),
                name,
                begin,
                end,
            ));
        }
    }
    nodes.sort();
    // 跨块保留对象头。用完整的键值对解密来验证标记，避免将字符串表误作配置。
    for (_, _, begin, end) in nodes {
        let mut window = Vec::new();
        for block in &blocks {
            if block.offset >= end {
                break;
            }
            if block.offset + block.size as u64 <= begin {
                continue;
            }
            let data = block.unpack(&mut file)?;
            let lo = begin.saturating_sub(block.offset) as usize;
            let hi = (end - block.offset).min(block.size as u64) as usize;
            window.extend_from_slice(&data[lo..hi]);
            let mut retain = window.len().saturating_sub(44);
            for (start, head) in window.windows(45).enumerate() {
                if &head[32..] != b"_ProjectPrefs" {
                    continue;
                }
                let candidate = &window[start..window.len().min(start + OBJECT_LIMIT)];
                if let Ok(map) = parse_project_prefs(candidate) {
                    if map.contains_key("sqlite3mcKey") {
                        return Ok(map);
                    }
                }
                if candidate.len() < OBJECT_LIMIT {
                    retain = retain.min(start);
                }
            }
            window.drain(..retain);
        }
    }
    Err(Error::Prefs("未找到国际服配置，请检查游戏安装是否完整"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    #[test]
    fn prefs_across_unityfs_blocks() {
        use crate::rijndael256::Rijndael256;
        let decode = |s: &str| STANDARD.decode(s).unwrap().try_into().unwrap();
        let cipher = Rijndael256::new(decode("OnOFurwfBWIQHlCBf/2aHsQRvP2BGxGZcMfJf13Bcao="));
        let mut raw = vec![0; 48];
        raw[32..45].copy_from_slice(b"_ProjectPrefs");
        raw.extend(1u32.to_le_bytes());
        for value in ["sqlite3mcKey", "合成密码"] {
            let encoded = STANDARD.encode(cipher.encrypt_cbc(
                decode("CNMAeKOLwe84toAHQcJBapYARVF4CZnbmk7aSsjIpHI="),
                value.as_bytes(),
            ));
            raw.extend((encoded.len() as u32).to_le_bytes());
            raw.extend(encoded.as_bytes());
        }
        let mut directory = vec![0; 16];
        directory.extend((raw.chunks(40).len() as u32).to_be_bytes());
        let mut body = Vec::new();
        for block in raw.chunks(40) {
            let packed = lz4_flex::block::compress(block);
            directory.extend((block.len() as u32).to_be_bytes());
            directory.extend((packed.len() as u32).to_be_bytes());
            directory.extend(2u16.to_be_bytes());
            body.extend(packed);
        }
        directory.extend(1u32.to_be_bytes());
        directory.extend(0u64.to_be_bytes());
        directory.extend((raw.len() as u64).to_be_bytes());
        directory.extend(4u32.to_be_bytes());
        directory.extend(b"globalgamemanagers.assets\0");
        let mut file = b"UnityFS\0\0\0\0\x08v\0r\0".to_vec();
        file.extend(((48 + body.len() + directory.len()) as u64).to_be_bytes());
        for n in [directory.len(), directory.len(), 0x80] {
            file.extend((n as u32).to_be_bytes());
        }
        file.resize(48, 0);
        file.extend(body);
        file.extend(directory);
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), file).unwrap();
        assert_eq!(preferences(tmp.path()).unwrap()["sqlite3mcKey"], "合成密码");
    }
}
