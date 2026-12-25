use anyhow::{Context, Result};
use std::{fs, path::Path};

#[cfg(not(windows))]
pub type Instance = fs::File;

#[cfg(not(windows))]
pub fn acquire(data: &Path) -> Result<Instance> {
    fs::create_dir_all(data)?;
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join(".atelier.lock"))?;
    file.try_lock()
        .context("数据目录已被占用，请关闭另一份影之工坊")?;
    // Leave the inode in place. Closing the descriptor releases the OS lock, even after a crash.
    Ok(file)
}

#[cfg(windows)]
pub struct Instance(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: this instance exclusively owns the successful CreateMutexW handle.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
pub fn acquire(data: &Path) -> Result<Instance> {
    use sha2::{Digest, Sha256};
    use unicode_casefold::UnicodeCaseFold;
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    };
    fs::create_dir_all(data)?;
    let path = data.canonicalize()?;
    let path = path.to_str().context("数据目录不是有效的 Unicode 路径")?;
    let resolved = match path.strip_prefix(r"\\?\UNC\") {
        Some(unc) => format!(r"\\{unc}"),
        None => path.trim_start_matches(r"\\?\").to_owned(),
    };
    let hash = format!(
        "{:x}",
        Sha256::digest(resolved.case_fold().collect::<String>())
    );
    let name: Vec<u16> = format!(r"Local\ShadowverseAtelier-{}", &hash[..24])
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: the name is NUL-terminated and lives through the call. Read last-error immediately.
    let (handle, code) = unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        (handle, GetLastError())
    };
    if handle.is_null() {
        return Err(std::io::Error::from_raw_os_error(code as i32).into());
    }
    let guard = Instance(handle);
    anyhow::ensure!(code != ERROR_ALREADY_EXISTS, "此数据目录的影之工坊已在运行");
    Ok(guard)
}

#[cfg(test)]
#[test]
fn lock_is_scoped_to_directory_and_released_on_drop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let guard = acquire(dir.path())?;
    assert!(acquire(dir.path()).is_err());
    let _other = acquire(&dir.path().join("other"))?;
    drop(guard);
    acquire(dir.path())?;
    Ok(())
}
