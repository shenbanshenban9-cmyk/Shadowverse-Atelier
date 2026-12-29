//! Copy and verify first. Only a caller that committed settings may retire originals.
use crate::{
    profiles::{resolve, within},
    transaction::{fingerprint, sibling},
    Result,
};
use anyhow::ensure;
use std::{
    fs::{self, File, Metadata},
    io,
    path::{Path, PathBuf},
};

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // IO_REPARSE_TAG_MOUNT_POINT (junctions) is not necessarily a symlink.
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}
pub(crate) fn reject_links(path: &Path) -> Result<()> {
    for p in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(p) {
            Ok(m) => ensure!(!linked(&m), "备份目录中存在链接，请选择普通文件夹"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
// Inspect both trees without following links, including unrelated destination entries.
fn walk_tree(root: &Path, mut visit: impl FnMut(PathBuf) -> Result<()>) -> Result<Vec<PathBuf>> {
    let mut directories = Vec::new();
    let mut queue = vec![root.to_owned()];
    while let Some(dir) = queue.pop() {
        reject_links(&dir)?;
        for item in fs::read_dir(&dir)? {
            let path = item?.path();
            let meta = fs::symlink_metadata(&path)?;
            ensure!(!linked(&meta), "备份目录中存在链接，请选择普通文件夹");
            if meta.is_dir() {
                queue.push(path);
            } else {
                ensure!(meta.is_file(), "备份中存在非常规文件");
                visit(path)?;
            }
        }
        directories.push(dir);
    }
    Ok(directories)
}

struct CopyPlan {
    from: PathBuf,
    to: PathBuf,
    hash: [u8; 32],
    created: bool,
}
impl CopyPlan {
    fn verify(&self) -> Result<()> {
        reject_links(&self.from)?;
        reject_links(&self.to)?;
        ensure!(
            fingerprint(&self.from)? == self.hash && fingerprint(&self.to)? == self.hash,
            "迁移期间备份发生变化，请重试"
        );
        Ok(())
    }
    fn copy(&mut self) -> Result<()> {
        reject_links(&self.from)?;
        reject_links(&self.to)?;
        if self.to.try_exists()? {
            return Ok(());
        }
        let mut file = File::open(&self.from)?;
        let mut tmp = sibling(&self.to)?;
        io::copy(&mut file, &mut tmp)?;
        // prior_backup selects by mtime, so migration must not reset it.
        tmp.as_file().set_modified(file.metadata()?.modified()?)?;
        tmp.as_file().sync_all()?;
        ensure!(
            fingerprint(tmp.path())? == self.hash,
            "备份复制校验失败，请重试"
        );
        tmp.persist_noclobber(&self.to)?;
        self.created = true;
        Ok(())
    }
}

#[must_use = "call finish only after committing settings, or drop to roll back"]
#[derive(Default)]
pub struct BackupMigration {
    files: Vec<CopyPlan>,
    directories: Vec<PathBuf>,
}
impl BackupMigration {
    pub fn prepare(source: &Path, target: &Path) -> Result<Self> {
        reject_links(source)?;
        reject_links(target)?;
        let source = resolve(source)?;
        let target = resolve(target)?;
        let mut migration = Self::default();
        if source == target {
            return Ok(migration);
        }
        ensure!(
            !within(&target, &source) && !within(&source, &target),
            "新旧备份目录不能相互包含，请选择独立目录"
        );
        if target.try_exists()? {
            ensure!(target.is_dir(), "目标备份路径不是文件夹");
            walk_tree(&target, |_| Ok(()))?;
        }
        if !source.try_exists()? {
            return Ok(migration);
        }
        migration.directories = walk_tree(&source, |from| {
            let to = target.join(from.strip_prefix(&source)?);
            reject_links(&to)?;
            let hash = fingerprint(&from)?;
            ensure!(
                !to.try_exists()? || (to.is_file() && fingerprint(&to)? == hash),
                "目标目录存在不同的同名备份：{}",
                to.display()
            );
            migration.files.push(CopyPlan {
                from,
                to,
                hash,
                created: false,
            });
            Ok(())
        })?;
        // Keep shared originals shared when moving to another volume. Only
        // link inside the new tree and never touch pre-existing destinations.
        let mut copied = std::collections::HashMap::new();
        for item in &mut migration.files {
            let key = (item.hash, item.from.metadata()?.modified()?);
            if managed(&item.to) && !item.to.try_exists()? {
                if let Some(peer) = copied.get(&key) {
                    reject_links(&item.to)?;
                    fs::create_dir_all(item.to.parent().unwrap())?;
                    if fs::hard_link(peer, &item.to).is_ok() {
                        item.created = true;
                        continue;
                    }
                }
            }
            item.copy()?;
            if item.created && managed(&item.to) {
                copied.insert(key, item.to.clone());
            }
        }
        for item in &migration.files {
            item.verify()?;
        }
        Ok(migration)
    }
    pub fn rollback(mut self) {
        self.undo();
    }
    fn undo(&mut self) {
        for item in self.files.drain(..).rev() {
            if item.created
                && reject_links(&item.to).is_ok()
                && fingerprint(&item.to).ok() == Some(item.hash)
            {
                let _ = fs::remove_file(item.to);
            }
        }
    }
    pub fn finish(mut self) {
        for item in self.files.drain(..) {
            if item.verify().is_ok() {
                let _ = fs::remove_file(item.from);
            }
        }
        for dir in self.directories.drain(..).rev() {
            if reject_links(&dir).is_ok() {
                let _ = fs::remove_dir(dir);
            }
        }
    }
}
impl Drop for BackupMigration {
    fn drop(&mut self) {
        self.undo();
    }
}

pub(crate) fn owner_backup(
    ctx: &crate::AtelierContext,
    owner: &str,
    path: &Path,
) -> Option<PathBuf> {
    let name = path.file_name()?;
    ctx.backup_roots()
        .into_iter()
        .filter_map(|root| {
            let p = root.join(owner).join(name);
            reject_links(&p).ok()?;
            let meta = p.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((meta.modified().ok()?, p))
        })
        .min_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

pub fn prior_backup(roots: &[PathBuf], filename: &str) -> Option<PathBuf> {
    matching_backup(roots, filename, |_| true)
}

pub(crate) fn matching_backup(
    roots: &[PathBuf],
    filename: &str,
    matches: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if filename.contains(['/', '\\', ':']) || filename.to_ascii_lowercase().ends_with(".tmp") {
        return None;
    }
    roots
        .iter()
        .filter(|root| reject_links(root).is_ok())
        .filter_map(|root| fs::read_dir(root).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let owner = entry.path();
            let meta = fs::symlink_metadata(&owner).ok()?;
            if linked(&meta) || !meta.is_dir() {
                return None;
            }
            let file = owner.join(filename);
            let meta = fs::symlink_metadata(&file).ok()?;
            if linked(&meta) || !meta.is_file() {
                return None;
            }
            Some((meta.modified().ok()?, file))
        })
        .filter(|(_, path)| matches(path))
        .min_by_key(|(time, _)| *time)
        .map(|(_, path)| path)
}

fn owner(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    // Early releases used uuid4().hex for an operation folder.
    if name.len() == 32
        && name.bytes().all(|c| c.is_ascii_hexdigit())
        && name.as_bytes()[12] == b'4'
        && b"89ab".contains(&name.as_bytes()[16])
    {
        return true;
    }
    let id = ["主界面-", "主战者-", "战场-"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name);
    !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit())
}

fn managed(path: &Path) -> bool {
    path.parent().is_some_and(owner)
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| {
                (16..=128).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric())
            })
}

// One directory walk per transaction, with hashes computed only on size collisions.
#[derive(Default)]
pub(crate) struct Snapshots {
    roots: std::collections::HashMap<PathBuf, std::collections::HashMap<u64, Vec<PathBuf>>>,
}

impl Snapshots {
    fn candidates(&mut self, root: &Path, size: u64) -> &mut Vec<PathBuf> {
        self.roots
            .entry(root.to_owned())
            .or_insert_with(|| {
                let mut index = std::collections::HashMap::<u64, Vec<PathBuf>>::new();
                for dir in fs::read_dir(root).into_iter().flatten().flatten() {
                    if !owner(&dir.path()) || reject_links(&dir.path()).is_err() {
                        continue;
                    }
                    for file in fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                        let Ok(m) = fs::symlink_metadata(file.path()) else {
                            continue;
                        };
                        if managed(&file.path()) && m.is_file() && !linked(&m) {
                            index.entry(m.len()).or_default().push(file.path());
                        }
                    }
                }
                index
            })
            .entry(size)
            .or_default()
    }

    /// Share only verified immutable snapshots inside the same backup directory.
    /// Never link a live game file. A volume without hard links falls back to copy.
    pub(crate) fn reuse(&mut self, backup: &Path, source: &Path) -> Result<bool> {
        if !managed(backup) {
            return Ok(false);
        }
        let folder = backup.parent().unwrap();
        let Some(root) = folder.parent() else {
            return Ok(false);
        };
        let size = fs::metadata(source)?.len();
        let candidates = self.candidates(root, size);
        // If copying is necessary, this path will exist by the next call.
        let n = candidates.len();
        candidates.push(backup.to_owned());
        let mut hash = None;
        for stored in &candidates[..n] {
            if reject_links(stored).is_err() {
                continue;
            }
            let digest = match hash {
                Some(h) => h,
                None => {
                    let h = fingerprint(source)?;
                    hash = Some(h);
                    h
                }
            };
            if fingerprint(stored).ok() != Some(digest) {
                continue;
            }
            // A link takes the peer's timestamp. Don't promote a newer
            // version ahead of an existing first-seen backup.
            if backup.file_name() != stored.file_name() {
                if let Some(first) = prior_backup(
                    &[root.to_owned()],
                    backup.file_name().unwrap().to_str().unwrap(),
                ) {
                    if stored.metadata()?.modified()? <= first.metadata()?.modified()?
                        && fingerprint(&first)? != digest
                    {
                        continue;
                    }
                }
            }
            fs::create_dir_all(folder)?;
            reject_links(backup)?;
            return Ok(fs::hard_link(stored, backup).is_ok());
        }
        Ok(false)
    }
}

/// Only one level of Atelier-owned backup directories is eligible. The client
/// sends back a digest of the preview. No client-supplied path is accepted.
pub fn duplicates(root: &Path, confirmation: Option<&str>) -> Result<serde_json::Value> {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, HashSet};
    reject_links(root)?;
    let mut files = BTreeMap::<u64, Vec<PathBuf>>::new();
    let mut first = BTreeMap::new();
    if root.try_exists()? {
        for item in fs::read_dir(root)? {
            let dir = item?.path();
            let meta = fs::symlink_metadata(&dir)?;
            if !owner(&dir) || !meta.is_dir() || linked(&meta) {
                continue;
            }
            for file in fs::read_dir(&dir)? {
                let path = file?.path();
                if !managed(&path) {
                    continue;
                }
                let meta = fs::symlink_metadata(&path)?;
                if !linked(&meta) && meta.is_file() && meta.len() > 0 {
                    let key = path.file_name().unwrap().to_owned();
                    let stamp = (meta.modified()?, path.clone());
                    first
                        .entry(key)
                        .and_modify(|old| {
                            if stamp < *old {
                                *old = stamp.clone()
                            }
                        })
                        .or_insert(stamp);
                    files.entry(meta.len()).or_default().push(path);
                }
            }
        }
    }
    let mut plan = Vec::new();
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    for (size, mut paths) in files {
        if paths.len() < 2 {
            continue;
        }
        paths.sort();
        paths.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
        let mut sources = BTreeMap::new();
        let mut distinct = HashSet::new();
        for path in paths {
            reject_links(&path)?;
            let identity = same_file::Handle::from_path(&path)?;
            if !distinct.insert(identity) {
                continue;
            }
            let hash = fingerprint(&path)?;
            let name = path.file_name().unwrap();
            let (_, earliest) = &first[name];
            let key = (
                hash,
                if earliest != &path && fingerprint(earliest)? != hash {
                    Some(name.to_owned())
                } else {
                    None
                },
            );
            if let Some(src) = sources.get(&key) {
                let src: &PathBuf = src;
                digest.update(src.as_os_str().as_encoded_bytes());
                digest.update([0]);
                digest.update(path.as_os_str().as_encoded_bytes());
                digest.update(hash);
                bytes += size;
                plan.push((src.clone(), path, hash, size));
            } else {
                sources.insert(key, path);
            }
        }
    }
    let ticket = hex::encode(digest.finalize());
    let mut merged = 0;
    let mut saved = 0;
    if let Some(key) = confirmation {
        ensure!(key == ticket, "备份已变化，请重新扫描");
        for (src, path, hash, size) in &plan {
            // Publication by rename is atomic, including on Windows. Never
            // delete a backup in order to make space for its replacement.
            let merge = || -> Result<()> {
                reject_links(src)?;
                reject_links(path)?;
                let tmp = tempfile::tempdir_in(path.parent().unwrap())?;
                let link = tmp.path().join("verified");
                fs::hard_link(src, &link)?;
                ensure!(
                    fingerprint(&link)? == *hash && fingerprint(path)? == *hash,
                    "备份已变化"
                );
                fs::rename(&link, path)?;
                Ok(())
            };
            match merge() {
                Ok(()) => {
                    merged += 1;
                    saved += size;
                }
                Err(e) => eprintln!("backup: {e:#}"),
            }
        }
    }
    Ok(json!({"ticket":ticket,"count":plan.len(),"bytes":bytes,"merged":merged,"saved":saved}))
}
