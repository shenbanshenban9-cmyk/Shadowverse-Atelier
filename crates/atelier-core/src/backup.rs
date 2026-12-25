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
        for item in &mut migration.files {
            item.copy()?;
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
        .min_by_key(|(time, _)| *time)
        .map(|(_, path)| path)
}
