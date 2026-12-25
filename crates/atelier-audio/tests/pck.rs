use atelier_audio::{pck::*, Error};
use std::collections::BTreeMap;

const SAMPLE: &[u8] = include_bytes!("../../../shared/fixtures/generated/voice_sample.pck");
const EXTERNAL: MediaKey = MediaKey {
    bank: 201,
    media: None,
};
const INTERNAL: MediaKey = MediaKey {
    bank: 101,
    media: Some(202),
};
const EVENT: &str = "Play_dx_fixture_1";

#[test]
fn fixture_clips_and_event_chain() {
    assert_eq!(fnv1_hash(EVENT), 2866076948);
    assert_eq!(fnv1_hash(EVENT), fnv1_hash(&EVENT.to_uppercase()));
    let rows = entries(SAMPLE);
    assert_eq!(
        rows[0],
        PckEntry {
            start: 96,
            size: 48,
            offset: 60,
            media_id: 201,
            align: 16
        }
    );
    let slots = media_slots(SAMPLE).unwrap();
    let clips = clip_media(SAMPLE);
    assert_eq!(clips[&1], slots[&EXTERNAL]);
    assert_eq!(clips[&2], slots[&INTERNAL]);
    assert_eq!(
        event_media(SAMPLE, &[EVENT, "missing"]),
        BTreeMap::from([(EVENT.into(), "2".into())])
    );
    let events = BTreeMap::from([
        (EVENT.into(), "出牌时 · 联动 甲".into()),
        (EVENT.to_lowercase(), "出牌时 · 联动 乙".into()),
    ]);
    assert_eq!(labels(SAMPLE, &events)["2"], "出牌时 · 联动 甲 / 乙");
    assert_eq!(combine("出牌 · 增强1", "出牌 · 增强2"), "出牌 · 增强1 / 2");
    assert_eq!(combine("出牌 · 甲", "出牌 · 乙"), "出牌 · 甲 / 乙");
    assert_eq!(combine("出牌", "出牌"), "出牌");
    assert_eq!(combine("出牌", "攻击"), "出牌 / 攻击");
    assert_eq!(replace_media(SAMPLE, &BTreeMap::new()).unwrap(), SAMPLE);
}

fn chunk(bytes: &mut Vec<u8>, tag: &[u8; 4], value: &[u8]) {
    bytes.extend(tag);
    bytes.extend((value.len() as u32).to_le_bytes());
    bytes.extend(value);
}

#[test]
fn rebuild_aligns_tracks_in_index_order_and_preserves_other_chunks() {
    let row = entries(SAMPLE)[1];
    let chunks = bank_chunks(&SAMPLE[row.start..]).unwrap();
    let first = chunks[2].1;
    let second = &SAMPLE[96..144];
    let extra = MediaKey {
        bank: 101,
        media: Some(203),
    };
    // 目录中的 203 在 202 之前，实际字节顺序相反。
    let mut package = SAMPLE[..row.start].to_vec();
    chunk(&mut package, b"BKHD", chunks[0].1);
    let didx = [203u32, 64, 48, 202, 0, 52].map(u32::to_le_bytes).concat();
    chunk(&mut package, b"DIDX", &didx);
    chunk(&mut package, b"DATA", &[first, &[0; 12], second].concat());
    chunk(&mut package, b"HIRC", chunks[3].1);
    let size = (package.len() - row.start) as u32;
    package[row.offset + 8..row.offset + 12].copy_from_slice(&size.to_le_bytes());
    let keys: Vec<_> = ordered_media(&package)
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(keys, [EXTERNAL, INTERNAL, extra]);

    let changes = BTreeMap::from([(extra, first.to_vec()), (EXTERNAL, first.to_vec())]);
    let output = replace_media(&package, &changes).unwrap();
    let bank = entries(&output)[1];
    assert_eq!(bank.start, 160);
    assert_eq!(&output[148..160], &[0; 12]);
    let rebuilt = bank_chunks(&output[bank.start..]).unwrap();
    assert_eq!(rebuilt[0], chunks[0]);
    assert_eq!(
        rebuilt[1].1,
        [203u32, 0, 52, 202, 64, 52].map(u32::to_le_bytes).concat()
    );
    assert_eq!(rebuilt[2].1, [first, &[0; 12], first].concat());
    assert_eq!(rebuilt[3], chunks[3]);
    assert_eq!(event_media(&output, &[EVENT])[EVENT], "3");
    assert_eq!(clip_media(&output)[&3], first);
}

#[test]
fn invalid_boundaries_are_rejected() {
    for end in 0..SAMPLE.len() {
        let short = &SAMPLE[..end];
        assert!(entries(short).is_empty());
        assert!(replace_media(short, &BTreeMap::new()).is_err());
        assert!(clip_media(short).is_empty());
    }
    for pos in [12, 16, 32, 40, 44, 48] {
        let mut bad = SAMPLE.to_vec();
        bad[pos..pos + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(entries(&bad).is_empty());
    }
    let mut bad = SAMPLE.to_vec();
    bad[40..44].fill(0);
    assert!(entries(&bad).is_empty());
    assert!(bank_chunks(b"DATA\x01\0\0\0").is_err());
    assert!(bank_chunks(b"BKHD\0\0\0\0!").is_err());
    for pos in [148, 176, 184, 188] {
        let mut bad = SAMPLE.to_vec();
        bad[pos..pos + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(media_slots(&bad).is_err());
        assert!(ordered_media(&bad).is_err());
        assert!(event_media(&bad, &[EVENT]).is_empty());
    }
    let mut bad = SAMPLE.to_vec();
    bad[265..269].fill(0xff); // HIRC 中第一个对象的长度越界。
    assert!(event_media(&bad, &[EVENT]).is_empty());
    let mut bad = SAMPLE.to_vec();
    bad[176..180].copy_from_slice(&11u32.to_le_bytes());
    bad.remove(191);
    bad[44..48].copy_from_slice(&166u32.to_le_bytes());
    assert!(matches!(media_slots(&bad), Err(Error::Bank(_))));
    let mut wem = SAMPLE[96..144].to_vec();
    validate_wem(&wem).unwrap();
    let unknown = MediaKey {
        bank: 999,
        media: None,
    };
    assert!(matches!(
        replace_media(SAMPLE, &BTreeMap::from([(unknown, wem.clone())])),
        Err(Error::MissingMedia(_))
    ));
    for i in [0, 4, 8] {
        wem[i] ^= 1;
        assert!(validate_wem(&wem).is_err());
        wem[i] ^= 1;
    }
    wem.pop();
    assert!(matches!(
        replace_media(SAMPLE, &BTreeMap::from([(EXTERNAL, wem)])),
        Err(Error::Wem)
    ));
}
