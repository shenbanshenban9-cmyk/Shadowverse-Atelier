//! The server must first authorize the list and supply a current, approved SHA-256.
//! No account data, pending previews or raw packages are retained in the image cache.
use super::*;
use std::time::{Duration, SystemTime};

const MAX_TILES: usize = 384;
const MAX_TILE: u64 = 72 * 1024;
const PREFIX: &str = "data:image/webp;base64,";
const DAY: Duration = Duration::from_secs(86400);

fn regular(path: &Path) -> Option<fs::Metadata> {
    let meta = path.symlink_metadata().ok()?;
    meta.is_file().then_some(meta)
}

fn directory(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn valid(hash: &str, bytes: &[u8]) -> bool {
    bytes.len() as u64 <= MAX_TILE
        && bytes.starts_with(b"RIFF")
        && bytes.get(8..12) == Some(b"WEBP")
        && format!("{:x}", Sha256::digest(bytes)) == hash
}

fn tiles(dir: &Path) -> Vec<(SystemTime, String, u64)> {
    if !directory(dir) {
        return vec![];
    }
    let mut images = vec![];
    if let Ok(entries) = dir.read_dir() {
        for item in entries.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let Some(hash) = name.strip_suffix(".webp").filter(|h| valid_hex(h, 64)) else {
                continue;
            };
            if let Some(meta) = regular(&item.path()) {
                images.push((
                    meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    hash.to_owned(),
                    meta.len(),
                ));
            }
        }
    }
    images.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    images
}

pub(super) fn hints(profile: &Path, filters: &mut String, known: &[Value]) {
    let dir = profile.join("workshop-thumbs-v1");
    let mut room = 24usize.saturating_sub(known.len());
    for (index, (_, hash, _)) in tiles(&dir).into_iter().enumerate() {
        if index >= MAX_TILES {
            let _ = fs::remove_file(dir.join(format!("{hash}.webp")));
        } else if room > 0 && !known.iter().any(|v| v == &hash) {
            filters.push('.');
            filters.push_str(&hash);
            room -= 1;
        }
    }
}

pub(super) fn remember(profile: &Path, hash: &str, bytes: &[u8]) {
    if !valid_hex(hash, 64) || !valid(hash, bytes) {
        return;
    }
    let dir = profile.join("workshop-thumbs-v1");
    if fs::create_dir_all(&dir).is_err() || !directory(&dir) {
        return;
    }
    let path = dir.join(format!("{hash}.webp"));
    if regular(&path).is_some_and(|m| m.len() == bytes.len() as u64) {
        return;
    }
    if let Ok(mut tmp) = NamedTempFile::new_in(&dir) {
        if tmp.write_all(bytes).is_ok() {
            let _ = tmp.persist(path);
        }
    }
}

pub(super) fn attach(profile: &Path, page: &mut Value) {
    let Some(rows) = page["items"].as_array_mut() else {
        return;
    };
    let dir = profile.join("workshop-thumbs-v1");
    let mut remaining = 440 * 1024;
    for row in rows {
        if row["status"] != "approved" {
            continue;
        }
        let Some(hash) = row["thumbHash"]
            .as_str()
            .filter(|s| valid_hex(s, 64))
            .map(str::to_owned)
        else {
            continue;
        };
        if let Some(encoded) = row
            .get("thumbUrl")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix(PREFIX))
        {
            if encoded.len() <= 98304 {
                if let Ok(bytes) = STANDARD.decode(encoded) {
                    if valid(&hash, &bytes) {
                        remember(profile, &hash, &bytes);
                        continue;
                    }
                }
            }
            row.as_object_mut().unwrap().remove("thumbUrl");
        }
        let path = dir.join(format!("{hash}.webp"));
        if !directory(&dir) || !regular(&path).is_some_and(|m| m.len() <= MAX_TILE.min(remaining)) {
            continue;
        }
        if let Ok(bytes) = fs::read(&path) {
            if valid(&hash, &bytes) {
                remaining = remaining.saturating_sub(bytes.len() as u64);
                row["thumbUrl"] = json!(format!("{PREFIX}{}", STANDARD.encode(bytes)));
            } else {
                let _ = fs::remove_file(path);
            }
        }
    }
}

// Keep unfinished request files separate from the verified user inbox. Only old,
// explicitly named request files may be removed. Never traverse nested directories.
pub(super) fn scratch(profile: &Path, action: &str) -> Result<tempfile::TempDir> {
    let dir = profile.join("requests-v1");
    fs::create_dir_all(&dir)?;
    ensure!(directory(&dir), "工坊临时目录不可用");
    let prefix = if action == "download" {
        "download-"
    } else {
        "request-"
    };
    Ok(tempfile::Builder::new()
        .prefix(prefix)
        .rand_bytes(12)
        .tempdir_in(dir)?)
}

pub(super) fn manage(profile: &Path, section: &str) -> Result<Value> {
    ensure!(
        matches!(section, "" | "thumbs" | "downloads" | "temp"),
        "未知缓存类别"
    );
    let root = profile.join("workshop-thumbs-v1");
    let (mut thumbs, mut downloads, mut temp, mut removed) = (0, 0, 0, 0);
    for (_, hash, len) in tiles(&root) {
        if section == "thumbs" && fs::remove_file(root.join(format!("{hash}.webp"))).is_ok() {
            removed += len;
        } else {
            thumbs += len;
        }
    }
    let requests = profile.join("requests-v1");
    if directory(&requests) {
        for entry in requests.read_dir()?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((kind, key)) = name.split_once('-') else {
                continue;
            };
            if !matches!(kind, "request" | "download")
                || key.len() != 12
                || !key.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                continue;
            }
            let dir = entry.path();
            if !directory(&dir)
                || !dir
                    .metadata()?
                    .modified()?
                    .elapsed()
                    .is_ok_and(|age| age >= DAY)
            {
                continue;
            }
            let category = if kind == "download" {
                "downloads"
            } else {
                "temp"
            };
            for file in dir.read_dir()?.flatten() {
                let path = file.path();
                let Some(meta) = regular(&path) else { continue };
                if !meta.modified()?.elapsed().is_ok_and(|age| age >= DAY) {
                    continue;
                }
                if section == category && fs::remove_file(path).is_ok() {
                    removed += meta.len();
                } else if category == "downloads" {
                    downloads += meta.len();
                } else {
                    temp += meta.len();
                }
            }
            if section == category {
                let _ = fs::remove_dir(dir);
            }
        }
    }
    Ok(json!({"thumbs":thumbs,"downloads":downloads,"temp":temp,"removed":removed}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorized_tiles_only_and_safe_cleanup() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let root = profile.path();
        let bytes = b"RIFF1234WEBPtest";
        let hash = format!("{:x}", Sha256::digest(bytes));
        let url = format!("{PREFIX}{}", STANDARD.encode(bytes));
        let mut page = json!({"items":[{"status":"approved","thumbHash":hash,"thumbUrl":url}]});
        attach(root, &mut page);
        let mut page = json!({"items":[{"status":"approved","thumbHash":hash},{"status":"pending","thumbHash":hash}]});
        attach(root, &mut page);
        assert_eq!(page["items"][0]["thumbUrl"], url);
        assert!(page["items"][1]["thumbUrl"].is_null());
        let inbox = root.join("user.zip");
        fs::write(&inbox, b"untouched")?;
        let job = scratch(root, "download")?;
        fs::write(job.path().join("reply"), bytes)?;
        assert_eq!(manage(root, "downloads")?["removed"], 0);
        assert_eq!(manage(root, "thumbs")?["removed"], bytes.len());
        assert!(inbox.exists() && job.path().join("reply").exists());
        Ok(())
    }
}
