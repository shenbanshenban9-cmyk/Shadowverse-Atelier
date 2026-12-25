//! UnityFS v6–8. Directory order is independent of physical block offsets.
use crate::binary::{check, disjoint, span, Reader, Writer, MAX_COUNT, MAX_DATA, MAX_NAME};
use crate::{Error, Result};
use lzma_rs::decompress::{Options, UnpackedSize};
use std::collections::HashSet;

const MAX_BLOCK: usize = 96 << 20;
const CHUNK: usize = 128 << 10;
pub const MAX_ARCHIVE: usize = MAX_DATA + MAX_BLOCK + (1 << 16);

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
        check(data.len(), MAX_ARCHIVE, "archive")?;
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
            let range = span(total, len, MAX_DATA)?;
            total = range.end;
            spans.push((blocks.take(size)?, range, mode));
        }
        let mut entries = Vec::new();
        let mut names = HashSet::new();
        for _ in 0..count(&mut info, 21)? {
            let range = span(info.be64()?.try_into()?, info.be64()?.try_into()?, total)?;
            let flags = info.be32()?;
            let name = info.cstr()?;
            if !names.insert(name) {
                return Err(Error::Invalid("duplicate bundle entry"));
            }
            entries.push((name, flags, range));
        }
        disjoint(entries.iter().map(|e| e.2.clone()).collect())?;
        let mut raw = vec![0; total];
        for (src, range, mode) in spans {
            decode(src, &mut raw[range], mode.into())?;
        }
        let files = entries
            .into_iter()
            .map(|(name, flags, range)| BundleEntry {
                name: name.into(),
                flags,
                data: raw[range].to_vec(),
            })
            .collect();
        Ok(Self {
            prefix,
            version,
            files,
        })
    }

    pub fn encode(&self, compression: BundleCompression) -> Result<Vec<u8>> {
        if self.files.is_empty() {
            return Err(Error::Invalid("empty archive"));
        }
        check(self.files.len(), MAX_COUNT, "file count")?;
        let mut raw = Writer::default();
        let mut names = HashSet::new();
        let mut nodes = Writer::default();
        for file in &self.files {
            check(file.name.len(), MAX_NAME, "file name")?;
            if file.name.contains('\0') || !names.insert(&file.name) {
                return Err(Error::Invalid("bundle entry name"));
            }
            nodes.push(&(raw.0.len() as u64).to_be_bytes())?;
            nodes.push(&(file.data.len() as u64).to_be_bytes())?;
            nodes.push(&file.flags.to_be_bytes())?;
            nodes.push(file.name.as_bytes())?;
            nodes.push(&[0])?;
            check(nodes.0.len(), MAX_BLOCK, "directory")?;
            raw.push(&file.data)?;
        }
        let lz4 = compression == BundleCompression::Lz4;
        let chunk = if lz4 { CHUNK } else { MAX_DATA };
        let n = raw.0.len().div_ceil(chunk).max(1);
        let mut info = vec![0; 16];
        info.extend((n as u32).to_be_bytes());
        let mut payload = Vec::with_capacity(raw.0.len());
        for i in 0..n {
            let block = &raw.0[i * chunk..((i + 1) * chunk).min(raw.0.len())];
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
        drop(raw);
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
