//! Same-directory publication and ordered, optimistic multi-file transactions.
use crate::Result;
use anyhow::{anyhow, ensure, Context};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};

pub(crate) fn fingerprint(path: &Path) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash.finalize().into())
}

/// Compare directly and stop at the first changed chunk. A single large scene
/// and its backup must not have to fit in memory together when listing mods.
pub(crate) fn files_equal(left: &Path, right: &Path) -> io::Result<bool> {
    let mut left = File::open(left)?;
    let mut right = File::open(right)?;
    let mut remaining = left.metadata()?.len();
    if remaining != right.metadata()?.len() {
        return Ok(false);
    }
    let mut a = [0; 32 * 1024];
    let mut b = [0; 32 * 1024];
    while remaining > 0 {
        let n = remaining.min(a.len() as u64) as usize;
        left.read_exact(&mut a[..n])?;
        right.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(left.read(&mut a[..1])? == 0 && right.read(&mut b[..1])? == 0)
}

fn temporary(dir: &Path) -> io::Result<NamedTempFile> {
    fs::create_dir_all(dir)?;
    Builder::new().suffix(".tmp").tempfile_in(dir)
}

pub(crate) fn sibling(path: &Path) -> Result<NamedTempFile> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(temporary(parent)?)
}

pub(crate) fn atomic_write(target: &Path, data: &[u8]) -> Result<()> {
    let mut tmp = sibling(target)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(target)?;
    Ok(())
}

fn copy_for_publish(source: &Path, target: &Path) -> Result<NamedTempFile> {
    let mut tmp = sibling(target)?;
    let mut file = File::open(source)?;
    let size = file.metadata()?.len();
    ensure!(
        io::copy(&mut file, &mut tmp)? == size,
        "资源复制不完整，请重新读取游戏"
    );
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

#[cfg(windows)]
fn available(path: &Path) -> io::Result<u64> {
    use std::{os::windows::ffi::OsStrExt, ptr};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut space = 0u64;
    // The directory is NUL terminated. Only the caller-accessible byte count is requested.
    if unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &mut space, ptr::null_mut(), ptr::null_mut()) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(space)
}

#[cfg(windows)]
fn check_batch_space(changes: &[Change]) -> Result<()> {
    // Staging and backups have already been allocated. Each rename needs one
    // additional sibling, including when restoring in reverse order. Do not
    // rely on earlier shrinks freeing space (old files may be hard-linked).
    let mut drives = BTreeMap::<PathBuf, u64>::new();
    let mut free = BTreeMap::<PathBuf, u64>::new();
    for change in changes {
        let path = std::path::absolute(&change.target)?;
        let parent = path.parent().context("无效的资源路径")?;
        let remaining = match free.get(parent) {
            Some(bytes) => *bytes,
            None => {
                fs::create_dir_all(parent)?;
                let bytes = available(parent).context("无法检查游戏目录的可用空间")?;
                free.insert(parent.to_owned(), bytes);
                bytes
            }
        };
        let drive = path.components().next().context("无效的资源路径")?;
        let growth = drives.entry(PathBuf::from(drive.as_os_str())).or_default();
        let new = change.new.as_file().metadata()?.len();
        let old = change
            .old
            .as_ref()
            .map(|f| f.as_file().metadata())
            .transpose()?
            .map_or(0, |m| m.len());
        ensure!(
            remaining >= growth.saturating_add(new.max(old)),
            "游戏目录空间不足，无法安全写入和回滚，请清理空间后重试"
        );
        *growth = growth.saturating_add(new.saturating_sub(old));
    }
    Ok(())
}

const CHANGED: &str = "资源已发生变化，请重试";
struct Change {
    target: PathBuf,
    old: Option<NamedTempFile>,
    new: NamedTempFile,
    new_hash: [u8; 32],
}
impl Change {
    fn publish(&self) -> Result<()> {
        let tmp = copy_for_publish(self.new.path(), &self.target)?;
        ensure!(
            fingerprint(tmp.path())? == self.new_hash,
            "待写入资源校验失败"
        );
        if let Some(old) = &self.old {
            ensure!(
                self.target.is_file() && fingerprint(&self.target)? == fingerprint(old.path())?,
                CHANGED
            );
            tmp.persist(&self.target)?;
        } else {
            tmp.persist_noclobber(&self.target).map_err(|e| {
                if e.error.kind() == io::ErrorKind::AlreadyExists {
                    anyhow!(CHANGED)
                } else {
                    e.into()
                }
            })?;
        }
        Ok(())
    }
    fn restore(&self) -> Result<()> {
        ensure!(
            fingerprint(&self.target)? == self.new_hash,
            "写入后文件被其他程序修改，已保留外部修改，请检查游戏资源"
        );
        if let Some(old) = &self.old {
            let tmp = copy_for_publish(old.path(), &self.target)?;
            ensure!(
                fingerprint(tmp.path())? == fingerprint(old.path())?,
                "回滚副本校验失败"
            );
            tmp.persist(&self.target)?;
        } else {
            fs::remove_file(&self.target)?;
        }
        Ok(())
    }
}

pub struct Transaction {
    scratch: PathBuf,
    changes: Vec<Change>,
    backups: BTreeMap<PathBuf, PathBuf>,
}
impl Transaction {
    pub fn new(scratch_dir: &Path) -> Self {
        Self {
            scratch: scratch_dir.to_owned(),
            changes: vec![],
            backups: BTreeMap::new(),
        }
    }
    pub(crate) fn contains(&self, target: &Path) -> bool {
        self.changes.iter().any(|c| c.target == target)
    }
    pub fn current(&self, target: &Path) -> Result<Vec<u8>> {
        let path = self
            .changes
            .iter()
            .find(|c| c.target == target)
            .map_or(target, |c| c.new.path());
        Ok(fs::read(path)?)
    }
    pub(crate) fn original(&self, target: &Path) -> Result<Vec<u8>> {
        let path = self
            .changes
            .iter()
            .find(|c| c.target == target)
            .and_then(|c| c.old.as_ref())
            .map_or(target, |f| f.path());
        Ok(fs::read(path)?)
    }
    pub fn put(&mut self, target: PathBuf, data: Vec<u8>) -> Result<()> {
        let mut new = temporary(&self.scratch)?;
        let new_hash = Sha256::digest(&data).into();
        new.write_all(&data)?;
        if let Some(change) = self.changes.iter_mut().find(|c| c.target == target) {
            change.new = new;
            change.new_hash = new_hash;
        } else {
            let old = if target.try_exists()? {
                let mut snapshot = temporary(&self.scratch)?;
                io::copy(&mut File::open(&target)?, &mut snapshot)?;
                Some(snapshot)
            } else {
                None
            };
            self.changes.push(Change {
                target,
                old,
                new,
                new_hash,
            });
        }
        Ok(())
    }
    pub fn add_backup(&mut self, backup_path: PathBuf, source_path: PathBuf) {
        self.backups.entry(backup_path).or_insert(source_path);
    }
    pub(crate) fn commit_game<F: FnMut(f32)>(
        &mut self,
        ctx: &crate::AtelierContext,
        progress: F,
    ) -> Result<usize> {
        let paths = self
            .changes
            .iter()
            .map(|change| change.target.clone())
            .collect();
        let backups: Vec<_> = self.backups.keys().cloned().collect();
        let count = self.commit(progress)?;
        crate::resource_watch::published(ctx, paths, &backups);
        Ok(count)
    }
    pub fn commit<F: FnMut(f32)>(&mut self, mut progress: F) -> Result<usize> {
        let mut snapshots = crate::backup::Snapshots::default();
        let originals: BTreeMap<_, _> = self
            .changes
            .iter()
            .filter_map(|c| Some((&c.target, c.old.as_ref()?.path())))
            .collect();
        for (backup, source) in &self.backups {
            crate::backup::reject_links(backup)?;
            if backup.is_file() {
                ensure!(
                    backup.metadata()?.len() > 0,
                    "原始备份为空，请先检查备份或修复游戏资源"
                );
                continue;
            }
            // Never capture a concurrently changed live file as a first-seen
            // backup. Publication will separately recheck the live target.
            let source = originals.get(source).copied().unwrap_or(source);
            ensure!(
                source.metadata()?.len() > 0,
                "原始资源为空，无法备份，请先修复游戏资源"
            );
            if snapshots.reuse(backup, source)? {
                continue;
            }
            #[cfg(windows)]
            {
                let dir = backup.parent().context("无效的备份目录")?;
                fs::create_dir_all(dir)?;
                ensure!(
                    available(dir)? >= source.metadata()?.len(),
                    "备份目录空间不足，请清理空间后重试"
                );
            }
            let tmp = copy_for_publish(source, backup)?;
            ensure!(
                fingerprint(tmp.path())? == fingerprint(source)?,
                "原始备份校验失败"
            );
            if let Err(e) = tmp.persist_noclobber(backup) {
                if e.error.kind() != io::ErrorKind::AlreadyExists
                    || !backup.is_file()
                    || fingerprint(backup)? != fingerprint(source)?
                {
                    return Err(e.into());
                }
            }
        }
        #[cfg(windows)]
        check_batch_space(&self.changes)?;
        let total = self.changes.len();
        for (i, change) in self.changes.iter().enumerate() {
            if let Err(error) = change.publish() {
                let mut failures = vec![];
                for previous in self.changes[..i].iter().rev() {
                    if let Err(e) = previous.restore() {
                        failures.push(e.to_string());
                    }
                }
                if !failures.is_empty() {
                    return Err(error).context(format!("回滚失败：{}", failures.join(", ")));
                }
                return Err(error);
            }
            progress((i + 1) as f32 / total as f32);
        }
        self.changes.clear();
        self.backups.clear();
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_backup_uses_snapshot_and_empty_backup_blocks_publication() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let asset = tmp.path().join("game");
        let backup = tmp.path().join("backup/original");
        fs::write(&asset, b"first")?;
        let mut tx = Transaction::new(tmp.path());
        tx.add_backup(backup.clone(), asset.clone());
        tx.put(asset.clone(), b"mod".to_vec())?;
        fs::write(&asset, b"external")?;
        assert!(tx.commit(|_| {}).unwrap_err().to_string().contains(CHANGED));
        assert_eq!(fs::read(&asset)?, b"external");
        assert_eq!(fs::read(&backup)?, b"first");
        fs::write(&asset, b"first")?;
        fs::write(&backup, [])?;
        assert!(tx
            .commit(|_| {})
            .unwrap_err()
            .to_string()
            .contains("备份为空"));
        assert_eq!(fs::read(&asset)?, b"first");
        Ok(())
    }

    #[test]
    fn corrupted_staging_rolls_back_already_published_file() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let targets = [tmp.path().join("a"), tmp.path().join("b")];
        let mut tx = Transaction::new(tmp.path());
        for path in &targets {
            fs::write(path, [1])?;
            tx.put(path.clone(), vec![2])?;
        }
        fs::write(tx.changes[1].new.path(), [3])?;
        assert!(tx
            .commit(|_| {})
            .unwrap_err()
            .to_string()
            .contains("校验失败"));
        for path in &targets {
            assert_eq!(fs::read(path)?, [1]);
        }
        Ok(())
    }

    #[test]
    #[ignore = "large batch, writes and syncs 512 synthetic files and backup copies"]
    fn large_batch_last_conflict_rolls_back_then_retries() -> Result<()> {
        const N: usize = 512;
        let tmp = crate::test_tempdir()?;
        let game = tmp.path().join("game");
        let backup = tmp.path().join("backup");
        let scratch = tmp.path().join("stage");
        fs::create_dir(&game)?;
        let mut tx = Transaction::new(&scratch);
        let start = std::time::Instant::now();
        for n in 0..N {
            let path = game.join(n.to_string());
            fs::write(&path, n.to_le_bytes())?;
            tx.put(path.clone(), vec![0])?;
            tx.put(path.clone(), (n + N).to_le_bytes().into())?;
            tx.add_backup(backup.join(n.to_string()), path);
        }
        let staged = start.elapsed();
        let last = game.join((N - 1).to_string());
        let mut calls = 0;
        let start = std::time::Instant::now();
        let result = tx.commit(|_| {
            calls += 1;
            if calls == N - 1 {
                fs::write(&last, b"external").unwrap();
            }
        });
        let rollback = start.elapsed();
        assert_eq!(calls, N - 1);
        assert!(result.unwrap_err().to_string().contains(CHANGED));
        assert_eq!(fs::read(&last)?, b"external");
        for n in 0..N - 1 {
            assert_eq!(fs::read(game.join(n.to_string()))?, n.to_le_bytes());
        }
        fs::write(last, (N - 1).to_le_bytes())?;
        let start = std::time::Instant::now();
        assert_eq!(tx.commit(|_| {})?, N);
        eprintln!(
            "512 files staged twice={staged:?}, backup+conflict+rollback={rollback:?}, retry={:?}",
            start.elapsed()
        );
        for n in 0..N {
            assert_eq!(fs::read(game.join(n.to_string()))?, (n + N).to_le_bytes());
            assert_eq!(fs::read(backup.join(n.to_string()))?, n.to_le_bytes());
        }
        assert_eq!(fs::read_dir(&scratch)?.count(), 0);
        Ok(())
    }
}
