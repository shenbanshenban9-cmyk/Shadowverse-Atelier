use super::{prefs_bundle, MetaDecryptor, PlatformDecryptor};
use crate::{Error, Result};
use libloading::Library;
use std::{
    ffi::{c_char, c_int, c_void, CString},
    path::Path,
    ptr,
};

type Db = *mut c_void;
type Open = unsafe extern "C" fn(*const c_char, *mut Db) -> c_int;
type Config = unsafe extern "C" fn(Db, *const c_char, c_int) -> c_int;
type Key = unsafe extern "C" fn(Db, *const c_void, c_int) -> c_int;
type Close = unsafe extern "C" fn(Db) -> c_int;

impl MetaDecryptor for PlatformDecryptor {
    fn decrypt(&self, data_dir: &Path, copy: &Path) -> Result<()> {
        let prefs = prefs_bundle::preferences(&data_dir.join("data.unity3d"))?;
        let cipher = prefs
            .get("sqlite3mcCipherType")
            .and_then(|s| s.parse::<c_int>().ok())
            .ok_or(Error::Prefs("缺少有效的 sqlite3mcCipherType"))?;
        let password = prefs
            .get("sqlite3mcKey")
            .ok_or(Error::Prefs("缺少 sqlite3mcKey"))?
            .as_bytes();
        let dll = data_dir.join("Plugins/x86_64/libnative.dll");
        if !dll.is_file() {
            return Err(Error::Index(
                "国际服缺少 libnative.dll，请验证游戏文件完整性",
            ));
        }
        let name = copy.to_str().ok_or(Error::Index("缓存路径不是 UTF-8"))?;
        let path = CString::new(super::sqlite_windows_path(name).as_bytes())
            .map_err(|_| Error::Index("无效缓存路径"))?;
        // SAFETY: 仅从指定游戏安装目录加载客户端 C ABI。先解析全部符号，
        // 再打开临时副本。库和参数活到 close 之后，失败的 open 也可能返回句柄。
        unsafe {
            let lib = Library::new(dll.canonicalize()?)?;
            let open = lib.get::<Open>(b"sqlite3_open")?;
            let config = lib.get::<Config>(b"sqlite3mc_config")?;
            let key = lib.get::<Key>(b"sqlite3_key")?;
            let rekey = lib.get::<Key>(b"sqlite3_rekey")?;
            let close = lib.get::<Close>(b"sqlite3_close")?;
            let mut db = ptr::null_mut();
            if open(path.as_ptr(), &mut db) != 0 || db.is_null() {
                if !db.is_null() {
                    close(db);
                }
                return Err(Error::Index("国际服资源索引副本无法打开"));
            }
            config(db, c"cipher".as_ptr(), cipher);
            let ok = key(db, password.as_ptr().cast(), password.len() as c_int) == 0
                && rekey(db, ptr::null(), 0) == 0;
            if close(db) != 0 || !ok {
                return Err(Error::Index("国际服资源索引解码失败，请更新工坊"));
            }
        }
        Ok(())
    }
}
