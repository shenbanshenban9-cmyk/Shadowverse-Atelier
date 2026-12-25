//! Desktop-compatible profile storage and installation boundaries.
use crate::{transaction::atomic_write, Result};
use anyhow::{ensure, Context};
use atelier_master::index::find_persistent;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerMode {
    #[default]
    Cn,
    Global,
}
impl ServerMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cn => "国服",
            Self::Global => "国际服",
        }
    }
    fn other(self) -> Self {
        match self {
            Self::Cn => Self::Global,
            Self::Global => Self::Cn,
        }
    }
}

pub fn active_server(base_data: &Path) -> ServerMode {
    fs::read(base_data.join("server-mode.json"))
        .ok()
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
        .and_then(|v| serde_json::from_value(v["server"].clone()).ok())
        .unwrap_or_default()
}
pub fn save_active_server(base_data: &Path, server: ServerMode) -> Result<()> {
    atomic_write(
        &base_data.join("server-mode.json"),
        &serde_json::to_vec(&json!({"server":server}))?,
    )
}
pub fn profile_data_dir(base_data: &Path, server: ServerMode) -> PathBuf {
    match server {
        ServerMode::Cn => base_data.to_owned(),
        ServerMode::Global => base_data.join("profiles/global"),
    }
}

mod optional_path {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        path: &Option<PathBuf>,
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        path.as_deref().unwrap_or(Path::new("")).serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Option<PathBuf>, D::Error> {
        Ok(Option::<PathBuf>::deserialize(d)?.filter(|p| !p.as_os_str().is_empty()))
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSettings {
    pub path: PathBuf,
    #[serde(default)]
    pub previous: Vec<PathBuf>,
    #[serde(default, with = "optional_path")]
    pub game_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_layout: Option<Value>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}
impl ProfileSettings {
    pub fn load(base: &Path, server: ServerMode) -> Result<Self> {
        let dir = profile_data_dir(base, server);
        let mut cfg: Value = match fs::read(dir.join("settings.json")) {
            Ok(data) => serde_json::from_slice(&data)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(e.into()),
        };
        let obj = cfg.as_object_mut().context("设置格式无效")?;
        obj.entry("path").or_insert_with(|| json!(dir.join("备份")));
        if server == ServerMode::Global {
            obj.entry("gamePath")
                .or_insert_with(|| json!(discover_global_game_path()));
        }
        let settings: Self = serde_json::from_value(cfg)?;
        ensure!(!settings.path.as_os_str().is_empty(), "备份路径不能为空");
        Ok(settings)
    }
    pub fn save(&self, data_dir: &Path) -> Result<()> {
        atomic_write(&data_dir.join("settings.json"), &serde_json::to_vec(self)?)
    }
    pub fn backup_roots(&self, base: &Path, server: ServerMode) -> Vec<PathBuf> {
        let mut roots = vec![self.path.clone()];
        let legacy = base
            .parent()
            .filter(|_| server == ServerMode::Cn)
            .map(|p| p.join("备份"));
        for root in self.previous.iter().chain(legacy.iter()) {
            if !roots.contains(root) {
                roots.push(root.clone());
            }
        }
        roots
    }
}

#[cfg(not(windows))]
pub fn discover_global_game_path() -> Option<PathBuf> {
    None
}
#[cfg(windows)]
pub fn discover_global_game_path() -> Option<PathBuf> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .ok()?;
    let root = PathBuf::from(key.get_value::<String, _>("SteamPath").ok()?);
    let libraries =
        fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    let pattern = regex::Regex::new(r#""path"\s+"([^"\r\n]+)""#).ok()?;
    let mut roots = vec![root];
    roots.extend(
        pattern
            .captures_iter(&libraries)
            .map(|c| PathBuf::from(c[1].replace(r"\\", r"\"))),
    );
    roots
        .into_iter()
        .map(|r| r.join("steamapps/common/ShadowverseWB"))
        .find(|p| p.join("ShadowverseWB.exe").is_file())
}

// Python's Path.resolve() omits the Windows extended-length prefix.
pub(crate) fn python_path(path: &Path) -> Result<String> {
    let s = path.to_str().context("路径不是 UTF-8")?;
    #[cfg(windows)]
    {
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(format!(r"\\{unc}"));
        }
        Ok(s.trim_start_matches(r"\\?\").to_owned())
    }
    #[cfg(not(windows))]
    Ok(s.to_owned())
}

// Resolve existing ancestors as well as missing tails containing `..`.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path)?.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => {
                out.push(s);
                match out.canonicalize() {
                    Ok(p) => out = p,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
            _ => out.push(part),
        }
    }
    Ok(out)
}
pub(crate) fn within(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        Path::new(&path.to_string_lossy().to_lowercase())
            .starts_with(root.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}
pub(crate) fn installation(persistent: &Path) -> Result<&Path> {
    persistent.ancestors().nth(2).context("游戏安装目录无效")
}
pub fn validate_profile_paths(
    base: &Path,
    server: ServerMode,
    game_path: Option<&Path>,
    backup_path: &Path,
) -> Result<()> {
    let other = ProfileSettings::load(base, server.other())?;
    let backup = resolve(backup_path)?;
    for root in std::iter::once(&other.path).chain(&other.previous) {
        let root = resolve(root)?;
        ensure!(
            !within(&backup, &root) && !within(&root, &backup),
            "双服备份目录必须独立，不能相同或互相包含"
        );
    }
    let other_game = other
        .game_path
        .as_deref()
        .and_then(|p| find_persistent(p).ok());
    if let Some(p) = &other_game {
        ensure!(
            !within(&backup, installation(p)?),
            "备份目录不能放在另一服的游戏安装目录内"
        );
    }
    if let Some(path) = game_path {
        let persistent = find_persistent(path)?;
        let root = installation(&persistent)?;
        ensure!(!within(&backup, root), "请选择游戏安装目录以外的备份路径");
        ensure!(
            other_game.as_ref() != Some(&persistent),
            "两种服务器模式不能使用同一个游戏资源目录"
        );
        ensure!(
            root.join("ShadowverseWB.exe").is_file() == (server == ServerMode::Global),
            "所选游戏目录与当前服务器模式不匹配，请先切换服务器"
        );
    }
    Ok(())
}

/// Persist the selected paths without opening or modifying the game.
pub fn save_paths(
    base: &Path,
    server: ServerMode,
    game: Option<&Path>,
    backup: &Path,
    open_game: Option<&Path>,
) -> Result<ProfileSettings> {
    ensure!(backup.is_absolute(), "请输入绝对目录路径");
    crate::backup::reject_links(backup)?;
    let backup = resolve(backup)?;
    validate_profile_paths(base, server, game, &backup)?;
    if let Some(persistent) = open_game {
        ensure!(
            !within(&backup, installation(persistent)?),
            "请选择游戏安装目录以外的位置"
        );
    }
    let mut settings = ProfileSettings::load(base, server)?;
    settings.game_path = game.map(Path::to_owned);
    let normalized = PathBuf::from(python_path(&backup)?);
    if resolve(&settings.path)? == backup {
        settings.path = normalized;
        fs::create_dir_all(&settings.path)?;
        settings.save(&profile_data_dir(base, server))?;
        return Ok(settings);
    }
    let migration = crate::backup::BackupMigration::prepare(&settings.path, &normalized)?;
    if !settings.previous.contains(&settings.path) {
        settings.previous.push(settings.path.clone());
    }
    settings.path = normalized;
    fs::create_dir_all(&settings.path)?;
    settings.save(&profile_data_dir(base, server))?;
    migration.finish();
    Ok(settings)
}
