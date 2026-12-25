use super::*;
use atelier_unity::{read_tree, TypeNode};

fn words(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn string(s: &str) -> Vec<u8> {
    let mut raw = words(&[s.len() as i32]);
    raw.extend(s.as_bytes());
    raw.resize(raw.len().next_multiple_of(4), 0);
    raw
}
fn dxbc() -> Vec<u8> {
    let mut sig = words(&[3, 8]);
    for (name, kind) in [(80, 3), (89, 1), (98, 2)] {
        sig.extend(words(&[name, 0, 0, kind, 0, 0]));
    }
    sig.extend(b"POSITION\0TEXCOORD\0COLOR\0");
    let mut code = b"DXBC".to_vec();
    code.resize(24, 0);
    code.extend(words(&[44 + sig.len() as i32, 1, 36]));
    code.extend(b"ISGN");
    code.extend(words(&[sig.len() as i32]));
    code.extend(sig);
    code
}
#[test]
fn embedded_dxbc_signature_and_quad() {
    let code = dxbc();
    let program = [b"unity".as_slice(), &code, b"tail"].concat();
    assert_eq!(bytecode(&program).unwrap(), code);
    let inputs = input_signature(&code).unwrap();
    assert_eq!(
        inputs.iter().map(|e| e.format).collect::<Vec<_>>(),
        [2, 3, 4]
    );
    let v = quad_vertices(&inputs);
    assert_eq!(v.len(), 48);
    assert_eq!(v[4..6], [0., 1.]);
    assert_eq!(v[36..], [1., -1., 0., 1., 1., 0., 0., 0., 1., 1., 1., 1.]);
    for n in 0..code.len() {
        assert!(input_signature(&code[..n]).is_err());
    }
    for (pos, value) in [
        (24, 31),
        (28, -1),
        (32, -1),
        (36, 0),
        (40, -1),
        (44, 33),
        (48, -1),
        (52, -1),
        (64, 4),
    ] {
        let mut bad = code.clone();
        bad[pos..pos + 4].copy_from_slice(&words(&[value]));
        assert!(input_signature(&bad).is_err());
    }
}

fn parameters() -> Vec<u8> {
    [
        words(&[202012090, 2, 0, 0, 0, 0]),
        string("Globals"),
        words(&[33, 2]),
        string("_Time"),
        words(&[0, 1, 4, 0, 0, 0]),
        string("_Tint"),
        words(&[1, 1, 4, 0, 0, 16]),
        words(&[0, 2]),
        string("Globals"),
        words(&[1, 2, 0]),
        string("_MainTex"),
        words(&[2, 3, 4, 4]),
    ]
    .concat()
}
#[test]
fn player_records_and_invalid_layouts() {
    let bytes = parameters();
    let layout = parameter_layout(&bytes).unwrap();
    let buffer = &layout.buffers["Globals"];
    assert_eq!(
        buffer.fields["_Tint"],
        Field {
            offset: 16,
            kind: 1,
            rows: 1,
            columns: 4,
            array: 0
        }
    );
    assert_eq!(
        layout.bindings["_MainTex"],
        Binding::Resource {
            kind: 2,
            slot: 3,
            sampler: 4,
            dimension: 4
        }
    );
    let mut c = Constants::new(
        buffer,
        &BTreeMap::from([("_Tint".into(), vec![1., 2., 3., 4.])]),
    )
    .unwrap();
    c.update_time(2.);
    assert_eq!(c.data.len(), 48);
    let vals: Vec<_> = c
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| f32::from_le_bytes(*v))
        .collect();
    assert_eq!(vals[..8], [0.1, 2., 4., 6., 1., 2., 3., 4.]);
    for n in 0..bytes.len() {
        assert!(parameter_layout(&bytes[..n]).is_err());
    }
    for (offset, n) in [(0, 1), (4, 0), (8, 1), (24, -1), (116, 1)] {
        let mut bad = bytes.clone();
        bad[offset..offset + 4].copy_from_slice(&words(&[n]));
        assert!(parameter_layout(&bad).is_err());
    }
    let mut bad = bytes;
    bad.push(1);
    assert!(parameter_layout(&bad).is_err());
    let mut b = BufferLayout {
        size: 16,
        ..Default::default()
    };
    b.fields.insert(
        "_Time".into(),
        Field {
            offset: 1,
            kind: 0,
            rows: 1,
            columns: 4,
            array: 0,
        },
    );
    assert!(Constants::new(&b, &BTreeMap::new()).is_err());
}

// Tiny synthetic TypeTrees exercise real array/byte-array decoding without game files.
#[derive(Clone)]
struct Node(TypeNode, Vec<u8>);
fn node(name: &str, ty: &str, size: i32, raw: Vec<u8>) -> Node {
    Node(
        TypeNode {
            name: name.into(),
            type_name: ty.into(),
            size,
            flags: 0,
            level: 0,
            children: [].into(),
        },
        raw,
    )
}
fn int(key: &str, n: i32) -> Node {
    node(key, "int", 4, words(&[n]))
}
fn object(key: &str, children: Vec<Node>) -> Node {
    let mut n = node(key, "struct", -1, vec![]);
    n.0.children = children
        .into_iter()
        .map(|Node(schema, raw)| {
            n.1.extend(raw);
            schema
        })
        .collect();
    n
}
fn array(key: &str, items: Vec<Node>) -> Node {
    let mut a = node("Array", "Array", -1, words(&[items.len() as i32]));
    a.0.children = [int("size", 0).0, items[0].0.clone()].into();
    for item in items {
        a.1.extend(item.1);
    }
    object(key, vec![a])
}
fn one(key: &str, item: Node) -> Node {
    array(key, vec![item])
}
fn name(s: &str) -> Node {
    node("data", "string", -1, string(s))
}
fn common() -> Node {
    let vector = object(
        "data",
        vec![
            int("m_NameIndex", 1),
            int("m_Type", 1),
            int("m_ArraySize", 0),
            int("m_Index", 32),
            int("m_Dim", 4),
        ],
    );
    let matrix = object(
        "data",
        vec![
            int("m_NameIndex", 2),
            int("m_Type", 0),
            int("m_ArraySize", 0),
            int("m_Index", 48),
            int("m_RowCount", 4),
        ],
    );
    let buffer = object(
        "data",
        vec![
            int("m_NameIndex", 0),
            int("m_Size", 112),
            one("m_VectorParams", vector),
            one("m_MatrixParams", matrix),
        ],
    );
    let bind = object(
        "data",
        vec![
            int("m_NameIndex", 0),
            int("m_Index", 5),
            int("m_ArraySize", 0),
        ],
    );
    object(
        "m_CommonParameters",
        vec![
            one("m_ConstantBuffers", buffer),
            one("m_ConstantBufferBindings", bind),
        ],
    )
}
fn shader() -> TreeValue {
    let code = dxbc();
    let params = parameters();
    let dir = words(&[
        2,
        0,
        code.len() as i32,
        1,
        code.len() as i32,
        params.len() as i32,
        1,
    ]);
    let programs = [code, params].concat();
    let a = lz4_flex::block::compress(&dir);
    let b = lz4_flex::block::compress(&programs);
    let table = |key, x: usize, y: usize| {
        one(
            key,
            array("data", vec![int("data", x as i32), int("data", y as i32)]),
        )
    };
    let mut compressed = node("Array", "Array", -1, words(&[(a.len() + b.len()) as i32]));
    compressed.0.children = [int("size", 0).0, node("data", "UInt8", 1, vec![]).0].into();
    compressed.1.extend(&a);
    compressed.1.extend(&b);
    compressed.0.flags = 0x4000;
    compressed
        .1
        .resize(compressed.1.len().next_multiple_of(4), 0);
    let entry = |ty, key, blob| {
        object(
            "data",
            vec![
                int("m_GpuProgramType", ty),
                int("m_BlobIndex", blob),
                one("m_KeywordIndices", int("data", key)),
            ],
        )
    };
    let stage = |key| {
        object(
            key,
            vec![
                one(
                    "m_PlayerSubPrograms",
                    array(
                        "data",
                        vec![entry(5, 0, 99), entry(15, 1, 99), entry(18, 0, 0)],
                    ),
                ),
                one(
                    "m_ParameterBlobIndices",
                    array(
                        "data",
                        vec![int("data", 99), int("data", 99), int("data", 1)],
                    ),
                ),
                common(),
            ],
        )
    };
    let names = ["Globals", "_Tint", "unity_MatrixVP"]
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            object(
                "data",
                vec![
                    node("first", "string", -1, string(s)),
                    int("second", i as i32),
                ],
            )
        })
        .collect();
    let pass = object(
        "data",
        vec![
            stage("progVertex"),
            stage("progFragment"),
            array("m_NameIndices", names),
        ],
    );
    let parsed = object(
        "m_ParsedForm",
        vec![
            array("m_KeywordNames", vec![name("A"), name("B")]),
            one("m_SubShaders", object("data", vec![one("m_Passes", pass)])),
        ],
    );
    let root = object(
        "Shader",
        vec![
            one("platforms", int("data", 4)),
            table("offsets", 0, a.len()),
            table("compressedLengths", a.len(), b.len()),
            table("decompressedLengths", dir.len(), programs.len()),
            object("compressedBlob", vec![compressed]),
            parsed,
        ],
    );
    read_tree(&root.0, &root.1).unwrap()
}
#[test]
fn compressed_pass_keyword_selection_and_common_constants() {
    let shader = shader();
    let keys = BTreeSet::from(["A".into(), "unrelated".into()]);
    let passes = parse_passes(&shader, &keys).unwrap();
    let p = &passes[0];
    assert_eq!(p.vertex.dxbc, dxbc());
    assert_eq!(p.pixel.parameters, parameters());
    let layout = stage_bindings(&p.pixel.parameters, &p.pixel.common, &p.names).unwrap();
    let buffer = &layout.buffers["Globals"];
    assert_eq!(buffer.size, 112);
    assert_eq!(buffer.fields["_Tint"].offset, 16);
    assert_eq!(
        layout.bindings["Globals"],
        Binding::Buffer {
            kind: 1,
            slot: 2,
            array: 0
        }
    );
    let c = Constants::new(buffer, &BTreeMap::new()).unwrap();
    for i in 0..16 {
        assert_eq!(
            number(&c.data, 48 + i * 4).unwrap(),
            if i % 5 == 0 {
                1f32.to_bits() as usize
            } else {
                0
            }
        );
    }
    assert!(parse_passes(&shader, &BTreeSet::new()).is_err());
    assert!(parse_passes(&shader, &BTreeSet::from(["A".into(), "B".into()])).is_err());
    assert!(parse_passes(&shader, &BTreeSet::from(["B".into()])).is_err());
    assert!(stage_bindings(&p.pixel.parameters, &p.pixel.common, &BTreeMap::new()).is_err());
    assert!(Segments(vec![words(&[1, 0, 1, 2])]).blob(0).is_err());
    assert!(Segments(vec![words(&[1, 20, 1, 0])]).blob(0).is_err());
}
