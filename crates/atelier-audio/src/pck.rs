//! Wwise AKPK 目录、银行区块与语音事件。
use crate::{u32_at, Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PckEntry {
    pub start: usize,
    pub size: usize,
    /// 目录中这条记录的字节偏移。
    pub offset: usize,
    pub media_id: u32,
    pub align: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MediaKey {
    pub bank: u32,
    pub media: Option<u32>,
}

fn directory(data: &[u8]) -> Option<Vec<PckEntry>> {
    if !data.starts_with(b"AKPK") {
        return None;
    }
    let mut pos = 28usize.checked_add(u32_at(data, 12)? as usize)?;
    data.get(pos..)?;
    let mut rows = Vec::new();
    for field in [16, 20, 24] {
        let size = u32_at(data, field)? as usize;
        if size == 0 {
            continue;
        }
        let table = data.get(pos..)?.get(..size)?;
        let count = u32_at(table, 0)? as usize;
        let (records, tail) = table[4..].as_chunks::<20>();
        if !tail.is_empty() || count != records.len() {
            return None;
        }
        for (i, record) in records.iter().enumerate() {
            let align = u32_at(record, 4)? as usize;
            let size = u32_at(record, 8)? as usize;
            let start = align.checked_mul(u32_at(record, 12)? as usize)?;
            if align == 0 || start.checked_add(size)? > data.len() {
                return None;
            }
            rows.push(PckEntry {
                start,
                size,
                offset: pos + 4 + i * 20,
                media_id: u32_at(record, 0)?,
                align,
            });
        }
        pos += size;
    }
    rows.sort_unstable();
    Some(rows)
}

pub fn entries(data: &[u8]) -> Vec<PckEntry> {
    directory(data).unwrap_or_default()
}

fn next_chunk<'a>(rest: &mut &'a [u8]) -> Result<([u8; 4], &'a [u8])> {
    let size = u32_at(rest, 4).ok_or(Error::Bank("存在无法识别的尾部"))? as usize;
    let tag = *rest.first_chunk().ok_or(Error::Bank("区块头不完整"))?;
    let (value, tail) = rest[8..]
        .split_at_checked(size)
        .ok_or(Error::Bank("区块长度越界"))?;
    *rest = tail;
    Ok((tag, value))
}

pub fn bank_chunks(mut payload: &[u8]) -> Result<Vec<([u8; 4], &[u8])>> {
    let mut chunks = Vec::new();
    while !payload.is_empty() {
        chunks.push(next_chunk(&mut payload)?);
    }
    Ok(chunks)
}

struct Track {
    media: u32,
    offset: usize,
    length: usize,
}

impl Track {
    fn read(row: &[u8; 12]) -> Self {
        let (fields, _) = row.as_chunks::<4>();
        Self {
            media: u32::from_le_bytes(fields[0]),
            offset: u32::from_le_bytes(fields[1]) as usize,
            length: u32::from_le_bytes(fields[2]) as usize,
        }
    }

    fn bytes<'a>(&self, audio: &'a [u8]) -> Result<&'a [u8]> {
        audio
            .get(self.offset..)
            .and_then(|s| s.get(..self.length))
            .ok_or(Error::Bank("DIDX 音轨超出 DATA"))
    }
}

fn tracks(index: &[u8]) -> Result<impl Iterator<Item = Track> + '_> {
    let (rows, tail) = index.as_chunks::<12>();
    if !tail.is_empty() {
        return Err(Error::Bank("DIDX 长度不是 12 的倍数"));
    }
    Ok(rows.iter().map(Track::read))
}

fn media_rows(data: &[u8]) -> Result<Vec<(usize, MediaKey, &[u8])>> {
    let mut rows = Vec::new();
    for entry in directory(data).ok_or(Error::Package)? {
        let payload = &data[entry.start..entry.start + entry.size];
        let bank = entry.media_id;
        if payload.starts_with(b"RIFF") {
            rows.push((entry.start, MediaKey { bank, media: None }, payload));
        } else if payload.starts_with(b"BKHD") {
            let chunks = bank_chunks(payload)?;
            let mut pos = entry.start;
            let mut audio = None;
            for (tag, value) in &chunks {
                if tag == b"DATA" {
                    audio = Some((pos + 8, *value));
                    break;
                }
                pos += 8 + value.len();
            }
            for (_, index) in chunks.iter().filter(|(tag, _)| tag == b"DIDX") {
                for track in tracks(index)? {
                    let (base, bytes) = audio.ok_or(Error::Bank("缺少 DATA"))?;
                    let key = MediaKey {
                        bank,
                        media: Some(track.media),
                    };
                    let value = track.bytes(bytes)?;
                    rows.push((base + track.offset, key, value));
                }
            }
        }
    }
    Ok(rows)
}

/// Read only the identifiers needed to link a workshop preview to a local bank.
/// Do not make a second copy of the audio payloads for this lookup.
pub fn media_keys(data: &[u8]) -> Result<Vec<MediaKey>> {
    Ok(media_rows(data)?
        .into_iter()
        .map(|(_, key, _)| key)
        .collect())
}

pub fn media_slots(data: &[u8]) -> Result<BTreeMap<MediaKey, Vec<u8>>> {
    Ok(media_rows(data)?
        .into_iter()
        .map(|(_, k, v)| (k, v.to_vec()))
        .collect())
}

pub fn ordered_media(data: &[u8]) -> Result<Vec<(MediaKey, Vec<u8>)>> {
    let mut rows = media_rows(data)?;
    rows.sort_unstable();
    Ok(rows.into_iter().map(|(_, k, v)| (k, v.to_vec())).collect())
}

pub fn validate_wem(bytes: &[u8]) -> Result<()> {
    if !bytes.starts_with(b"RIFF")
        || bytes.get(8..12) != Some(b"WAVE")
        || u32_at(bytes, 4).map(|n| n as usize) != bytes.len().checked_sub(8)
    {
        return Err(Error::Wem);
    }
    Ok(())
}

fn pad(bytes: &mut Vec<u8>, align: usize) -> Result<()> {
    let end = bytes
        .len()
        .checked_next_multiple_of(align)
        .ok_or(Error::Size)?;
    bytes
        .try_reserve(end - bytes.len())
        .map_err(|_| Error::Size)?;
    bytes.resize(end, 0);
    Ok(())
}

fn word(value: usize) -> Result<[u8; 4]> {
    Ok(u32::try_from(value).map_err(|_| Error::Size)?.to_le_bytes())
}

fn rebuild_bank(
    payload: &[u8],
    bank: u32,
    changes: &BTreeMap<MediaKey, Vec<u8>>,
) -> Result<Vec<u8>> {
    let chunks = bank_chunks(payload)?;
    let find = |name| {
        chunks
            .iter()
            .find(|(tag, _)| tag == name)
            .map(|(_, bytes)| *bytes)
    };
    let audio = find(b"DATA").ok_or(Error::Bank("缺少 DATA"))?;
    let index = find(b"DIDX").ok_or(Error::Bank("缺少 DIDX"))?;
    let mut new_index = Vec::with_capacity(index.len());
    let mut rebuilt = Vec::new();
    for track in tracks(index)? {
        let key = MediaKey {
            bank,
            media: Some(track.media),
        };
        let value = changes
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or(track.bytes(audio)?);
        pad(&mut rebuilt, 16)?;
        new_index.extend(track.media.to_le_bytes());
        new_index.extend(word(rebuilt.len())?);
        new_index.extend(word(value.len())?);
        rebuilt.extend_from_slice(value);
    }
    let mut result = Vec::new();
    for (tag, bytes) in chunks {
        let value = match &tag {
            b"DIDX" => &new_index[..],
            b"DATA" => &rebuilt[..],
            _ => bytes,
        };
        result.extend(tag);
        result.extend(word(value.len())?);
        result.extend_from_slice(value);
    }
    Ok(result)
}

pub fn replace_media(current: &[u8], changes: &BTreeMap<MediaKey, Vec<u8>>) -> Result<Vec<u8>> {
    let mut expected = media_slots(current)?;
    for (key, value) in changes {
        let slot = expected.get_mut(key).ok_or(Error::MissingMedia(*key))?;
        validate_wem(value)?;
        slot.clone_from(value);
    }
    let rows = entries(current);
    let first = rows.first().ok_or(Error::Package)?.start;
    let mut result = current[..first].to_vec();
    for row in rows {
        let bank = row.media_id;
        let payload = &current[row.start..row.start + row.size];
        let first_key = MediaKey { bank, media: None };
        let rebuilt;
        let value = if let Some(external) = changes.get(&first_key) {
            external.as_slice()
        } else if changes
            .range(first_key..)
            .next()
            .is_some_and(|(k, _)| k.bank == bank)
        {
            rebuilt = rebuild_bank(payload, bank, changes)?;
            &rebuilt
        } else {
            payload
        };
        pad(&mut result, row.align)?;
        let block = word(result.len() / row.align)?;
        let record = result[..first]
            .get_mut(row.offset..row.offset + 20)
            .ok_or(Error::Package)?;
        record[8..12].copy_from_slice(&word(value.len())?);
        record[12..16].copy_from_slice(&block);
        result.extend_from_slice(value);
    }
    if media_slots(&result)? != expected {
        return Err(Error::Verification);
    }
    Ok(result)
}

pub fn fnv1_hash(event_name: &str) -> u32 {
    event_name
        .to_lowercase()
        .bytes()
        .fold(2166136261u32, |h, byte| {
            h.wrapping_mul(16777619) ^ u32::from(byte)
        })
}

pub fn combine(a: &str, b: &str) -> String {
    if a == b {
        return a.into();
    }
    let (head, x) = a.split_once(" · ").unwrap_or((a, ""));
    let (other, y) = b.split_once(" · ").unwrap_or((b, ""));
    if !x.is_empty() && head == other {
        for prefix in ["联动 ", "增强"] {
            if x.starts_with(prefix) && y.starts_with(prefix) {
                return format!("{head} · {x} / {}", &y[prefix.len()..]);
            }
        }
        return format!("{head} · {x} / {y}");
    }
    format!("{a} / {b}")
}

#[derive(Default)]
struct ClipIndex<'a> {
    objects: BTreeMap<u32, (u8, &'a [u8])>,
    media: BTreeMap<u32, usize>,
    clips: BTreeMap<usize, &'a [u8]>,
}

impl<'a> ClipIndex<'a> {
    fn hirc(&mut self, chunk: &'a [u8]) {
        let Some(mut rest) = chunk.get(4..) else {
            return;
        };
        while let Some(size) = u32_at(rest, 1) {
            let Some((value, tail)) = rest[5..].split_at_checked(size as usize) else {
                break;
            };
            if let Some(id) = u32_at(value, 0) {
                self.objects.insert(id, (rest[0], value));
            }
            rest = tail;
        }
    }

    fn resolve(&self, name: &str) -> Option<String> {
        let (_, event) = self.objects.get(&fnv1_hash(name))?;
        let (_, action) = self.objects.get(&u32_at(event, 5)?)?;
        let (2, sound) = self.objects.get(&u32_at(action, 6)?)? else {
            return None;
        };
        Some(self.media.get(&u32_at(sound, 9)?)?.to_string())
    }
}

// 旧版按整个文件中的 RIFF/WAVE 出现顺序从 1 编号，包括未被目录引用的片段。
fn clip_index(data: &[u8]) -> ClipIndex<'_> {
    let mut numbers = BTreeMap::new();
    let mut pos = 0;
    while let Some(delta) = data[pos..].windows(4).position(|v| v == b"RIFF") {
        pos += delta;
        let rest = &data[pos..];
        if rest.get(8..12) == Some(b"WAVE") {
            numbers.insert(pos, numbers.len() + 1);
            let size = u32_at(rest, 4).unwrap_or_default() as usize;
            if size > rest.len() - 8 {
                break;
            }
            pos += 8 + size;
        } else {
            pos += 4;
        }
    }
    let mut index = ClipIndex::default();
    for row in entries(data) {
        let mut payload = &data[row.start..row.start + row.size];
        if let Some(&n) = numbers.get(&row.start) {
            index.media.insert(row.media_id, n);
            index.clips.insert(n, payload);
        }
        if !payload.starts_with(b"BKHD") {
            continue;
        }
        while let Ok((tag, value)) = next_chunk(&mut payload) {
            match &tag {
                b"HIRC" => index.hirc(value),
                b"DIDX" => {
                    // banks._index 以 DIDX 后紧邻的 DATA 区块为基址。
                    let mut following = payload;
                    let Ok((tag, audio)) = next_chunk(&mut following) else {
                        break;
                    };
                    if &tag != b"DATA" {
                        continue;
                    }
                    let base = row.start + row.size - payload.len() + 8;
                    for track in value.as_chunks::<12>().0.iter().map(Track::read) {
                        let Ok(bytes) = track.bytes(audio) else {
                            continue;
                        };
                        if let Some(&n) = numbers.get(&(base + track.offset)) {
                            index.media.insert(track.media, n);
                            index.clips.insert(n, bytes);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    index
}

pub fn labels(data: &[u8], events: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let index = clip_index(data);
    let mut out = BTreeMap::<String, String>::new();
    for (name, label) in events {
        if let Some(clip) = index.resolve(name) {
            out.entry(clip)
                .and_modify(|s| *s = combine(s, label))
                .or_insert_with(|| label.clone());
        }
    }
    out
}

pub fn event_media(data: &[u8], names: &[&str]) -> BTreeMap<String, String> {
    let index = clip_index(data);
    names
        .iter()
        .filter_map(|&name| Some((name.to_owned(), index.resolve(name)?)))
        .collect()
}

pub fn clip_media(data: &[u8]) -> BTreeMap<usize, Vec<u8>> {
    clip_index(data)
        .clips
        .into_iter()
        .map(|(n, value)| (n, value.to_vec()))
        .collect()
}
