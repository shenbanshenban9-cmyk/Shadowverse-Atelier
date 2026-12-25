//! Same-directory publication and ordered, optimistic multi-file transactions.
use crate::Result;
use anyhow::{anyhow, ensure, Context};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};

pub(crate) fn fingerprint(path: &Path) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash.finalize().into())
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
    io::copy(&mut File::open(source)?, &mut tmp)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

const CHANGED: &str = "资源已发生变化，请重试";
struct Change {
    target: PathBuf,
    old: Option<NamedTempFile>,
    new: NamedTempFile,
}
impl Change {
    fn publish(&self) -> Result<()> {
        let tmp = copy_for_publish(self.new.path(), &self.target)?;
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
        if let Some(old) = &self.old {
            copy_for_publish(old.path(), &self.target)?.persist(&self.target)?;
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
        new.write_all(&data)?;
        if let Some(change) = self.changes.iter_mut().find(|c| c.target == target) {
            change.new = new;
        } else {
            let old = if target.try_exists()? {
                let mut snapshot = temporary(&self.scratch)?;
                io::copy(&mut File::open(&target)?, &mut snapshot)?;
                Some(snapshot)
            } else {
                None
            };
            self.changes.push(Change { target, old, new });
        }
        Ok(())
    }
    pub fn add_backup(&mut self, backup_path: PathBuf, source_path: PathBuf) {
        self.backups.entry(backup_path).or_insert(source_path);
    }
    pub fn commit<F: FnMut(f32)>(&mut self, mut progress: F) -> Result<usize> {
        let mut snapshots = crate::backup::Snapshots::default();
        for (backup, source) in &self.backups {
            crate::backup::reject_links(backup)?;
            if backup.is_file() || snapshots.reuse(backup, source)? {
                continue;
            }
            let tmp = copy_for_publish(source, backup)?;
            if let Err(e) = tmp.persist_noclobber(backup) {
                if e.error.kind() != io::ErrorKind::AlreadyExists || !backup.is_file() {
                    return Err(e.into());
                }
            }
        }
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
