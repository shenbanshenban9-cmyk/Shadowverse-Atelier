//! 游戏数据库只读访问。sqlite3mc 仅接触经哈希确认的临时副本。
use crate::{Error, Result};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(windows)]
mod native;
#[cfg(any(windows, test))]
mod prefs_bundle;

pub fn find_persistent(path: &Path) -> Result<PathBuf> {
    let path = path
        .to_str()
        .map(|p| Path::new(p.trim().trim_matches('"')))
        .unwrap_or(path);
    let expanded = if let (Ok(tail), Some(home)) = (path.strip_prefix("~"), std::env::home_dir()) {
        home.join(tail)
    } else {
        path.to_owned()
    };
    let root = if expanded.is_file() {
        expanded
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        &expanded
    };
    let valid = |p: &Path| p.join("meta").is_file() && p.join("dat").is_dir();
    for p in [root.to_owned(), root.join("Persistent")] {
        if valid(&p) {
            return Ok(p.canonicalize()?);
        }
    }
    if root.is_dir() {
        for item in fs::read_dir(root)? {
            let item = item?;
            if item.file_name().to_string_lossy().ends_with("_Data") {
                let p = item.path().join("Persistent");
                if valid(&p) {
                    return Ok(p.canonicalize()?);
                }
            }
        }
    }
    Err(Error::Persistent)
}

fn sqlite_windows_path(name: &str) -> Cow<'_, str> {
    if let Some(tail) = name.strip_prefix(r"\\?\UNC\") {
        Cow::Owned(format!(r"\\{tail}"))
    } else {
        Cow::Borrowed(name.strip_prefix(r"\\?\").unwrap_or(name))
    }
}

// 调用方先转绝对路径，避免在此依赖运行平台的路径语法和工作目录。
fn sqlite_readonly_uri(path: &Path) -> Result<String> {
    let name = sqlite_windows_path(path.to_str().ok_or(Error::Index("路径不是 UTF-8"))?);
    let uri = if name.starts_with(r"\\") {
        format!("file:{}", name.replace('\\', "/"))
    } else if name.starts_with('/') {
        format!("file://{name}")
    } else if matches!(name.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
    {
        format!("file:///{}", name.replace('\\', "/"))
    } else {
        return Err(Error::Index("需要绝对路径"));
    };
    let escaped = uri
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    Ok(format!("{escaped}?mode=ro&immutable=1"))
}

fn readonly(path: &Path) -> Result<Connection> {
    let uri = sqlite_readonly_uri(&std::path::absolute(path)?)?;
    // bundled SQLite 未开启 SQLITE_ALLOW_URI_AUTHORITY。把 UNC 的 //server
    // 放进空 authority 后的路径，避免报 invalid uri authority。
    let uri = if uri.starts_with("file:///") {
        uri
    } else {
        uri.replacen("file://", "file:////", 1)
    };
    Ok(Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?)
}

pub trait MetaDecryptor {
    /// 缓存未命中时先检查平台支持，避免无谓复制整份索引。
    fn check_available(&self) -> Result<()> {
        Ok(())
    }

    /// `copy` 是缓存目录中的独立副本，成功时必须关闭所有句柄。
    fn decrypt(&self, data_dir: &Path, copy: &Path) -> Result<()>;
}

pub struct PlatformDecryptor;
#[cfg(not(windows))]
impl MetaDecryptor for PlatformDecryptor {
    fn decrypt(&self, _: &Path, _: &Path) -> Result<()> {
        self.check_available()
    }
    fn check_available(&self) -> Result<()> {
        Err(Error::Index(
            "加密 meta 尚无明文缓存，请先在 Windows 使用客户端 libnative.dll 生成 indexes 缓存",
        ))
    }
}

fn digest(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn unlock_encrypted_meta(
    persistent: &Path,
    cache: &Path,
    decryptor: &dyn MetaDecryptor,
) -> Result<PathBuf> {
    static LOCK: Mutex<()> = Mutex::new(());
    let source = persistent.join("meta");
    let hash = digest(&source)?;
    let folder = cache.join("indexes");
    let target = folder.join(format!("{hash}.sqlite"));
    let _guard = LOCK.lock().map_err(|_| Error::Index("解密锁异常"))?;
    if target.is_file() {
        return Ok(target);
    }
    decryptor.check_available()?;
    fs::create_dir_all(&folder)?;
    // 同一文件系统内原子发布，临时目录也负责清理 journal/wal。
    let temp = tempfile::tempdir_in(&folder)?;
    let copy = temp.path().join("meta.tmp");
    io::copy(&mut File::open(source)?, &mut File::create(&copy)?)?;
    if digest(&copy)? != hash {
        return Err(Error::Index("游戏资源索引正在更新，请完成后重试"));
    }
    decryptor.decrypt(persistent.parent().ok_or(Error::Persistent)?, &copy)?;
    {
        let db = readonly(&copy)?;
        if db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? != "ok" {
            return Err(Error::Index("国际服资源索引校验失败"));
        }
        db.prepare("SELECT n,h,e FROM a LIMIT 1")?
            .query([])?
            .next()?;
    }
    fs::rename(copy, &target)?;
    Ok(target)
}

pub fn index_path(persistent: &Path, cache: &Path) -> Result<PathBuf> {
    let source = persistent.join("meta");
    let mut header = Vec::new();
    File::open(&source)?.take(16).read_to_end(&mut header)?;
    if header == b"SQLite format 3\0" {
        return Ok(source);
    }
    unlock_encrypted_meta(persistent, cache, &PlatformDecryptor)
}

#[derive(Debug, PartialEq)]
pub struct Asset {
    pub path: PathBuf,
    pub seed: i64,
}
#[derive(Debug)]
pub struct ClientIndex {
    pub assets: BTreeMap<String, Asset>,
    pub material_deps: BTreeMap<String, Vec<String>>,
}

pub fn dependencies(persistent: &Path, cache: &Path, name: &str) -> Result<Vec<String>> {
    let db = readonly(&index_path(persistent, cache)?)?;
    let mut stmt = db.prepare("WITH RECURSIVE deps(i) AS (SELECT i FROM a WHERE n=?1 UNION SELECT r.t FROM r JOIN deps ON r.f=deps.i) SELECT a.n FROM a JOIN deps ON a.i=deps.i WHERE a.n NOT IN (?1,'shader')")?;
    let names = stmt.query_map([name], |r| r.get(0))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

pub fn open_index(persistent: &Path, cache: &Path) -> Result<ClientIndex> {
    let db = readonly(&index_path(persistent, cache)?)?;
    let mut assets = BTreeMap::new();
    let mut stmt = db.prepare("SELECT n,h,e FROM a")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let hash: String = row.get(1)?;
        if hash.len() < 2
            || !hash
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(Error::Index("资源哈希文件名无效"));
        }
        let path = persistent.join("dat").join(&hash[..2]).join(&hash);
        assets.insert(
            row.get(0)?,
            Asset {
                path,
                seed: row.get(2)?,
            },
        );
    }
    let mut material_deps = BTreeMap::<String, Vec<String>>::new();
    let mut stmt = db.prepare(
        "SELECT a.n,b.n FROM r JOIN a ON a.i=r.f JOIN a b ON b.i=r.t
        WHERE a.n LIKE 'Card/Materials/%' AND b.n LIKE '%Card/Textures/%'",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        material_deps
            .entry(row.get(0)?)
            .or_default()
            .push(row.get(1)?);
    }
    Ok(ClientIndex {
        assets,
        material_deps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readonly_uris_are_platform_independent() {
        for (path, uri) in [
            ("/abs/path", "file:///abs/path"),
            (r"C:\foo\meta", "file:///C:/foo/meta"),
            (r"\\?\C:\foo\meta", "file:///C:/foo/meta"),
            (r"\\server\share\meta", "file://server/share/meta"),
            (r"\\?\UNC\server\share\meta", "file://server/share/meta"),
            ("/游戏/%?#/meta", "file:///游戏/%25%3F%23/meta"),
            (r"\\?\C:\%23#\meta", "file:///C:/%2523%23/meta"),
        ] {
            assert_eq!(
                sqlite_readonly_uri(Path::new(path)).unwrap(),
                format!("{uri}?mode=ro&immutable=1")
            );
        }
    }
    #[test]
    fn native_sqlite_paths_preserve_windows_roots() {
        assert_eq!(sqlite_windows_path(r"\\?\C:\foo\meta"), r"C:\foo\meta");
        assert_eq!(
            sqlite_windows_path(r"\\?\UNC\server\share\meta"),
            r"\\server\share\meta"
        );
        assert_eq!(
            sqlite_windows_path(r"\\server\share\meta"),
            r"\\server\share\meta"
        );
    }
    fn create(path: &Path) {
        Connection::open(path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE a(i INTEGER,n TEXT,h TEXT,e INTEGER);
            CREATE TABLE r(f INTEGER,t INTEGER);
            INSERT INTO a VALUES (1,'Card/Materials/A','abcdef',-42),
              (2,'Assets/Card/Textures/B','xy1234',9),(3,'Other','ef6543',0);
            INSERT INTO r VALUES(1,2),(1,3),(3,2);",
            )
            .unwrap();
    }
    #[test]
    fn discover_and_read_immutable() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("游戏 # %23");
        let p = root.join("Game_Data/Persistent");
        fs::create_dir_all(p.join("dat")).unwrap();
        let exe = root.join("Game.exe");
        File::create(&exe).unwrap();
        assert!(find_persistent(&exe).is_err());
        create(&p.join("meta"));
        for path in [&p, p.parent().unwrap(), &root, &exe] {
            assert_eq!(find_persistent(path).unwrap(), p.canonicalize().unwrap());
        }
        let index = open_index(&p, dir.path()).unwrap();
        assert_eq!(index.assets.len(), 3);
        assert_eq!(
            index.assets["Card/Materials/A"],
            Asset {
                path: p.join("dat/ab/abcdef"),
                seed: -42
            }
        );
        assert_eq!(
            index.material_deps,
            BTreeMap::from([(
                "Card/Materials/A".into(),
                vec!["Assets/Card/Textures/B".into()]
            )])
        );
        assert!(readonly(&p.join("meta"))
            .unwrap()
            .execute("DELETE FROM a", [])
            .is_err());
        assert!(!dir.path().join("indexes").exists());
    }
    struct Fake(bool);
    impl MetaDecryptor for Fake {
        fn decrypt(&self, _: &Path, copy: &Path) -> Result<()> {
            assert_eq!(fs::read(copy)?, b"ciphertext");
            if self.0 {
                fs::remove_file(copy)?;
                create(copy);
            }
            Ok(())
        }
    }
    #[test]
    fn cache_validated_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let p = cache.join("Persistent");
        fs::create_dir(&p).unwrap();
        fs::write(p.join("meta"), b"ciphertext").unwrap();
        #[cfg(not(windows))]
        assert!(index_path(&p, cache)
            .unwrap_err()
            .to_string()
            .contains("Windows"));
        assert!(unlock_encrypted_meta(&p, cache, &Fake(false)).is_err());
        assert_eq!(fs::read_dir(cache.join("indexes")).unwrap().count(), 0);
        let file = unlock_encrypted_meta(&p, cache, &Fake(true)).unwrap();
        assert_eq!(index_path(&p, cache).unwrap(), file);
        assert_eq!(open_index(&p, cache).unwrap().assets.len(), 3);
        assert_eq!(fs::read(p.join("meta")).unwrap(), b"ciphertext");
    }
}
