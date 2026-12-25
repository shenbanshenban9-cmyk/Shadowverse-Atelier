use std::{env, fs, path::PathBuf};

// A .res file for the Windows host. Generate RT_ICON and RT_GROUP_ICON directly
// from the existing multi-size ICO, so GNU and MSVC builds need no SDK rc.exe.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for n in [
        0xffff,
        kind,
        0xffff,
        id,
        0,
        0,
        if kind == 0 { 0 } else { 0x1030 },
        0,
        0,
        0,
        0,
        0,
    ] {
        out.extend(n.to_le_bytes());
    }
    out.extend(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn main() {
    if env::var_os("CARGO_FEATURE_NATIVE_HOST").is_none()
        || env::var_os("CARGO_CFG_WINDOWS").is_none()
    {
        return;
    }
    let path = "../../desktop_app/icon.ico";
    println!("cargo:rerun-if-changed={path}");
    let ico = fs::read(path).unwrap();
    assert_eq!(&ico[..4], &[0, 0, 1, 0]);
    let count = u16::from_le_bytes(ico[4..6].try_into().unwrap());
    assert!(count > 0);
    let mut group = ico[..6].to_vec();
    let mut res = vec![];
    resource(&mut res, 0, 0, &[]);
    for i in 0..count {
        let pos = 6 + 16 * usize::from(i);
        let row = &ico[pos..pos + 16];
        let size = u32::from_le_bytes(row[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(row[12..16].try_into().unwrap()) as usize;
        resource(&mut res, 3, i + 1, &ico[offset..offset + size]);
        group.extend(&row[..12]);
        group.extend((i + 1).to_le_bytes());
    }
    resource(&mut res, 14, 1, &group);
    let dest = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("atelier.res");
    fs::write(&dest, res).unwrap();
    println!("cargo:rustc-link-arg-bin=atelier-host={}", dest.display());
}
