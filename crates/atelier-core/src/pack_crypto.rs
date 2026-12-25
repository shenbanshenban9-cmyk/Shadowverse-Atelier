//! SVATELIER v2. The embedded format key is shared by all clients.
use crate::{transaction::atomic_write, Result};
use aes_gcm::{aead::AeadInPlace, Aes256Gcm, KeyInit, Nonce, Tag};
use anyhow::{anyhow, ensure};
use blake2::{
    digest::{consts::U32, Mac},
    Blake2bMac,
};
use std::{fs, path::Path};

pub const MAGIC: &[u8; 10] = b"SVATELIER\x02";
pub const LEGACY_V1_MAGIC: &[u8; 10] = b"SVATELIER\x01";
pub const FORMAT_KEY: [u8; 32] = [
    0x39, 0x55, 0x99, 0xe6, 0x00, 0x45, 0x10, 0xa3, 0x88, 0x5e, 0xe1, 0x64, 0x8e, 0x5c, 0x85, 0xc6,
    0x21, 0x6c, 0xba, 0xab, 0x68, 0x22, 0xb8, 0x73, 0x40, 0x07, 0x42, 0xc5, 0xd8, 0x28, 0xa1, 0xdf,
];
const HEADER: usize = MAGIC.len() + 16 + 12;
const AUTH_ERROR: &str = "配置文件已损坏或被修改，认证失败";

fn derive(salt: &[u8]) -> [u8; 32] {
    let mut mac = <Blake2bMac<U32> as Mac>::new_from_slice(&FORMAT_KEY).expect("32-byte key");
    mac.update(salt);
    mac.finalize().into_bytes().into()
}

/// Only supply a fixed salt and nonce for reproducible fixtures. Reuse compromises GCM.
pub fn encrypt_pack_bytes(
    plain: &[u8],
    parameters: Option<([u8; 16], [u8; 12])>,
) -> Result<Vec<u8>> {
    let (salt, nonce) = match parameters {
        Some(pair) => pair,
        None => {
            let mut salt = [0; 16];
            let mut nonce = [0; 12];
            getrandom::fill(&mut salt)?;
            getrandom::fill(&mut nonce)?;
            (salt, nonce)
        }
    };
    let mut pack = Vec::with_capacity(HEADER + plain.len() + 16);
    pack.extend_from_slice(MAGIC);
    pack.extend_from_slice(&salt);
    pack.extend_from_slice(&nonce);
    pack.extend_from_slice(plain);
    let (aad, data) = pack.split_at_mut(HEADER);
    let cipher = Aes256Gcm::new(&derive(&salt).into());
    let tag = cipher
        .encrypt_in_place_detached(&nonce.into(), aad, data)
        .map_err(|_| anyhow!("配置加密失败"))?;
    pack.extend_from_slice(&tag);
    Ok(pack)
}

pub fn decrypt_pack_bytes(pack: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        !pack.starts_with(LEGACY_V1_MAGIC),
        "这是旧版口令配置，请用旧版工坊导入后，再用新版重新导出"
    );
    ensure!(
        pack.len() >= HEADER + 16 && pack.starts_with(MAGIC),
        AUTH_ERROR
    );
    let (aad, payload) = pack.split_at(HEADER);
    let (salt, nonce) = aad[MAGIC.len()..].split_at(16);
    let (encrypted, tag) = payload.split_at(payload.len() - 16);
    let mut data = encrypted.to_vec();
    Aes256Gcm::new(&derive(salt).into())
        .decrypt_in_place_detached(
            Nonce::from_slice(nonce),
            aad,
            &mut data,
            Tag::from_slice(tag),
        )
        .map_err(|_| anyhow!(AUTH_ERROR))?;
    Ok(data)
}

pub fn encrypt_pack_file(
    input: &Path,
    output: &Path,
    parameters: Option<([u8; 16], [u8; 12])>,
) -> Result<()> {
    atomic_write(output, &encrypt_pack_bytes(&fs::read(input)?, parameters)?)
}

pub fn decrypt_pack_file(input: &Path, output: &Path) -> Result<()> {
    atomic_write(output, &decrypt_pack_bytes(&fs::read(input)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    const PACK: &[u8] = include_bytes!("../../../shared/fixtures/generated/sample_pack.svatelier");
    #[test]
    fn python_fixture() -> Result<()> {
        let zip = include_bytes!("../../../shared/fixtures/generated/sample_pack.zip");
        let salt = std::array::from_fn(|i| i as u8);
        let nonce = std::array::from_fn(|i| 16 + i as u8);
        assert_eq!(
            hex::encode(derive(&salt)),
            "04aa5756817b4a375f07218e8333b1ff51997e6e5d34754bcf18543f5579ba15"
        );
        assert_eq!(encrypt_pack_bytes(zip, Some((salt, nonce)))?, PACK);
        assert_eq!(decrypt_pack_bytes(PACK)?, zip);
        Ok(())
    }
    #[test]
    fn authenticated_envelope() -> Result<()> {
        let a = encrypt_pack_bytes(&[], None)?;
        assert_ne!(a, encrypt_pack_bytes(&[], None)?);
        assert!(decrypt_pack_bytes(&a)?.is_empty());
        for i in [0, 10, 26, 38, PACK.len() - 1] {
            let mut copy = PACK.to_vec();
            copy[i] ^= 1;
            assert!(decrypt_pack_bytes(&copy).is_err());
            assert!(decrypt_pack_bytes(&PACK[..i]).is_err());
        }
        Ok(())
    }
}
