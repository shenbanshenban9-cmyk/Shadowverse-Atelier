//! UnityFS v6–8. Directory order is independent of physical block offsets.
use crate::binary::{check, disjoint, span, Reader, Writer, MAX_COUNT, MAX_DATA, MAX_NAME};
use crate::{Error, Result};
use lzma_rs::decompress::{Options, UnpackedSize};
use std::collections::HashSet;

const MAX_BLOCK: usize = 96 << 20;
const CHUNK: usize = 128 << 10;
pub const MAX_ARCHIVE: usize = MAX_DATA + MAX_BLOCK + (1 << 16);
// A reduced battle scene can contain a 187 MiB .resS *and* several CABs,
// plus six new skybox faces. Keep individual CAB and ordinary bundle limits.
const MAX_SCENE_DATA: usize = 384 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundleCompression {
    None,
    Lz4,
}

#[derive(Debug)]
pub struct BundleEntry {
    pub name: String,
    pub flags: u32,
    pub data: Vec<u8>,
}
impl BundleEntry {
    pub fn is_serialized(&self) -> bool {
        self.flags & 4 != 0
    }
}

#[derive(Debug)]
pub struct BundleArchive {
    prefix: Vec<u8>,
    version: u32,
    pub files: Vec<BundleEntry>,
}

fn unpacked_span(start: usize, len: usize, limit: usize) -> Result<std::ops::Range<usize>> {
    span(start, len, limit).map_err(|_| Error::Limit("UnityFS unpacked bytes"))
}

#[test]
fn only_reduced_scenes_allow_large_aggregate_data() {
    let streams = 187 << 20;
    let cabs = 42 << 20;
    assert!(unpacked_span(streams, cabs, MAX_DATA).is_err());
    assert_eq!(
        unpacked_span(streams, cabs, MAX_SCENE_DATA).unwrap().end,
        229 << 20
    );
    assert!(unpacked_span(MAX_SCENE_DATA, 1, MAX_SCENE_DATA).is_err());
    assert!(unpacked_span(usize::MAX, 2, MAX_SCENE_DATA).is_err());
}

fn check_block(packed: usize, plain: usize, mode: u32) -> Result<()> {
    match mode {
        0 if packed != plain => return Err(Error::Invalid("uncompressed length")),
        0 => (),
        1..=3 => {
            check(packed, MAX_BLOCK, "compressed block")?;
            check(plain, MAX_BLOCK, "plain block")?;
            if packed == 0 || (mode == 1 && packed < 10) {
                return Err(Error::Invalid("short compressed block"));
            }
        }
        _ => return Err(Error::Compression(mode)),
    }
    Ok(())
}

fn decode(src: &[u8], dest: &mut [u8], mode: u32) -> Result<()> {
    match mode {
        0 => dest.copy_from_slice(src),
        1 => {
            // Unity omits the usual eight-byte uncompressed size after LZMA properties.
            let mut header = Reader::new(src);
            header.take(1)?;
            check(
                u32::from_le_bytes(header.bytes()?) as usize,
                MAX_BLOCK,
                "LZMA dictionary",
            )?;
            let opts = Options {
                unpacked_size: UnpackedSize::UseProvided(Some(dest.len() as u64)),
                memlimit: Some(MAX_BLOCK),
                ..Default::default()
            };
            let mut out = &mut dest[..];
            lzma_rs::lzma_decompress_with_options(&mut &src[..], &mut out, &opts)
                .map_err(|_| Error::Invalid("LZMA block"))?;
            if !out.is_empty() {
                return Err(Error::Invalid("short LZMA block"));
            }
        }
        2 | 3 => {
            let len = lz4_flex::block::decompress_into(src, dest)
                .map_err(|_| Error::Invalid("LZ4 block"))?;
            if len != dest.len() {
                return Err(Error::Invalid("short LZ4 block"));
            }
        }
        _ => return Err(Error::Compression(mode)),
    }
    Ok(())
}

fn count(input: &mut Reader<'_>, stride: usize) -> Result<usize> {
    let n = input.be32()? as usize;
    if n == 0 || n > MAX_COUNT || n > input.remaining() / stride {
        return Err(Error::Invalid("UnityFS directory count"));
    }
    Ok(n)
}

impl BundleArchive {
    pub fn prefix(&self) -> &[u8] {
        &self.prefix
    }
    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_with_limit(data, MAX_DATA)
    }
    pub fn parse_scene(data: &[u8]) -> Result<Self> {
        Self::parse_with_limit(data, MAX_SCENE_DATA)
    }
    fn parse_with_limit(data: &[u8], limit: usize) -> Result<Self> {
        check(data.len(), limit + MAX_BLOCK + (1 << 16), "archive")?;
        let mut input = Reader::new(data);
        if input.cstr()? != "UnityFS" {
            return Err(Error::Invalid("UnityFS signature"));
        }
        let version = input.be32()?;
        if !(6..=8).contains(&version) {
            return Err(Error::Invalid("UnityFS version"));
        }
        input.cstr()?;
        input.cstr()?;
        let prefix = data[..input.pos].to_vec();
        if input.be64()? != data.len() as u64 {
            return Err(Error::Invalid("archive length"));
        }
        let packed = check(input.be32()? as usize, MAX_BLOCK, "packed directory")?;
        let plain = check(input.be32()? as usize, MAX_BLOCK, "directory")?;
        let flags = input.be32()?;
        if version >= 7 {
            input.align(16)?;
        }
        check(packed, input.remaining(), "directory range")?;
        let (src, end) = if flags & 0x80 != 0 {
            let end = data.len() - packed;
            (&data[end..], end)
        } else {
            (input.take(packed)?, data.len())
        };
        if flags & 0x200 != 0 {
            input.align(16)?;
        }
        let mut blocks = Reader::new(data.get(input.pos..end).ok_or(Error::Bounds(input.pos))?);
        check_block(packed, plain, flags & 63)?;
        let mut directory = vec![0; plain];
        decode(src, &mut directory, flags & 63)?;
        let mut info = Reader::new(&directory);
        info.take(16)?;
        let mut spans = Vec::new();
        let mut total = 0;
        for _ in 0..count(&mut info, 10)? {
            let len = info.be32()? as usize;
            let size = info.be32()? as usize;
            let mode = u16::from_be_bytes(info.bytes()?) & 63;
            check_block(size, len, mode.into())?;
            let range = unpacked_span(total, len, limit)?;
            total = range.end;
            spans.push((blocks.take(size)?, range, mode));
        }
        let mut entries = Vec::new();
        let mut names = HashSet::new();
        for _ in 0..count(&mut info, 21)? {
            let range = span(info.be64()?.try_into()?, info.be64()?.try_into()?, total)?;
            let flags = info.be32()?;
            if flags & 4 != 0 {
                check(range.len(), MAX_DATA, "serialized file")?;
            }
            let name = info.cstr()?;
            if !names.insert(name) {
                return Err(Error::Invalid("duplicate bundle entry"));
            }
            entries.push((name, flags, range));
        }
        disjoint(entries.iter().map(|e| e.2.clone()).collect())?;
        // Decode in physical order, keeping directory order for external file IDs.
        // A compressed block can straddle files or point into padding.
        let mut files: Vec<_> = entries
            .iter()
            .map(|(name, flags, range)| BundleEntry {
                name: (*name).into(),
                flags: *flags,
                data: Vec::with_capacity(range.len()),
            })
            .collect();
        let mut physical: Vec<_> = entries
            .into_iter()
            .enumerate()
            .filter_map(|(i, (_, _, range))| (!range.is_empty()).then_some((i, range)))
            .collect();
        physical.sort_unstable_by_key(|(_, r)| r.start);
        let mut next = 0;
        let mut scratch = Vec::new();
        for (src, block, mode) in spans {
            let plain = if mode == 0 {
                src
            } else {
                scratch.resize(block.len(), 0);
                decode(src, &mut scratch, mode.into())?;
                &scratch[..]
            };
            while let Some((i, file)) = physical.get(next) {
                if file.start >= block.end {
                    break;
                }
                let start = file.start.max(block.start) - block.start;
                let end = file.end.min(block.end) - block.start;
                files[*i].data.extend_from_slice(&plain[start..end]);
                if file.end > block.end {
                    break;
                }
                next += 1;
            }
        }
        Ok(Self {
            prefix,
            version,
            files,
        })
    }

    pub fn encode(&self, compression: BundleCompression) -> Result<Vec<u8>> {
        self.encode_with_limit(compression, MAX_DATA)
    }
    pub fn encode_scene(&self) -> Result<Vec<u8>> {
        self.encode_with_limit(BundleCompression::Lz4, MAX_SCENE_DATA)
    }
    fn encode_with_limit(&self, compression: BundleCompression, limit: usize) -> Result<Vec<u8>> {
        if self.files.is_empty() {
            return Err(Error::Invalid("empty archive"));
        }
        check(self.files.len(), MAX_COUNT, "file count")?;
        let mut total = 0usize;
        let mut names = HashSet::new();
        let mut nodes = Writer::default();
        for file in &self.files {
            check(file.name.len(), MAX_NAME, "file name")?;
            if file.name.contains('\0') || !names.insert(&file.name) {
                return Err(Error::Invalid("bundle entry name"));
            }
            nodes.push(&(total as u64).to_be_bytes())?;
            nodes.push(&(file.data.len() as u64).to_be_bytes())?;
            nodes.push(&file.flags.to_be_bytes())?;
            nodes.push(file.name.as_bytes())?;
            nodes.push(&[0])?;
            check(nodes.0.len(), MAX_BLOCK, "directory")?;
            if file.is_serialized() {
                check(file.data.len(), MAX_DATA, "serialized file")?;
            }
            total = unpacked_span(total, file.data.len(), limit)?.end;
        }
        let lz4 = compression == BundleCompression::Lz4;
        let chunk = if lz4 { CHUNK } else { MAX_DATA };
        let n = total.div_ceil(chunk).max(1);
        let mut info = vec![0; 16];
        info.extend((n as u32).to_be_bytes());
        let mut payload = Vec::with_capacity(total);
        let mut stream = self.files.iter().map(|f| &f.data[..]);
        let mut current: &[u8] = &[];
        let mut pending = Vec::with_capacity(chunk.min(total));
        for _ in 0..n {
            pending.clear();
            while pending.len() < chunk {
                if current.is_empty() {
                    let Some(next) = stream.next() else {
                        break;
                    };
                    current = next;
                }
                let size = current.len().min(chunk - pending.len());
                pending.extend_from_slice(&current[..size]);
                current = &current[size..];
            }
            let block = &pending[..];
            let compressed = if lz4 {
                lz4_flex::block::compress(block)
            } else {
                Vec::new()
            };
            let (bytes, mode) = if lz4 && compressed.len() < block.len() {
                (compressed.as_slice(), 2u16)
            } else {
                (block, 0)
            };
            info.extend((block.len() as u32).to_be_bytes());
            info.extend((bytes.len() as u32).to_be_bytes());
            info.extend(mode.to_be_bytes());
            payload.extend_from_slice(bytes);
        }
        drop(pending);
        info.extend((self.files.len() as u32).to_be_bytes());
        info.extend(nodes.0);
        let plain = check(info.len(), MAX_BLOCK, "directory")?;
        let (flags, dir) = if lz4 {
            (0xc2u32, lz4_flex::block::compress(&info))
        } else {
            (0x240, info)
        };
        check(dir.len(), MAX_BLOCK, "packed directory")?;
        let mut out = Vec::with_capacity(self.prefix.len() + 50 + dir.len() + payload.len());
        out.extend_from_slice(&self.prefix);
        let pos = out.len();
        out.extend([0; 8]);
        out.extend((dir.len() as u32).to_be_bytes());
        out.extend((plain as u32).to_be_bytes());
        out.extend(flags.to_be_bytes());
        if self.version >= 7 {
            out.resize(out.len().next_multiple_of(16), 0);
        }
        // Directory, payload and prefix were bounded separately above.
        if lz4 {
            out.extend(payload);
            out.extend(dir);
        } else {
            out.extend(dir);
            out.resize(out.len().next_multiple_of(16), 0);
            out.extend(payload);
        }
        let len = out.len() as u64;
        out[pos..pos + 8].copy_from_slice(&len.to_be_bytes());
        Ok(out)
    }
}
