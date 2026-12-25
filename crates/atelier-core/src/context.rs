//! State belongs to a single client. Opening a context only reads configuration.
use crate::{
    backup::{prior_backup, BackupMigration},
    diagnostics::DiagnosticStore,
    master_edits::{self, MasterRecoveryReport},
    profiles::{self, ProfileSettings, ServerMode},
    transaction::atomic_write,
    Result,
};
use anyhow::{ensure, Context};
use atelier_master::{
    catalog::{load_catalog, CardEntry},
    index::{find_persistent, open_index, Asset},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub const MASTER: &str = "Master/mastermemory.bytes";
pub struct AtelierContext {
    pub base_data: PathBuf,
    pub server: ServerMode,
    pub data_dir: PathBuf,
    pub settings: ProfileSettings,
    pub base_key: Vec<u8>,
    pub persistent: Option<PathBuf>,
    pub assets: BTreeMap<String, Asset>,
    pub deps: BTreeMap<String, Vec<String>>,
    pub cards: Vec<CardEntry>,
    pub style_faces: crate::cards::StyleFaces,
    pub premium_art: BTreeMap<String, String>,
    pub has_variants: std::collections::BTreeSet<i64>,
    pub(crate) voice_resources: BTreeMap<i64, crate::cards::VoiceResource>,
    pub(crate) card_resources: BTreeMap<i64, i64>,
    pub cache_dir: PathBuf,
    pub diagnostics: DiagnosticStore,
    pub master_recovery: MasterRecoveryReport,
    pub prompt_recovery: bool,
    pub operation_lock: Arc<Mutex<()>>,
}
impl AtelierContext {
    pub fn open(base_data: PathBuf, base_key: Vec<u8>) -> Result<Self> {
        let server = profiles::active_server(&base_data);
        let settings = ProfileSettings::load(&base_data, server)?;
        let diagnostics = DiagnosticStore::new(&profiles::profile_data_dir(&base_data, server))?;
        Ok(Self::profile(
            base_data,
            base_key,
            server,
            settings,
            Arc::default(),
            diagnostics,
        ))
    }
    fn profile(
        base_data: PathBuf,
        base_key: Vec<u8>,
        server: ServerMode,
        settings: ProfileSettings,
        operation_lock: Arc<Mutex<()>>,
        diagnostics: DiagnosticStore,
    ) -> Self {
        let data_dir = profiles::profile_data_dir(&base_data, server);
        diagnostics.register_path(&base_data);
        for path in settings
            .backup_roots(&base_data, server)
            .iter()
            .chain(settings.game_path.iter())
        {
            diagnostics.register_path(path);
        }
        Self {
            base_data,
            base_key,
            server,
            settings,
            cache_dir: data_dir.join("cache/empty"),
            data_dir,
            diagnostics,
            operation_lock,
            persistent: None,
            assets: BTreeMap::new(),
            deps: BTreeMap::new(),
            cards: vec![],
            style_faces: BTreeMap::new(),
            premium_art: BTreeMap::new(),
            has_variants: Default::default(),
            voice_resources: BTreeMap::new(),
            card_resources: BTreeMap::new(),
            master_recovery: MasterRecoveryReport::default(),
            prompt_recovery: false,
        }
    }
    pub fn backup_roots(&self) -> Vec<PathBuf> {
        self.settings.backup_roots(&self.base_data, self.server)
    }
    pub fn master_path(&self) -> Result<&Path> {
        self.assets
            .get(MASTER)
            .map(|a| a.path.as_path())
            .context("当前游戏缺少主数据")
    }
    pub fn environment(&self) -> Value {
        let master_sha = self
            .master_path()
            .ok()
            .and_then(|path| crate::transaction::fingerprint(path).ok())
            .map(hex::encode);
        let game = json!({
            "server": self.server, "loaded": self.persistent.is_some(),
            "cards": self.cards.len(), "master_sha256": master_sha
        });
        self.diagnostics.environment(&json!(self.settings), &game)
    }
    // Build a replacement first so a failed load cannot mix clients in memory.
    fn connected(
        &self,
        server: ServerMode,
        settings: ProfileSettings,
        game_path: Option<&Path>,
    ) -> Result<Self> {
        profiles::validate_profile_paths(&self.base_data, server, game_path, &settings.path)?;
        let mut next = Self::profile(
            self.base_data.clone(),
            self.base_key.clone(),
            server,
            settings,
            self.operation_lock.clone(),
            self.diagnostics
                .for_directory(&profiles::profile_data_dir(&self.base_data, server)),
        );
        next.prompt_recovery = self.prompt_recovery;
        if let Some(game) = game_path {
            let persistent = find_persistent(game)?;
            let cache = next.data_dir.join("cache");
            let index = open_index(&persistent, &cache)?;
            next.assets = index.assets;
            next.deps = index.material_deps;
            let raw = fs::read(next.master_path()?)?;
            next.cards = load_catalog(&raw)?;
            crate::cards::configure(&mut next, &raw)?;
            next.cache_dir = cache.join(master_edits::persistent_key(&persistent)?);
            next.diagnostics.register_path(game);
            next.diagnostics.register_path(&persistent);
            next.diagnostics
                .register_path(Path::new(&profiles::python_path(&persistent)?));
            next.persistent = Some(persistent);
        }
        Ok(next)
    }
    fn recover(&mut self) -> Result<()> {
        if self.persistent.is_none() {
            return Ok(());
        }
        if self.prompt_recovery {
            let master = master_edits::inspect_update(self)?;
            let home_ids = crate::home::recovery::pending(self)?;
            if master.is_some() || !home_ids.is_empty() {
                self.master_recovery = master.unwrap_or_default();
                self.master_recovery.home_ids = home_ids;
                return Ok(());
            }
        }
        self.master_recovery = master_edits::synchronize(self, false)?;
        self.refresh_master_cache()
    }
    pub fn refresh_master_cache(&self) -> Result<()> {
        let master = self.master_path()?;
        let name = master
            .file_name()
            .and_then(|s| s.to_str())
            .context("主数据文件名无效")?;
        let source =
            master_edits::baseline_path(self)?.or_else(|| prior_backup(&self.backup_roots(), name));
        let raw = fs::read(source.as_deref().unwrap_or(master))?;
        let cache = self.cache_dir.join("master-original.bytes");
        if fs::read(&cache).ok().as_ref() != Some(&raw) {
            atomic_write(&cache, &raw)?;
        }
        Ok(())
    }
    /// Attach a reader without applying recovery or committing settings.
    pub fn reader(&self, game: &Path) -> Result<Self> {
        self.connected(self.server, self.settings.clone(), Some(game))
    }

    pub fn connect_game(&mut self, game_path: Option<&Path>) -> Result<()> {
        let lock = self.operation_lock.clone();
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.connected(self.server, self.settings.clone(), game_path)?;
        next.recover()?;
        *self = next;
        Ok(())
    }
    pub fn switch_server(&mut self, server: ServerMode, persist: bool) -> Result<()> {
        let lock = self.operation_lock.clone();
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let settings = ProfileSettings::load(&self.base_data, server)?;
        let path = settings.game_path.clone();
        let mut next = self.connected(server, settings, path.as_deref())?;
        next.recover()?;
        if persist {
            profiles::save_active_server(&self.base_data, server)?;
        }
        *self = next;
        Ok(())
    }
    pub fn update_settings(
        &mut self,
        game_path: Option<&Path>,
        new_backup_path: &Path,
    ) -> Result<()> {
        let lock = self.operation_lock.clone();
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(new_backup_path.is_absolute(), "请输入绝对目录路径");
        crate::backup::reject_links(new_backup_path)?;
        let resolved = profiles::resolve(new_backup_path)?;
        if let Some(p) = &self.persistent {
            ensure!(
                !profiles::within(&resolved, profiles::installation(p)?),
                "请选择游戏安装目录以外的位置"
            );
        }
        let mut settings = self.settings.clone();
        if !settings.previous.contains(&settings.path) {
            settings.previous.push(settings.path.clone());
        }
        settings.path = PathBuf::from(profiles::python_path(&resolved)?);
        settings.game_path = game_path.map(Path::to_owned);
        let mut next = self.connected(self.server, settings, game_path)?;
        let migration = BackupMigration::prepare(&self.settings.path, &next.settings.path)?;
        fs::create_dir_all(&next.settings.path)?;
        next.recover()?;
        next.settings.save(&self.data_dir)?;
        migration.finish();
        *self = next;
        Ok(())
    }
}
