//! Import a local, data-only library. Never extract directly into a live profile.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zip::ZipArchive;

const MANIFEST: &str = "library.json";
const PREVIOUS: &str = "ClassicLeaders.previous";

#[derive(Deserialize)]
struct Manifest {
    format: String,
    files: BTreeMap<String, String>,
}
#[derive(Deserialize)]
struct Model {
    pages: Vec<String>,
    atlas: String,
    skeleton: serde::de::IgnoredAny,
}

pub fn location(data: &Path) -> Result<PathBuf> {
    let dest = data.join("ClassicLeaders");
    let previous = data.join(PREVIOUS);
    if !dest.exists() && super::installed(&previous) {
        fs::rename(previous, &dest).context("无法恢复上一版一代主战者资源库")?;
    }
    Ok(dest)
}

fn validate(dir: &Path, files: &BTreeMap<String, String>) -> Result<usize> {
    let rows: Vec<Value> = serde_json::from_slice(&fs::read(dir.join("catalog.json"))?)?;
    ensure!((1..=1000).contains(&rows.len()), "一代主战者目录无效");
    let mut ids = BTreeSet::new();
    for row in &rows {
        let id = row["id"].as_u64().context("缺少主战者编号")?;
        ensure!(
            (1..=999999).contains(&id)
                && ids.insert(id)
                && matches!(row["job"].as_u64(), Some(0..=8 | 99))
                && row["classic"] == true
                && row["name"].as_str().is_some_and(|s| !s.trim().is_empty())
                && files.contains_key(&format!("{id}.png")),
            "一代主战者 {id} 记录无效"
        );
        let bytes = fs::read(dir.join(format!("{id}.json")))?;
        let Model {
            pages,
            atlas,
            skeleton: _skeleton,
        } = serde_json::from_slice(&bytes)?;
        ensure!(
            (1..=2).contains(&pages.len()) && !atlas.is_empty(),
            "主战者 {id} 缺少图集"
        );
        for page in 0..pages.len() {
            let mut tex = File::open(dir.join(format!("{id}-{page}.tex")))?;
            let mut header = [0; 12];
            tex.read_exact(&mut header)?;
            let word = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
            let (w, h, f) = (word(0), word(4), word(8));
            ensure!(
                matches!(w, 2048 | 4096)
                    && matches!(h, 2048 | 4096)
                    && matches!(f, 4 | 34 | 48 | 49),
                "主战者 {id} 需要原生高清图集"
            );
            let fmt = if f == 34 {
                super::F::Etc2Rgb
            } else {
                super::F::try_from(f as i32)?
            };
            let expected = fmt.level_size(w, h)? as u64 * if f == 34 { 2 } else { 1 };
            ensure!(
                tex.metadata()?.len() >= expected + 12,
                "主战者 {id} 贴图不完整"
            );
        }
    }
    for key in files
        .keys()
        .filter(|k| k.ends_with(".acb") || k.ends_with(".wem"))
    {
        let peer = if key.ends_with(".acb") { "wem" } else { "acb" };
        ensure!(
            files.contains_key(&format!("{}{}", &key[..key.len() - 3], peer)),
            "跨平台语音不完整"
        );
    }
    Ok(rows.len())
}

pub fn install(data: &Path, source: &Path) -> Result<usize> {
    let dest = location(data)?;
    let previous = data.join(PREVIOUS);
    ensure!(!previous.exists(), "上一版资源库尚未清理，请检查数据目录");
    ensure!(
        !dest.exists() || (super::installed(&dest) && !dest.is_symlink()),
        "已有同名目录，已保留原文件，请检查工坊数据目录"
    );
    let mut archive = ZipArchive::new(File::open(source)?)?;
    ensure!(
        (2..=32001).contains(&archive.len()),
        "一代资源库文件数量无效"
    );
    let mut raw = Vec::new();
    archive
        .by_name(MANIFEST)
        .context("请选择一代主战者资源库 ZIP")?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)?;
    ensure!(raw.len() <= 4 * 1024 * 1024, "资源库清单过大");
    let manifest: Manifest = serde_json::from_slice(&raw)?;
    ensure!(
        manifest.format == "atelier-classic-v1" && manifest.files.len() + 1 == archive.len(),
        "一代主战者资源库格式无效"
    );
    let valid = regex::Regex::new(
        r"\A(?:catalog\.json|[1-9][0-9]{0,5}(?:\.json|\.png|-[01]\.tex)|Extras/[1-9][0-9]{0,5}/(?:(?:class|vs|lines)\.json|(?:deck|portrait)\.png|excite\.txt|[1-9][0-9]?\.(?:acb|wem)))\z",
    )?;
    let stage = tempfile::Builder::new()
        .prefix("classic-import-")
        .tempdir_in(data)?;
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    let mut buf = vec![0u8; 131072];
    for i in 0..archive.len() {
        let mut part = archive.by_index(i)?;
        let key = part.name().to_owned();
        ensure!(
            seen.insert(key.clone()) && part.is_file() && !part.is_symlink(),
            "一代资源库包含重复文件或无效路径"
        );
        if key == MANIFEST {
            continue;
        }
        ensure!(valid.is_match(&key), "一代资源库包含无效文件");
        let expected = manifest.files.get(&key).context("资源清单与 ZIP 不符")?;
        let limit = if key == "catalog.json" {
            1 << 20
        } else if key.ends_with(".json") {
            32 << 20
        } else {
            96 << 20
        };
        ensure!(
            part.size() > 0 && part.size() <= limit,
            "资源大小无效 {key}"
        );
        let mut file = if key.ends_with(".wem") {
            None
        } else {
            let path = stage.path().join(&key);
            fs::create_dir_all(path.parent().unwrap())?;
            Some(File::create_new(path)?)
        };
        let mut hash = Sha256::new();
        let mut bytes = 0u64;
        loop {
            let n = part.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            bytes += n as u64;
            ensure!(
                bytes <= part.size() && total <= 8 << 30,
                "资源库超过大小限制"
            );
            hash.update(&buf[..n]);
            if let Some(f) = &mut file {
                f.write_all(&buf[..n])?;
            }
        }
        ensure!(
            bytes == part.size() && hex::encode(hash.finalize()) == *expected,
            "资源校验失败 {key}"
        );
    }
    let count = validate(stage.path(), &manifest.files)?;
    fs::write(stage.path().join(MANIFEST), raw)?;
    if dest.exists() {
        fs::rename(&dest, &previous).context("无法暂存旧资源库")?;
    }
    if let Err(err) = fs::rename(stage.path(), &dest) {
        if previous.exists() {
            fs::rename(&previous, &dest).context("请重启工坊恢复上次导入")?;
        }
        return Err(err).context("无法安装一代资源库");
    }
    if previous.exists() {
        fs::remove_dir_all(previous).context("新库已安装，旧库清理失败")?;
    }
    Ok(count)
}
