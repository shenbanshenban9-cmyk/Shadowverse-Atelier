//! 主界面 Spine 时间线的语音事件重绑定。
use crate::{Error, Result};
use regex::bytes::Regex;
use serde_json::Value;

pub fn encode_varint(mut value: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value > 127 {
        bytes.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

fn rewrite(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::String(s) => *s = s.replace(from, to),
        Value::Array(items) => {
            for item in items {
                rewrite(item, from, to);
            }
        }
        Value::Object(map) => {
            for (key, mut item) in std::mem::take(map) {
                rewrite(&mut item, from, to);
                map.insert(key.replace(from, to), item);
            }
        }
        _ => {}
    }
}

pub fn rebind_home_spine_json(raw: &[u8], target: u32, donor: u32) -> Result<Vec<u8>> {
    let mut document = serde_json::from_slice(raw)?;
    rewrite(
        &mut document,
        &format!("dx_home_{donor}_"),
        &format!("dx_home_{target}_"),
    );
    Ok(serde_json::to_vec(&document)?)
}

pub fn rebind_home_spine_skel(raw: &[u8], target: u32, donor: u32) -> Result<Vec<u8>> {
    let from = format!("dx_home_{donor}_");
    let to = format!("dx_home_{target}_");
    let pattern = Regex::new(&format!(
        r"(?:(?:1_JP|2_US|JP|US)/)?(?:Play_)?{from}[A-Za-z0-9_]+(?: ?\.mp3)?"
    ))?;
    let mut result = Vec::with_capacity(raw.len());
    let mut pos = 0;
    for event in pattern.find_iter(raw) {
        // Spine 的非空字符串前缀记录 UTF-8 字节数加一。
        let length = encode_varint(event.len() + 1);
        let start = event
            .start()
            .checked_sub(length.len())
            .ok_or(Error::SpineLength)?;
        if start < pos || raw[start..event.start()] != length {
            return Err(Error::SpineLength);
        }
        let before = std::str::from_utf8(event.as_bytes()).map_err(|_| Error::SpineLength)?;
        let after = before.replace(&from, &to);
        result.extend_from_slice(&raw[pos..start]);
        result.extend(encode_varint(after.len() + 1));
        result.extend_from_slice(after.as_bytes());
        pos = event.end();
    }
    result.extend_from_slice(&raw[pos..]);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_names_keys_and_order() {
        let raw =
            r#"{"事件":{"dx_home_1005_1":["Play_dx_home_1005_2",1,true]},"a":"dx_home_10050_1"}"#;
        let changed = rebind_home_spine_json(raw.as_bytes(), 107541102, 1005).unwrap();
        assert_eq!(changed, raw.replace("1005_", "107541102_").as_bytes());
        assert_eq!(
            rebind_home_spine_json(&changed, 1005, 107541102).unwrap(),
            raw.as_bytes()
        );
        assert!(rebind_home_spine_json(b"{", 1, 2).is_err());
    }

    #[test]
    fn skel_varint_boundary_and_multiple_events() {
        assert_eq!(encode_varint(127), [127]);
        assert_eq!(encode_varint(128), [128, 1]);
        assert_eq!(encode_varint(16384), [128, 128, 1]);
        let skel = |id| {
            let mut raw = vec![0xff];
            for event in [
                format!("1_JP/Play_dx_home_{id}_{}.mp3", "x".repeat(99)),
                format!("2_US/dx_home_{id}_2"),
                format!("dx_home_{id}_3"),
                format!("JP/dx_home_{id}_1_jpn.mp3"),
                format!("US/dx_home_{id}_2_eng.mp3"),
                format!("1_JP/dx_home_{id}_1_jpn .mp3"),
            ] {
                raw.extend(encode_varint(event.len() + 1));
                raw.extend(event.bytes());
            }
            raw
        };
        let short = skel(1005);
        let long = skel(107541102);
        assert_eq!(short[1], 127);
        assert_eq!(&long[1..3], &[132, 1]);
        assert_eq!(
            rebind_home_spine_skel(&short, 107541102, 1005).unwrap(),
            long
        );
        assert_eq!(
            rebind_home_spine_skel(&long, 1005, 107541102).unwrap(),
            short
        );
        let mut bad = long;
        bad[1] -= 1;
        assert!(matches!(
            rebind_home_spine_skel(&bad, 1005, 107541102),
            Err(Error::SpineLength)
        ));
        assert!(rebind_home_spine_skel(b"dx_home_1005_1", 1, 1005).is_err());
    }
}
