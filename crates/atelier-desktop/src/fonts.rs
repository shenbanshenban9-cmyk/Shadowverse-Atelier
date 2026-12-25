use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};
use std::{fs, path::PathBuf};

#[cfg(windows)]
fn candidates() -> Vec<PathBuf> {
    let fonts = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
        .join("Fonts");
    [
        "msyh.ttc",
        "msyh.ttf",
        "simhei.ttf",
        "Deng.ttf",
        "simsun.ttc",
    ]
    .map(|s| fonts.join(s))
    .into()
}

#[cfg(target_os = "macos")]
fn candidates() -> Vec<PathBuf> {
    [
        "PingFang.ttc",
        "Hiragino Sans GB.ttc",
        "STHeiti Medium.ttc",
        "Songti.ttc",
        "Arial Unicode.ttf",
    ]
    .into_iter()
    .flat_map(|s| {
        [
            "/System/Library/Fonts",
            "/System/Library/Fonts/Supplemental",
            "/Library/Fonts",
        ]
        .map(|dir| PathBuf::from(dir).join(s))
    })
    .collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn candidates() -> Vec<PathBuf> {
    let mut paths: Vec<_> = [
        "opentype/noto/NotoSansCJK-Regular.ttc",
        "noto-cjk/NotoSansCJK-Regular.ttc",
        "truetype/wqy/wqy-microhei.ttc",
        "truetype/wqy/wqy-zenhei.ttc",
    ]
    .map(|s| PathBuf::from("/usr/share/fonts").join(s))
    .into();
    if let Ok(output) = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "sans:lang=zh-cn"])
        .output()
    {
        paths.push(String::from_utf8_lossy(&output.stdout).trim().into());
    }
    paths
}

fn chinese_font() -> Option<FontData> {
    candidates().into_iter().find_map(|path| {
        let bytes = fs::read(&path).ok()?;
        let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
        // Prefer the Simplified Chinese face in a regional Noto collection.
        let mut faces: Vec<_> = (0..count).collect();
        if count > 2 && path.ends_with("NotoSansCJK-Regular.ttc") {
            faces.swap(0, 2);
        }
        let index = faces.into_iter().find(|&i| {
            ttf_parser::Face::parse(&bytes, i).is_ok_and(|font| {
                "影之工坊设置国服备份路径"
                    .chars()
                    .all(|c| font.glyph_index(c).is_some())
            })
        })?;
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        // Align the ideographic centre of Hiragino Sans GB with egui's Latin baseline.
        if path.ends_with("Hiragino Sans GB.ttc") {
            data.tweak.y_offset_factor = 0.2;
        }
        Some(data)
    })
}

fn bundled_font() -> Option<FontData> {
    let mut sc = remedy_ui_fonts_cjk::NOTO_SANS_SC.first()?.data;
    let bytes = woff2_patched::convert_woff2_to_ttf(&mut sc).ok()?;
    ttf_parser::Face::parse(&bytes, 0).ok()?;
    Some(FontData::from_owned(bytes))
}

pub fn install(ctx: &Context) -> bool {
    let Some(font) = chinese_font().or_else(bundled_font) else {
        return false;
    };
    let mut defs = FontDefinitions::default();
    defs.font_data.insert("CJK".into(), font.into());
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        defs.families.entry(family).or_default().push("CJK".into());
    }
    ctx.set_fonts(defs);
    true
}

#[test]
fn bundled_face_covers_the_shell_without_system_fonts() {
    let data = bundled_font().expect("Noto Sans SC");
    let face = ttf_parser::Face::parse(&data.font, data.index).unwrap();
    for c in "影之工坊设置国服国际服卡牌背景主界面更改备份还原强制重放诊断日志".chars()
    {
        assert!(face.glyph_index(c).is_some(), "missing {c}");
    }
}
