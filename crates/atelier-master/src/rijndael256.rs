//! Rijndael Nb=Nk=8，列优先存储。仅用于兼容客户端 ProjectPrefs。
use crate::{Error, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::BTreeMap;

const NB: usize = 8;
const BLOCK: usize = 4 * NB;
const ROUNDS: usize = 14;
const SHIFTS: [usize; 4] = [0, 1, 3, 4];
pub type Block = [u8; BLOCK];

const fn mul(mut a: u8, mut b: u8) -> u8 {
    let mut out = 0;
    while b != 0 {
        if b & 1 != 0 {
            out ^= a;
        }
        a = (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 };
        b >>= 1;
    }
    out
}

// GF(2^8) 乘法逆元 x^254，再做仿射变换。编译时生成正反表。
const fn boxes() -> ([u8; 256], [u8; 256]) {
    let (mut forward, mut inverse) = ([0; 256], [0; 256]);
    let mut i = 0;
    while i < 256 {
        let mut x = i as u8;
        let mut inv = 1;
        let mut exp = 254;
        while exp != 0 {
            if exp & 1 != 0 {
                inv = mul(inv, x);
            }
            x = mul(x, x);
            exp >>= 1;
        }
        let s = inv
            ^ inv.rotate_left(1)
            ^ inv.rotate_left(2)
            ^ inv.rotate_left(3)
            ^ inv.rotate_left(4)
            ^ 0x63;
        forward[i] = s;
        inverse[s as usize] = i as u8;
        i += 1;
    }
    (forward, inverse)
}
const SBOX: [u8; 256] = boxes().0;
const INV: [u8; 256] = boxes().1;

fn shift_rows(state: &mut Block, inverse: bool) {
    let old = *state;
    for (row, shift) in SHIFTS.into_iter().enumerate() {
        let shift = if inverse { NB - shift } else { shift };
        for col in 0..NB {
            state[4 * col + row] = old[4 * ((col + shift) % NB) + row];
        }
    }
}

fn mix_columns(state: &mut Block, coefficients: [u8; 4]) {
    for column in state.as_chunks_mut::<4>().0 {
        let mut result = [0; 4];
        for (i, r) in result.iter_mut().enumerate() {
            for (j, c) in coefficients.iter().enumerate() {
                *r ^= mul(column[(i + j) % 4], *c);
            }
        }
        column.copy_from_slice(&result);
    }
}
fn xor(state: &mut Block, mask: &Block) {
    for (a, b) in state.iter_mut().zip(mask) {
        *a ^= b;
    }
}

pub struct Rijndael256 {
    keys: [Block; ROUNDS + 1],
}
impl Rijndael256 {
    pub fn new(key: Block) -> Self {
        let mut keys = [[0; BLOCK]; ROUNDS + 1];
        keys[0] = key;
        let mut rc = 1;
        for round in 1..=ROUNDS {
            let prev = keys[round - 1];
            let mut word: [u8; 4] = prev[BLOCK - 4..].try_into().unwrap();
            word.rotate_left(1);
            word = word.map(|v| SBOX[v as usize]);
            word[0] ^= rc;
            rc = mul(rc, 2);
            for col in 0..NB {
                if col == 4 {
                    word = word.map(|v| SBOX[v as usize]);
                }
                for (row, byte) in word.iter_mut().enumerate() {
                    let i = col * 4 + row;
                    *byte ^= prev[i];
                    keys[round][i] = *byte;
                }
            }
        }
        Self { keys }
    }
    pub fn encrypt_block(&self, mut state: Block) -> Block {
        xor(&mut state, &self.keys[0]);
        for (round, key) in self.keys.iter().enumerate().skip(1) {
            state = state.map(|x| SBOX[x as usize]);
            shift_rows(&mut state, false);
            if round != ROUNDS {
                mix_columns(&mut state, [2, 3, 1, 1]);
            }
            xor(&mut state, key);
        }
        state
    }
    pub fn decrypt_block(&self, mut state: Block) -> Block {
        xor(&mut state, &self.keys[ROUNDS]);
        for round in (0..ROUNDS).rev() {
            shift_rows(&mut state, true);
            state = state.map(|x| INV[x as usize]);
            xor(&mut state, &self.keys[round]);
            if round != 0 {
                mix_columns(&mut state, [14, 11, 13, 9]);
            }
        }
        state
    }
    pub fn encrypt_cbc(&self, mut iv: Block, data: &[u8]) -> Vec<u8> {
        let pad = BLOCK - data.len() % BLOCK;
        let mut output = data.to_vec();
        output.resize(data.len() + pad, pad as u8);
        for chunk in output.as_chunks_mut::<BLOCK>().0 {
            xor(&mut iv, chunk);
            iv = self.encrypt_block(iv);
            chunk.copy_from_slice(&iv);
        }
        output
    }
    pub fn decrypt_cbc(&self, mut iv: Block, data: &[u8]) -> Result<Vec<u8>> {
        if data.is_empty() || !data.len().is_multiple_of(BLOCK) {
            return Err(Error::Prefs("密文长度无效"));
        }
        let mut output = Vec::with_capacity(data.len());
        for &encrypted in data.as_chunks::<BLOCK>().0 {
            let mut plain = self.decrypt_block(encrypted);
            xor(&mut plain, &iv);
            output.extend(plain);
            iv = encrypted;
        }
        let pad = output[output.len() - 1] as usize;
        if !(1..=BLOCK).contains(&pad)
            || !output[output.len() - pad..]
                .iter()
                .all(|&v| v as usize == pad)
        {
            return Err(Error::Prefs("PKCS7 填充无效"));
        }
        output.truncate(output.len() - pad);
        Ok(output)
    }
}

const KEY: &str = "OnOFurwfBWIQHlCBf/2aHsQRvP2BGxGZcMfJf13Bcao=";
const IV: &str = "CNMAeKOLwe84toAHQcJBapYARVF4CZnbmk7aSsjIpHI=";
fn fixed(encoded: &str) -> Block {
    STANDARD.decode(encoded).unwrap().try_into().unwrap()
}

pub fn parse_project_prefs(raw: &[u8]) -> Result<BTreeMap<String, String>> {
    if raw.get(32..45) != Some(b"_ProjectPrefs") {
        return Err(Error::Prefs("未找到 _ProjectPrefs"));
    }
    let incomplete = || Error::Prefs("数据不完整");
    let number = |pos: usize| -> Result<usize> {
        Ok(u32::from_le_bytes(
            raw.get(pos..pos + 4)
                .ok_or_else(incomplete)?
                .try_into()
                .unwrap(),
        ) as usize)
    };
    let count = number(48)?;
    if !(1..1000).contains(&count) {
        return Err(Error::Prefs("键值对数量异常"));
    }
    let mut pos = 52;
    let cipher = Rijndael256::new(fixed(KEY));
    let iv = fixed(IV);
    let mut read = || -> Result<String> {
        let size = number(pos)?;
        pos += 4;
        let end = pos.checked_add(size).ok_or_else(incomplete)?;
        let encoded = raw.get(pos..end).ok_or_else(incomplete)?;
        pos = end.next_multiple_of(4);
        let encrypted = STANDARD
            .decode(encoded)
            .map_err(|_| Error::Prefs("Base64 格式无效"))?;
        String::from_utf8(cipher.decrypt_cbc(iv, &encrypted)?)
            .map_err(|_| Error::Prefs("解密后不是 UTF-8"))
    };
    (0..count).map(|_| Ok((read()?, read()?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    // 独立向量由 py3rijndael 0.3.3 生成，block_size=32。
    #[test]
    fn block_and_row_shifts() {
        let key = std::array::from_fn(|i| i as u8);
        let cipher = Rijndael256::new(key);
        let encrypted = cipher.encrypt_block(key);
        assert_eq!(
            hex::encode(encrypted),
            "623d2bd4ca3796dc3d02ecf2f37fb637fd3da58509cebb67ab9265b04db51e7d"
        );
        assert_eq!(cipher.decrypt_block(encrypted), key);
        let mut shifted = key;
        shift_rows(&mut shifted, false);
        assert_eq!(&shifted[..4], &[0, 5, 14, 19]);
        shift_rows(&mut shifted, true);
        assert_eq!(shifted, key);
    }
    #[test]
    fn cbc_with_full_padding_block() {
        let cipher = Rijndael256::new(std::array::from_fn(|i| i as u8));
        let iv = std::array::from_fn(|i| 31 - i as u8);
        let plain = (0..64).collect::<Vec<u8>>();
        let mut data = cipher.encrypt_cbc(iv, &plain);
        assert_eq!(
            hex::encode(&data),
            concat!(
                "6e3c09e1c855fc06b57f4d341ce6dbae5e019744c51ba4c96a280fe837cf13bf",
                "08226677c0cc01920014133caa9b3e9cf4025025621214e272680822a1d151b5",
                "b5d5458e0f1afade4753dd01d5043ffbfe5496aa0531b24076ce847eb7da8120"
            )
        );
        assert_eq!(cipher.decrypt_cbc(iv, &data).unwrap(), plain);
        data[BLOCK] ^= 1;
        assert!(cipher.decrypt_cbc(iv, &data).is_err());
        assert!(cipher.decrypt_cbc(iv, &data[1..]).is_err());
    }
    #[test]
    fn synthetic_preferences() {
        let cipher = Rijndael256::new(fixed(KEY));
        let encrypt = |s: &str| cipher.encrypt_cbc(fixed(IV), s.as_bytes());
        assert_eq!(
            hex::encode(encrypt("sqlite3mcCipherType")),
            "ea2d70106e80735a942561f76f29f84fcabbcb6c11443d3496d5fe818b10a343"
        );
        let mut raw = vec![0; 48];
        raw[32..45].copy_from_slice(b"_ProjectPrefs");
        raw.extend(2u32.to_le_bytes());
        for s in [
            "sqlite3mcCipherType",
            "4",
            "sqlite3mcKey",
            "合成 key 0123456789abcdef0123456789abcdef",
        ] {
            let encoded = STANDARD.encode(encrypt(s));
            raw.extend((encoded.len() as u32).to_le_bytes());
            raw.extend(encoded.as_bytes());
        }
        let prefs = parse_project_prefs(&raw).unwrap();
        assert_eq!(prefs["sqlite3mcCipherType"], "4");
        assert_eq!(
            prefs["sqlite3mcKey"],
            "合成 key 0123456789abcdef0123456789abcdef"
        );
        raw.pop();
        assert!(parse_project_prefs(&raw).is_err());
        raw[48..52].copy_from_slice(&1000u32.to_le_bytes());
        assert!(parse_project_prefs(&raw).is_err());
        assert!(parse_project_prefs(&[]).is_err());
    }
}
