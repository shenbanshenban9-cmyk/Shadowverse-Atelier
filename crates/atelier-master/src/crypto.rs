//! 流相位包含未加密的文件头，分片起点是绝对文件偏移。
use crate::{Error, Result};

pub const HEADER_SKIP: usize = 0x100;

pub fn build_keystream(base: &[u8], key: i64) -> Result<Vec<u8>> {
    if base.is_empty() {
        return Err(Error::EmptyKey);
    }
    let bytes = key.to_le_bytes();
    Ok(base.iter().flat_map(|b| bytes.map(|k| b ^ k)).collect())
}

fn apply(buf: &mut [u8], stream: &[u8], start: usize) -> Result<()> {
    if stream.is_empty() {
        return Err(Error::EmptyKey);
    }
    let skip = HEADER_SKIP.saturating_sub(start);
    let phase = start.max(HEADER_SKIP) % stream.len();
    for (byte, mask) in buf
        .iter_mut()
        .skip(skip)
        .zip(stream.iter().cycle().skip(phase))
    {
        *byte ^= mask;
    }
    Ok(())
}

pub fn xor_in_place(buf: &mut [u8], keystream: &[u8]) -> Result<()> {
    apply(buf, keystream, 0)
}

pub fn decrypt_bytes(data: &[u8], base: &[u8], key: i64) -> Result<Vec<u8>> {
    decrypt_range(data, base, key, 0)
}

pub fn decrypt_range(data: &[u8], base: &[u8], key: i64, start: usize) -> Result<Vec<u8>> {
    let mut buf = data.to_vec();
    apply(&mut buf, &build_keystream(base, key)?, start)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_fixture_streams_and_ranges() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../shared/fixtures/generated");
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
        let golden: serde_json::Value = serde_json::from_slice(&read("golden.json")).unwrap();
        let xor = &golden["xor"];
        assert_eq!(xor["header_skip"], HEADER_SKIP);
        let plain = read("xor_plain.bin");
        let base = hex::decode(xor["base_hex"].as_str().unwrap()).unwrap();
        for case in xor["cases"].as_array().unwrap() {
            let seed = case["seed"].as_i64().unwrap();
            let encrypted = read(case["file"].as_str().unwrap());
            let stream = build_keystream(&base, seed).unwrap();
            assert_eq!(hex::encode(&stream), case["keystream_hex"]);
            assert_eq!(decrypt_bytes(&encrypted, &base, seed).unwrap(), plain);
            let mut buf = plain.clone();
            xor_in_place(&mut buf, &stream).unwrap();
            assert_eq!(buf, encrypted);
            for range in [0..255, 241..477, 256..333, 369..plain.len()] {
                assert_eq!(
                    decrypt_range(&buf[range.clone()], &base, seed, range.start).unwrap(),
                    plain[range]
                );
            }
        }
    }
    #[test]
    fn empty_stream_rejected() {
        assert!(build_keystream(&[], 0).is_err());
        assert!(xor_in_place(&mut [], &[]).is_err());
    }
}
