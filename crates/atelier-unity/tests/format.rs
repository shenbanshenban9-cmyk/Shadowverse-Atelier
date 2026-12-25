//! Independent binary fixtures, including layouts that the UnityPy writer normalizes.
use atelier_unity::{
    collect_pptrs, flatten_bundle, parse_schema, read_tree, replace_aligned_string,
    validate_references, visit_pptrs_mut, write_tree, BundleArchive, BundleCompression,
    BundleEntry, ClassId, Error, SerializedFile, TreeValue, TypeNode,
};

fn archive(version: u32) -> Vec<u8> {
    let mut out = b"UnityFS\0".to_vec();
    out.extend(version.to_be_bytes());
    out.extend(b"5.x.x\0rev\0");
    let size = out.len();
    out.extend([0; 8]);
    out.extend(78u32.to_be_bytes());
    out.extend(78u32.to_be_bytes());
    out.extend(0x40u32.to_be_bytes());
    if version >= 7 {
        out.resize(out.len().next_multiple_of(16), 0);
    }
    out.extend([0; 16]);
    out.extend(1u32.to_be_bytes());
    out.extend(6u32.to_be_bytes());
    out.extend(6u32.to_be_bytes());
    out.extend([0; 2]);
    out.extend(2u32.to_be_bytes());
    for (offset, flag, name) in [(3u64, 4u32, b'A'), (0, 0, b'B')] {
        out.extend(offset.to_be_bytes());
        out.extend(3u64.to_be_bytes());
        out.extend(flag.to_be_bytes());
        out.extend([name, 0]);
    }
    out.extend(b"abcdef");
    let len = out.len() as u64;
    out[size..size + 8].copy_from_slice(&len.to_be_bytes());
    out
}

#[test]
fn all_headers_preserve_directory_order_prefix_and_flags() {
    for version in 6..=8 {
        let a = BundleArchive::parse(&archive(version)).unwrap();
        assert_eq!(a.version(), version);
        for mode in [BundleCompression::None, BundleCompression::Lz4] {
            let b = BundleArchive::parse(&a.encode(mode).unwrap()).unwrap();
            assert_eq!(a.prefix(), b.prefix());
            assert_eq!(
                (&*b.files[0].name, b.files[0].flags, &b.files[0].data[..]),
                ("A", 4, &b"def"[..])
            );
            assert_eq!(
                (&*b.files[1].name, b.files[1].flags, &b.files[1].data[..]),
                ("B", 0, &b"abc"[..])
            );
        }
    }
}

#[test]
fn mixed_lz4_blocks_fall_back_for_short_payload() {
    let mut a = BundleArchive::parse(&archive(8)).unwrap();
    a.files[0].data = vec![5; 128 << 10];
    let out = a.encode(BundleCompression::Lz4).unwrap();
    let fields = &out[a.prefix().len() + 8..];
    let packed = u32::from_be_bytes(fields[..4].try_into().unwrap()) as usize;
    let plain = u32::from_be_bytes(fields[4..8].try_into().unwrap()) as usize;
    let dir = lz4_flex::decompress(&out[out.len() - packed..], plain).unwrap();
    assert_eq!(&dir[16..20], &2u32.to_be_bytes());
    assert_eq!(&dir[28..30], &[0, 2]);
    assert_eq!(&dir[38..40], &[0, 0]);
    let b = BundleArchive::parse(&out).unwrap();
    assert_eq!(b.files[1].data, b"abc");
}

#[test]
fn invalid_archive_offsets_counts_overlap_and_truncation() {
    let raw = archive(8);
    for end in 0..raw.len() {
        assert!(BundleArchive::parse(&raw[..end]).is_err());
    }
    let dir = raw.len() - 84;
    for (pos, value) in [
        (16, 0),
        (16, 65537),
        (20, u32::MAX),
        (24, 9),
        (30, u32::MAX),
        (34, u32::MAX),
        (38, 2),
        (60, 1),
    ] {
        let mut bad = raw.clone();
        bad[dir + pos..dir + pos + 4].copy_from_slice(&value.to_be_bytes());
        assert!(BundleArchive::parse(&bad).is_err(), "directory @ {pos}");
    }
    let mut bad = raw;
    bad[dir + 76] = b'A';
    assert!(BundleArchive::parse(&bad).is_err());
}

fn record(level: u8, ty: u32, name: u32, size: i32) -> Vec<u8> {
    let mut v = vec![1, 0, level, 0];
    v.extend(ty.to_le_bytes());
    v.extend(name.to_le_bytes());
    v.extend(size.to_le_bytes());
    v.extend([0; 16]);
    v
}
const COMMON: u32 = 1 << 31;
#[test]
fn schema_offsets_and_levels_are_checked() {
    let root = record(0, COMMON | 847, COMMON | 55, -1);
    let mut data = root.clone();
    data.extend(record(1, COMMON | 840, 0, -1));
    data.extend(b"title\0");
    let node = parse_schema(&data, 2, 6).unwrap();
    assert_eq!(&*node.type_name, "TextAsset");
    assert_eq!(&*node.children[0].name, "title");
    for (index, value) in [(34, 0), (34, 2), (34, 129), (36, 255), (40, 6), (69, 1)] {
        let mut bad = data.clone();
        bad[index] = value;
        assert!(parse_schema(&bad, 2, 6).is_err());
    }
    assert!(parse_schema(&root, usize::MAX, 0).is_err());
    assert!(parse_schema(&root, 1, usize::MAX).is_err());
}
fn leaf(ty: &str, name: &str, size: i32) -> TypeNode {
    TypeNode {
        type_name: ty.into(),
        name: name.into(),
        size,
        flags: 0,
        level: 0,
        children: Default::default(),
    }
}
fn array(item: TypeNode) -> TypeNode {
    TypeNode {
        children: vec![leaf("int", "size", 4), item].into(),
        flags: 0x4000,
        ..leaf("Array", "Array", -1)
    }
}

#[test]
fn untouched_nan_and_non_utf8_bytes_survive_edits() {
    let node = TypeNode {
        children: vec![
            leaf("float", "f", 4),
            leaf("string", "s", -1),
            leaf("bool", "b", 1),
        ]
        .into(),
        ..leaf("Test", "Base", -1)
    };
    let raw = [1, 0, 192, 127, 1, 0, 0, 0, 255, 0, 0, 0, 1];
    let mut tree = read_tree(&node, &raw).unwrap();
    assert!(tree.get("f").unwrap().as_f32().unwrap().is_nan());
    assert!(tree.get_mut("f").unwrap().set_f32(f32::INFINITY).is_err());
    assert!(tree.get("s").unwrap().as_str().is_err());
    assert!(tree.get("b").unwrap().as_bool().unwrap());
    tree.get_mut("b").unwrap().set_bool(false).unwrap();
    assert_eq!(&write_tree(&tree).unwrap()[..12], &raw[..12]);
    tree.get_mut("s").unwrap().set_str("测试").unwrap();
    tree.get_mut("f").unwrap().set_f32(0.25).unwrap();
    let edited = read_tree(&node, &write_tree(&tree).unwrap()).unwrap();
    assert_eq!(edited.get("s").unwrap().as_str().unwrap(), "测试");
    assert_eq!(edited.get("f").unwrap().as_f32().unwrap(), 0.25);
}

#[test]
fn array_fast_path_and_nested_pptrs() {
    let bytes = array(leaf("UInt8", "data", 1));
    let mut value = TreeValue::empty(&bytes).unwrap();
    value.set_bytes([1, 2, 3]).unwrap();
    let raw = write_tree(&value).unwrap();
    assert_eq!(raw, [3, 0, 0, 0, 1, 2, 3, 0]);
    assert_eq!(read_tree(&bytes, &raw).unwrap().bytes().unwrap(), [1, 2, 3]);
    let ptr = TypeNode {
        children: vec![leaf("int", "m_FileID", 4), leaf("SInt64", "m_PathID", 8)].into(),
        ..leaf("PPtr<Object>", "data", 12)
    };
    let schema = array(ptr.clone());
    let mut values = TreeValue::empty(&schema).unwrap();
    values
        .array_elements_mut()
        .unwrap()
        .push(TreeValue::empty(&ptr).unwrap());
    visit_pptrs_mut(&mut values, |_, _| Ok((7, i64::MIN))).unwrap();
    let read = read_tree(&schema, &write_tree(&values).unwrap()).unwrap();
    assert_eq!(read.array_elements().unwrap().len(), 1);
    assert_eq!(collect_pptrs(&read).unwrap(), [(7, i64::MIN)]);
}

#[test]
fn bad_lengths_padding_and_integer_overflow() {
    let schema = array(leaf("int", "data", 4));
    for n in [-1i32, 1, 1_000_001, i32::MAX] {
        assert!(read_tree(&schema, &n.to_le_bytes()).is_err());
    }
    assert!(read_tree(&leaf("string", "title", -1), &[1, 0, 0, 0, 1]).is_err());
    assert!(read_tree(&leaf("int", "x", 4), &[0; 5]).is_err());
    assert!(TreeValue::empty(&leaf("Bad", "x", i32::MAX)).is_err());
    let mut value = TreeValue::empty(&leaf("UInt8", "byte", 1)).unwrap();
    assert!(value.set_i64(256).is_err());
    assert!(value.set_i64(-1).is_err());
    assert!(value.set_bytes([1, 2]).is_err());
}

#[test]
fn aligned_replacement_changes_every_match_and_preserves_tail() {
    let mut raw = b"\x01\0\0\0a\0\0\0".repeat(2);
    raw.push(123);
    let out = replace_aligned_string(&raw, "a", "abcde").unwrap();
    assert_eq!(out.len(), 25);
    assert_eq!(replace_aligned_string(&out, "abcde", "a").unwrap(), raw);
    assert!(replace_aligned_string(&raw[..5], "a", "b").is_err());
}

// One pointer object with an optional script index and a self type dependency.
fn cab(class: i32, id: i64, fid: i32, pid: i64) -> Vec<u8> {
    let mut data = vec![0; 48];
    data[8..12].copy_from_slice(&22u32.to_be_bytes());
    data.extend(b"2022.3.21f1\0\x05\0\0\0\x01");
    data.extend(1i32.to_le_bytes());
    data.extend(class.to_le_bytes());
    data.push(0);
    if class == ClassId::MONO_BEHAVIOUR {
        data.extend([0; 18]);
    } else {
        data.extend([255; 2]);
    }
    data.extend([0; 16]);
    data.extend(3i32.to_le_bytes());
    let names = b"m_FileID\0m_PathID\0";
    data.extend((names.len() as i32).to_le_bytes());
    data.extend(record(0, COMMON | 633, COMMON | 55, 12));
    data.extend(record(1, COMMON | 222, 0, 4));
    data.extend(record(1, COMMON | 814, 9, 8));
    data.extend(names);
    data.extend(1i32.to_le_bytes());
    data.extend(0i32.to_le_bytes());
    data.extend(1i32.to_le_bytes());
    data.resize(data.len().next_multiple_of(4), 0);
    data.extend(id.to_le_bytes());
    data.extend(0i64.to_le_bytes());
    data.extend(12i32.to_le_bytes());
    data.extend(0i32.to_le_bytes());
    data.extend(1i32.to_le_bytes());
    data.extend(0i32.to_le_bytes());
    data.extend(id.to_le_bytes());
    data.extend([0; 8]);
    data.extend(b"user\0");
    let size = (data.len() - 48) as u32;
    data.resize(data.len().next_multiple_of(16), 0);
    let offset = data.len() as u64;
    data[20..24].copy_from_slice(&size.to_be_bytes());
    data[24..32].copy_from_slice(&(offset + 12).to_be_bytes());
    data[32..40].copy_from_slice(&offset.to_be_bytes());
    data.extend(fid.to_le_bytes());
    data.extend(pid.to_le_bytes());
    data
}
#[test]
fn managed_particle_payload_is_typed_and_rewritable() {
    // A v22 reference descriptor selects a separate TypeTree. The declared
    // size of "data" is zero, but the actual payload includes an effect PPtr.
    fn schema(data: &mut Vec<u8>, fields: &[(u8, &str, &str, i32)]) {
        let mut names = Vec::new();
        let mut records = Vec::new();
        for &(depth, ty, name, size) in fields {
            let t = names.len() as u32;
            names.extend(ty.bytes().chain([0]));
            let n = names.len() as u32;
            names.extend(name.bytes().chain([0]));
            records.extend(record(depth, t, n, size));
        }
        data.extend((fields.len() as i32).to_le_bytes());
        data.extend((names.len() as i32).to_le_bytes());
        data.extend(records);
        data.extend(names);
    }
    let mut body = Vec::new();
    for field in ["Play", "Game", "Code"] {
        body.extend(4i32.to_le_bytes());
        body.extend(field.as_bytes());
    }
    body.extend(0i32.to_le_bytes());
    body.extend(42i64.to_le_bytes());
    body.extend(123i32.to_le_bytes());
    let mut data = vec![0; 48];
    data[8..12].copy_from_slice(&22u32.to_be_bytes());
    data.extend(b"2022.3.21f1\0\x05\0\0\0\x01");
    data.extend(1i32.to_le_bytes());
    data.extend(ClassId::MONO_BEHAVIOUR.to_le_bytes());
    data.extend([0; 35]);
    schema(
        &mut data,
        &[
            (0, "Root", "Base", -1),
            (1, "ReferencedObject", "item", -1),
            (2, "RefType", "type", -1),
            (3, "string", "class", -1),
            (3, "string", "ns", -1),
            (3, "string", "asm", -1),
            (2, "ReferencedObjectData", "data", 0),
            (1, "int", "after", 4),
        ],
    );
    data.extend(0i32.to_le_bytes()); // dependencies
    data.extend(1i32.to_le_bytes());
    data.resize(data.len().next_multiple_of(4), 0);
    data.extend(42i64.to_le_bytes());
    data.extend(0i64.to_le_bytes());
    data.extend((body.len() as u32).to_le_bytes());
    data.extend([0; 12]); // type index, scripts, externals
    data.extend(1i32.to_le_bytes());
    data.extend((-1i32).to_le_bytes());
    data.extend([0; 35]); // reference type with a script hash
    schema(
        &mut data,
        &[
            (0, "Play", "Base", 12),
            (1, "PPtr<Object>", "_effect", 12),
            (2, "int", "m_FileID", 4),
            (2, "SInt64", "m_PathID", 8),
        ],
    );
    data.extend(b"Play\0Game\0Code\0user\0");
    let size = (data.len() - 48) as u32;
    data.resize(data.len().next_multiple_of(16), 0);
    let offset = data.len() as u64;
    data[20..24].copy_from_slice(&size.to_be_bytes());
    data[24..32].copy_from_slice(&(offset + body.len() as u64).to_be_bytes());
    data[32..40].copy_from_slice(&offset.to_be_bytes());
    data.extend(&body);
    let mut file = SerializedFile::parse(&data).unwrap();
    let mut tree = file.read_tree(42).unwrap();
    assert_eq!(tree.get("after").unwrap().as_i64().unwrap(), 123);
    assert_eq!(collect_pptrs(&tree).unwrap(), [(0, 42)]);
    assert_eq!(write_tree(&tree).unwrap(), body);
    visit_pptrs_mut(&mut tree, |_, _| Ok((2, 3))).unwrap();
    file.save_tree(42, &tree).unwrap();
    let saved = SerializedFile::parse(&file.encode().unwrap()).unwrap();
    assert_eq!(
        collect_pptrs(&saved.read_tree(42).unwrap()).unwrap(),
        [(2, 3)]
    );
    body[4] = b'X';
    file.set_raw_object(42, body).unwrap();
    assert!(file.read_tree(42).is_err());
}

fn bundle(entries: Vec<(&str, Vec<u8>)>) -> BundleArchive {
    let mut a = BundleArchive::parse(&archive(8)).unwrap();
    a.files = entries
        .into_iter()
        .map(|(name, data)| BundleEntry {
            name: name.into(),
            flags: 4,
            data,
        })
        .collect();
    a
}

#[test]
fn append_external_and_copy_object_type_once() {
    let source = SerializedFile::parse(&cab(89, 3, 0, 0)).unwrap();
    let mut dest = SerializedFile::parse(&cab(21, 2, 0, 0)).unwrap();
    assert_eq!(dest.append_external_path("archive:/CAB-a").unwrap(), 1);
    let record = dest.externals()[0].record.clone();
    assert!(dest.append_external(&record[..22]).is_err());
    for i in 3..=4 {
        assert_eq!(dest.append_object_from(&source, 3, vec![0; 12]).unwrap(), i);
    }
    let saved = SerializedFile::parse(&dest.encode().unwrap()).unwrap();
    assert_eq!(saved.externals()[0].record, record);
    assert_eq!(saved.types().len(), 2);
    let imported = &saved.types()[1];
    assert_eq!(
        &imported.record[imported.dependency_offset.unwrap()..],
        &1i32.to_le_bytes()
    );
    assert_eq!(saved.objects()[&4].class_id, ClassId::CUBEMAP);
    assert_eq!(saved.raw_object(4).unwrap(), [0; 12]);
}

#[test]
fn imported_script_indices_follow_new_object_and_table() {
    let source = SerializedFile::parse(&cab(114, 19, 0, 0)).unwrap();
    let mut dest = SerializedFile::parse(&cab(21, 2, 0, 0)).unwrap();
    let id = dest.append_object_from(&source, 19, vec![0; 12]).unwrap();
    let saved = SerializedFile::parse(&dest.encode().unwrap()).unwrap();
    assert_eq!(saved.script_references(), [(0, 2), (0, id)]);
    assert_eq!(&saved.types()[1].record[5..7], &1i16.to_le_bytes());
}

#[test]
fn rejects_damaged_metadata_and_body_offsets() {
    let data = cab(21, 42, 0, 0);
    for offset in [8, 16, 20, 24, 32] {
        let mut bad = data.clone();
        bad[offset] = 255;
        assert!(SerializedFile::parse(&bad).is_err());
    }
    let mut bad = data;
    let slot = bad
        .windows(8)
        .position(|w| w == 42i64.to_le_bytes())
        .unwrap();
    bad[slot + 8..slot + 16].copy_from_slice(&i64::MAX.to_le_bytes());
    assert!(SerializedFile::parse(&bad).is_err());
}

#[test]
fn flatten_rewrites_scripts_dependencies_and_wraps_path_id() {
    let mut root = SerializedFile::parse(&cab(114, i64::MAX, 1, i64::MAX)).unwrap();
    root.append_external_path("archive:/CAB-b/CAB-b").unwrap();
    let mut a = bundle(vec![
        ("CAB-a", root.encode().unwrap()),
        ("cab-B", cab(114, i64::MAX, 0, i64::MAX)),
    ]);
    assert_eq!(validate_references(&a, None).unwrap(), 2);
    flatten_bundle(&mut a).unwrap();
    let merged = SerializedFile::parse(&a.files[0].data).unwrap();
    assert_eq!(merged.script_references(), [(0, i64::MAX), (0, 1)]);
    let second = &merged.types()[1];
    assert_eq!(&second.record[5..7], &1i16.to_le_bytes());
    assert_eq!(
        &second.record[second.dependency_offset.unwrap()..],
        &1i32.to_le_bytes()
    );
    assert_eq!(
        collect_pptrs(&merged.read_tree(i64::MAX).unwrap()).unwrap(),
        [(0, 1)]
    );
    assert_eq!(validate_references(&a, None).unwrap(), 2);
}

#[test]
fn external_shader_and_builtin_resolution() {
    let mut owner = SerializedFile::parse(&cab(21, 1, 1, 72)).unwrap();
    owner.append_external_path("archive:/CAB-shader").unwrap();
    let mut a = bundle(vec![("CAB-root", owner.encode().unwrap())]);
    assert!(matches!(
        validate_references(&a, None),
        Err(Error::Reference(1, 72))
    ));
    let shader = bundle(vec![("cab-SHADER", cab(48, 72, 0, 0))]);
    assert_eq!(validate_references(&a, Some(&shader)).unwrap(), 1);
    let mut built = SerializedFile::parse(&cab(21, 1, 1, 72)).unwrap();
    built
        .append_external_path("library/unity default resources")
        .unwrap();
    a.files[0].data = built.encode().unwrap();
    assert_eq!(validate_references(&a, None).unwrap(), 0);
}

#[test]
fn failed_flatten_is_atomic() {
    let root = cab(21, 1, 0, 2);
    let mut a = bundle(vec![("CAB-a", root.clone()), ("CAB-b", cab(28, 2, 0, 0))]);
    assert!(flatten_bundle(&mut a).is_err());
    assert_eq!(a.files.len(), 2);
    assert_eq!(a.files[0].data, root);
    a.files[1].data[48] = b'1';
    assert!(matches!(
        flatten_bundle(&mut a),
        Err(Error::Invalid("CAB version/platform mismatch"))
    ));
}
