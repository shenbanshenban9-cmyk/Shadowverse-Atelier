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
    let version = env::var("CARGO_PKG_VERSION").unwrap().replace('+', ".");
    println!("cargo:rustc-env=ATELIER_VERSION={version}");
    println!("cargo:rustc-check-cfg=cfg(workshop_local)");
    println!("cargo:rustc-check-cfg=cfg(workshop_cloud_test)");
    for name in [
        "ATELIER_WORKSHOP_URL",
        "ATELIER_TEST_CODE",
        "ATELIER_WORKSHOP_CA",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    if let Ok(code) = env::var("ATELIER_TEST_CODE") {
        assert!(
            code.len() == 64
                && code
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        );
        assert!(env::var("ATELIER_WORKSHOP_URL")
            .unwrap()
            .starts_with("https://"));
        let cert = PathBuf::from(env::var_os("ATELIER_WORKSHOP_CA").expect("Missing workshop CA"));
        assert!(cert.is_absolute() && cert.is_file());
        println!("cargo:rerun-if-changed={}", cert.display());
        println!("cargo:rustc-cfg=workshop_cloud_test");
    }
    if env::var_os("CARGO_FEATURE_NATIVE_HOST").is_none()
        || env::var_os("CARGO_CFG_WINDOWS").is_none()
    {
        return;
    }
    // Resolve once on the build machine. Never search the client's cwd/PATH for a program.
    if env::var_os("ATELIER_WORKSHOP_URL").is_none() {
        if !std::path::Path::new("../../workshop_server/server.py").is_file() {
            // Public checkouts have no private local server.
            println!("cargo:rustc-env=ATELIER_WORKSHOP_URL=https://svatelier.hyw.mom");
        } else {
            println!("cargo:rustc-cfg=workshop_local");
            println!("cargo:rerun-if-env-changed=ATELIER_WORKSHOP_PYTHON");
            let python = env::var_os("ATELIER_WORKSHOP_PYTHON")
                .map(PathBuf::from)
                .or_else(|| {
                    env::split_paths(&env::var_os("PATH")?)
                        .filter(|p| p.is_absolute())
                        .map(|p| p.join("python.exe"))
                        .find(|p| p.is_file())
                });
            if let Some(path) = python.filter(|p| p.is_absolute() && p.is_file()) {
                println!("cargo:rustc-env=ATELIER_LOCAL_PYTHON={}", path.display());
            }
        }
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
