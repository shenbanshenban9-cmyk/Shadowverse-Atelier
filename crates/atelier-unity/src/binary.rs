use crate::{Error, Result};
use std::ops::Range;

pub const MAX_DATA: usize = 192 << 20;
pub const MAX_COUNT: usize = 65536;
pub const MAX_NAME: usize = 4096;

pub fn check(n: usize, limit: usize, what: &'static str) -> Result<usize> {
    if n > limit {
        Err(Error::Limit(what))
    } else {
        Ok(n)
    }
}

pub fn span(start: usize, len: usize, end: usize) -> Result<Range<usize>> {
    if start > end || len > end - start {
        return Err(Error::Bounds(start));
    }
    Ok(start..start + len)
}

pub fn disjoint(mut spans: Vec<Range<usize>>) -> Result<()> {
    spans.retain(|s| !s.is_empty());
    spans.sort_unstable_by_key(|s| s.start);
    if spans.windows(2).any(|w| w[0].end > w[1].start) {
        return Err(Error::Invalid("overlapping sections"));
    }
    Ok(())
}

pub struct Reader<'a> {
    data: &'a [u8],
    pub pos: usize,
}
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let range = span(self.pos, n, self.data.len())?;
        self.pos = range.end;
        Ok(&self.data[range])
    }
    pub fn align(&mut self, n: usize) -> Result<()> {
        self.take((n - self.pos % n) % n)?;
        Ok(())
    }
    pub fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| Error::Bounds(self.pos))
    }
    pub fn be32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.bytes()?))
    }
    pub fn be64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.bytes()?))
    }
    pub fn int(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.bytes()?))
    }
    pub fn long(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.bytes()?))
    }
    pub fn count(&mut self, max: usize) -> Result<usize> {
        check(usize::try_from(self.int()?)?, max, "count")
    }
    pub fn cstr(&mut self) -> Result<&'a str> {
        let n = self.data[self.pos..]
            .iter()
            .take(MAX_NAME + 1)
            .position(|&b| b == 0)
            .ok_or(Error::Invalid("unterminated or oversized string"))?;
        Ok(std::str::from_utf8(&self.take(n + 1)?[..n])?)
    }
}

/// All lengths are bounded below i32::MAX before conversion to Unity counts.
#[derive(Default)]
pub struct Writer(pub Vec<u8>);
impl Writer {
    pub fn push(&mut self, data: &[u8]) -> Result<()> {
        span(self.0.len(), data.len(), MAX_DATA)?;
        self.0.extend_from_slice(data);
        Ok(())
    }
    pub fn count(&mut self, n: usize) -> Result<()> {
        self.push(&i32::try_from(n)?.to_le_bytes())
    }
    pub fn align(&mut self, n: usize) -> Result<()> {
        self.push(&[0; 16][..(n - self.0.len() % n) % n])
    }
}
