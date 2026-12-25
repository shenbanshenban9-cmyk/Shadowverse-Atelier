use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{ffi::c_void, path::Path};

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attributes: *const c_void, owner: i32, name: *const u16) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
    fn ShowWindow(window: *mut c_void, command: i32) -> i32;
    fn SetForegroundWindow(window: *mut c_void) -> i32;
}
pub struct Instance(*mut c_void);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub fn acquire(data: &Path) -> Result<Option<Instance>> {
    let path = data
        .canonicalize()?
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_lowercase();
    let digest = hex::encode(Sha256::digest(path.as_bytes()));
    let name = format!("Local\\ShadowverseAtelier-{}", &digest[..24]);
    let wide = name.encode_utf16().chain([0]).collect::<Vec<_>>();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let exists = unsafe { GetLastError() } == 183;
    let guard = Instance(handle);
    if exists {
        let title = concat!("影之工坊 v", env!("CARGO_PKG_VERSION"))
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let window = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !window.is_null() {
            unsafe {
                ShowWindow(window, 9);
                SetForegroundWindow(window);
            }
        }
        return Ok(None);
    }
    Ok(Some(guard))
}
