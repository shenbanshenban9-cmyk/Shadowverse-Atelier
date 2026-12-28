use super::*;
use crate::{
    bundles::{cabs, put_asset},
    cross_server::{pack_material, rebind_material},
    pack_crypto,
    texture_io::{crypt, import_texture_image, leaf, texture, unpack},
};
use atelier_audio::pck::{self, MediaKey};
use atelier_unity::SerializedFile;
use serde::Deserialize;
use std::{collections::BTreeMap, io::Read};
use zip::ZipArchive;

type Archive = ZipArchive<fs::File>;
const LIMIT: u64 = 256 << 20;
fn entry(zip: &mut Archive, name: &str) -> Result<Vec<u8>> {
    let file = zip.by_name(name)?;
    ensure!(file.size() <= LIMIT, "单项资源过大 {name}");
    let mut bytes = vec![];
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "解压内容过大");
    Ok(bytes)
}
#[derive(Deserialize)]
struct Item {
    owner: String,
    name: String,
    kind: String,
    base: Option<String>,
    group: Option<u32>,
    image: Option<String>,
    media: Option<(u32, Option<u32>)>,
    #[serde(default)]
    shaders: BTreeMap<String, String>,
}
fn check_bundle(ctx: &AtelierContext, name: &str, raw: &[u8]) -> Result<()> {
    if name.ends_with(".pck") {
        ensure!(!pck::media_slots(raw)?.is_empty(), "语音包无效");
        return Ok(());
    }
    let bundle = unpack(ctx, name, raw)?;
    let mut found = false;
    for (_, e) in cabs(&bundle) {
        found |= !SerializedFile::parse(&e.data)?.objects().is_empty();
    }
    ensure!(found, "无效资源包 {name}");
    Ok(())
}
struct Import<'a> {
    ctx: &'a AtelierContext,
    tx: Transaction,
    owners: BTreeSet<String>,
    written: BTreeMap<String, String>,
    cross: bool,
}
impl Import<'_> {
    fn sync_foils(&mut self) -> Result<()> {
        let cards: BTreeSet<i64> = self
            .written
            .iter()
            .filter(|(name, _)| name.starts_with(TEXTURES) || name.starts_with(MATERIALS))
            .filter_map(|(_, owner)| owner.parse().ok())
            .collect();
        for card in self.ctx.cards.iter().filter(|c| cards.contains(&c.id)) {
            crate::foil::sync_card_faces(self.ctx, &mut self.tx, card)?;
        }
        Ok(())
    }
    fn record_homes(&mut self) -> Result<()> {
        for (name, owner) in &self.written {
            if let Some(n) = id(owner, "主界面-").filter(|&n| *name == home::resource(n)) {
                home::recovery::stage_with_previews(self.ctx, &mut self.tx, n, None, |key| {
                    self.written.contains_key(key)
                })?;
            }
        }
        Ok(())
    }
    fn put(&mut self, owner: &str, name: &str, bytes: Vec<u8>) -> Result<()> {
        if name == MASTER {
            self.owners.insert(owner.to_owned());
        }
        self.written.insert(name.to_owned(), owner.to_owned());
        put_asset(self.ctx, &mut self.tx, owner, name, bytes)
    }
    // One master snapshot per batch. Retain each card's own backup and journal
    // entry even when several of them share a label. Apply in manifest order.
    fn flush_titles(&mut self, titles: &mut Vec<(i64, String)>) -> Result<()> {
        let Some((last, _)) = titles.last() else {
            return Ok(());
        };
        let path = self.ctx.master_path()?;
        let current = self.tx.current(path)?;
        let changed = rename::rename_cards(&current, titles)?;
        let first_write = !self.tx.contains(path);
        let source = original_path(self.ctx, MASTER)?;
        let file = path.file_name().context("无效主表路径")?;
        for (id, _) in titles.iter() {
            let owner = id.to_string();
            if self.owners.insert(owner.clone()) {
                self.tx.add_backup(
                    self.ctx.settings.path.join(owner).join(file),
                    source.clone(),
                );
            }
        }
        self.written.insert(MASTER.to_owned(), last.to_string());
        self.tx.put(path.to_owned(), changed)?;
        if first_write {
            ensure!(
                self.tx.original(path)? == current,
                "游戏主数据已变化，请重新读取目录"
            );
        }
        titles.clear();
        Ok(())
    }
    fn plain_zip(&mut self, zip: &mut Archive, selected: &BTreeSet<String>) -> Result<()> {
        let mut entries = BTreeMap::new();
        let valid = regex::Regex::new("^[A-Z2-7]{26}$")?;
        for index in 0..zip.len() {
            let file = zip.by_index(index)?;
            if file.is_dir() {
                continue;
            }
            let path = file.name().replace('\\', "/");
            let mut parts = path.rsplit('/');
            let key = parts.next().unwrap_or_default();
            if key == "manifest.json"
                || key.to_ascii_lowercase().ends_with(".md")
                || key.to_ascii_lowercase().ends_with(".txt")
            {
                continue;
            }
            ensure!(
                valid.is_match(key) && parts.next() == Some(&key[..2]) && file.size() <= LIMIT,
                "无法识别的资源 {key}"
            );
            ensure!(
                entries
                    .insert(key.to_owned(), file.name().to_owned())
                    .is_none(),
                "重复的资源编号 {key}"
            );
        }
        ensure!(!entries.is_empty(), "ZIP 中没有游戏资源");
        let mut owners = BTreeMap::<String, Vec<&str>>::new();
        for owner in selected {
            for name in allowed(self.ctx, owner)? {
                if self
                    .ctx
                    .assets
                    .get(&name)
                    .and_then(|a| a.path.file_name()?.to_str())
                    .is_some_and(|k| entries.contains_key(k))
                {
                    owners.entry(name).or_default().push(owner);
                }
            }
        }
        let by_id: BTreeMap<_, _> = self
            .ctx
            .assets
            .iter()
            .filter_map(|(n, a)| Some((a.path.file_name()?.to_str()?, n)))
            .collect();
        for (key, path) in entries {
            let name = *by_id
                .get(key.as_str())
                .with_context(|| format!("缺少资源 {key}"))?;
            ensure!(name != MASTER, "主表需要工坊配置清单");
            let list = owners
                .get(name)
                .with_context(|| format!("资源未获授权 {name}"))?;
            let raw = entry(zip, &path)?;
            check_bundle(self.ctx, name, &raw)?;
            for owner in list {
                self.put(owner, name, raw.clone())?;
            }
        }
        Ok(())
    }
    fn sync_layers(&mut self) -> Result<()> {
        let ctx = self.ctx;
        let direct = self.written.clone();
        for (name, owner) in &direct {
            let copies = card_layers::low_materials(&ctx.assets, &ctx.deps, name);
            if copies.is_empty() {
                continue;
            }
            let high = unpack(ctx, name, &self.tx.current(&asset(ctx, name)?.path)?)?;
            let png = atelier_tex::write_png(&texture(ctx, name, &high, false)?.rgba()?)?;
            for low in copies {
                let path = &asset(ctx, &low)?.path;
                if direct.contains_key(&low) || !path.is_file() {
                    continue;
                }
                let patch = card_layers::encode_low_layer(
                    ctx,
                    &low,
                    &self.tx.current(path)?,
                    &png,
                    leaf(name),
                )?;
                self.put(owner, &low, patch)?;
            }
        }
        Ok(())
    }
    fn resource(
        &self,
        zip: &mut Archive,
        item: &Item,
        raw: Vec<u8>,
        recipe: Option<&stages::StageRecipe>,
    ) -> Result<Vec<u8>> {
        let ctx = self.ctx;
        let name = &item.name;
        ensure!(
            matches!(
                item.kind.as_str(),
                "resource" | "portable-bundle" | "cross-material"
            ),
            "无效资源项"
        );
        let old = fs::read(original_path(ctx, name)?)?;
        let changed = item.base.as_deref() != Some(digest(&old).as_str());
        if id(&item.owner, "主界面-").is_some_and(|n| home::previews::names(n).contains(name)) {
            ensure!(item.kind == "resource", "主界面预览图格式无效");
            if changed || self.cross {
                let image = item.image.as_deref().context("主界面预览图版本不符")?;
                let rgba = atelier_tex::read_png(&entry(zip, image)?)?;
                return crate::texture_io::encode_home_preview(ctx, name, &old, &rgba, None);
            }
            texture(ctx, name, &unpack(ctx, name, &raw)?, false)?.rgba()?;
            return Ok(raw);
        }
        if (changed || self.cross) && name.starts_with("Scenes/BGb") {
            if let Some(r) = recipe {
                let stage = id(&item.owner, "战场-").context("场地编号无效")?;
                return stages::rebuild_reduced_stage(
                    ctx,
                    name,
                    &old,
                    &stages::prepared(ctx, stage, r)?,
                    r,
                );
            }
        }
        match item.kind.as_str() {
            "portable-bundle" | "cross-material" => {
                let plain = rebind_material(ctx, &raw, &item.shaders)?;
                if let Some(n) = id(&item.owner, "主界面-") {
                    home::validate_home_bundle(ctx, n, &plain)?;
                }
                crypt(ctx, name, &plain)
            }
            "resource" if changed || self.cross => {
                if let Some(image) = &item.image {
                    let source = if self.cross {
                        self.tx.current(&asset(ctx, name)?.path)?
                    } else {
                        old
                    };
                    import_texture_image(ctx, name, &source, entry(zip, image)?)
                } else {
                    crypt(ctx, name, &pack_material(ctx, name, &raw)?.0)
                }
            }
            "resource" => {
                check_bundle(ctx, name, &raw)?;
                Ok(raw)
            }
            _ => bail!("无效资源项"),
        }
    }
    fn manifest(
        &mut self,
        zip: &mut Archive,
        selected: &BTreeSet<String>,
        progress: &mut Progress<'_>,
    ) -> Result<()> {
        let items: Vec<Item> = serde_json::from_slice(&entry(zip, "manifest")?)?;
        let ctx = self.ctx;
        let mut recipes = BTreeMap::new();
        let mut cache = BTreeMap::new();
        for (i, item) in items.iter().enumerate() {
            let owner = &item.owner;
            if !selected.contains(owner) {
                ensure!(
                    owner.parse::<i64>().is_ok()
                        || id(owner, "战场-").is_some()
                        || id(owner, "主界面-").is_some(),
                    "配置归属无效"
                );
                allowed(ctx, owner)?;
                continue;
            }
            let allowed_names = if let Some(names) = cache.get(owner) {
                names
            } else {
                cache.entry(owner.clone()).or_insert(allowed(ctx, owner)?)
            };
            ensure!(
                allowed_names.contains(&item.name) && asset(ctx, &item.name)?.path.is_file(),
                "当前游戏版本缺少配置资源或归属不符 {}",
                item.name
            );
            if item.kind == "recipe" {
                let stage = id(owner, "战场-").context("无效背景配置")?;
                ensure!(item.name == stages::scenes(stage)[0], "无效背景配置");
                let r: stages::StageRecipe = serde_json::from_slice(&entry(zip, &i.to_string())?)?;
                atelier_tex::read_png(&r.source()?)?;
                ensure!(recipes.insert(owner.clone(), r).is_none(), "重复的场地配置");
            }
        }
        let mut titles = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let owner = &item.owner;
            let name = &item.name;
            if !selected.contains(owner) || item.kind == "recipe" {
                continue;
            }
            progress(0.05 + 0.65 * i as f32 / items.len() as f32, owner);
            let raw = entry(zip, &i.to_string())?;
            let path = &asset(ctx, name)?.path;
            let data = if name == MASTER {
                if item.kind == "card-name" {
                    // allowed() above checks the canonical card id and ownership.
                    let id = owner.parse::<i64>().context("无效卡牌编号")?;
                    let title: String = serde_json::from_slice(&raw).context("卡名无效")?;
                    ensure!(title.chars().count() <= 60, "卡名过长");
                    titles.push((id, title));
                    continue;
                }
                self.flush_titles(&mut titles)?;
                patch(
                    ctx,
                    &self.tx.current(path)?,
                    owner,
                    &item.kind,
                    item.group,
                    &serde_json::from_slice(&raw)?,
                )?
            } else if name.ends_with(".pck") {
                ensure!(item.kind == "voice", "无效语音配置项");
                let (bank, media) = item.media.context("缺少语音槽位")?;
                let key = MediaKey { bank, media };
                ensure!(
                    pck::media_slots(&fs::read(original_path(ctx, name)?)?)?.contains_key(&key),
                    "原始语音槽位缺失"
                );
                pck::replace_media(&self.tx.current(path)?, &BTreeMap::from([(key, raw)]))?
            } else if item.kind == "home-bundle" {
                let n = id(owner, "主界面-").context("无效主界面配置")?;
                ensure!(*name == home::resource(n), "主界面画面与编号不符");
                home::validate_home_bundle(ctx, n, &raw)?;
                crypt(ctx, name, &raw)?
            } else {
                self.resource(zip, item, raw, recipes.get(owner))?
            };
            self.put(owner, name, data)?;
        }
        self.flush_titles(&mut titles)?;
        for (owner, r) in recipes {
            let stage = id(&owner, "战场-").context("无效场地")?;
            ensure!(
                self.written.contains_key(&stages::scenes(stage)[0]),
                "背景配置缺少对应场景"
            );
            // Older archives contain only a skybox and its crop recipe.
            if !self
                .written
                .contains_key(&format!("{}{stage}", stages::COVER))
            {
                stages::preview::prepare(ctx, &mut self.tx, stage, &r)?;
            }
            stages::stage_recipe(ctx, &mut self.tx, stage, r)?;
        }
        Ok(())
    }
}
/// Import exactly one locally paused owner. The game may have updated or the
/// same resource may now belong to another active mod. Do not overwrite it.
pub(super) fn resume(ctx: &mut AtelierContext, path: &Path, owner: &str) -> Result<usize> {
    resume_inner(ctx, path, owner, None)
}
// A switch stages the old card's removal and the chosen version together.
// Nothing is written to the game until every incoming item passes validation.
pub(super) fn resume_inner(
    ctx: &mut AtelierContext,
    path: &Path,
    owner: &str,
    version: Option<&Value>,
) -> Result<usize> {
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    let items: Vec<Item> = serde_json::from_slice(&entry(&mut zip, "manifest")?)?;
    ensure!(
        !items.is_empty() && items.iter().all(|r| r.owner == owner),
        "停用记录与模组不符"
    );
    let names = allowed(ctx, owner)?;
    let mut tx = Transaction::new(scratch.path());
    let mut edited = BTreeSet::new();
    if version.is_some() {
        for row in owner_records(ctx, [owner.to_owned()], None, false)? {
            let target = &asset(ctx, &row.name)?.path;
            let original = fs::read(&row.backup)?;
            let current = tx.current(target)?;
            if original == current {
                continue;
            }
            if row.name == MASTER {
                let mut data = current.clone();
                for entry in master_edits::differences(ctx, owner, &original, &current)? {
                    let kind = serde_json::to_value(entry.kind)?;
                    data = patch(
                        ctx,
                        &data,
                        owner,
                        kind.as_str().context("主表项目无效")?,
                        entry.group,
                        &entry.before,
                    )?;
                }
                if data != current {
                    edited.insert(owner.to_owned());
                    tx.put(target.clone(), data)?;
                }
            } else {
                tx.put(target.clone(), original)?;
            }
        }
    }
    for item in &items {
        ensure!(names.contains(&item.name), "无效的停用资源");
        if item.kind == "recipe" || item.name == MASTER {
            continue;
        }
        let bytes = tx.current(&asset(ctx, &item.name)?.path)?;
        let base = if item.kind == "voice" {
            let (bank, media) = item.media.context("语音槽位无效")?;
            digest(
                pck::media_slots(&bytes)?
                    .get(&MediaKey { bank, media })
                    .context("语音槽位已变化")?,
            )
        } else {
            digest(&bytes)
        };
        if item.base.as_ref() != Some(&base) && item.kind == "home-bundle" {
            if let Some(n) = id(owner, "主界面-").filter(|&n| item.name == home::resource(n)) {
                let original = home::recovery::current_original(ctx, n)?;
                if fs::read(original)? == bytes {
                    continue;
                }
            }
        }
        ensure!(
            item.base.as_ref() == Some(&base),
            "游戏资源已更新或有新的修改，已保留停用模组，未覆盖 {}",
            item.name
        );
    }
    let mut batch = Import {
        ctx,
        tx,
        owners: edited,
        written: BTreeMap::new(),
        cross: false,
    };
    batch.manifest(
        &mut zip,
        &BTreeSet::from([owner.to_owned()]),
        &mut |_, _| {},
    )?;
    batch.sync_foils()?;
    batch.record_homes()?;
    let Import { mut tx, owners, .. } = batch;
    if let Some(snapshot) = version {
        workshop_install::restore_snapshot(ctx, &mut tx, owner, &snapshot["installed"])?;
        library::capture_before(ctx, &mut tx, owner, true)?;
    }
    commit(ctx, &mut tx, owners, &mut |_, _| {})
}
fn open_archive(path: &Path, scratch: &Path) -> Result<Archive> {
    let mut file = fs::File::open(path)?;
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)?;
    if &magic != b"PK" {
        let archive = scratch.join("payload");
        pack_crypto::decrypt_pack_file(path, &archive)?;
        file = fs::File::open(archive)?;
    }
    Ok(ZipArchive::new(file)?)
}

// Stage the full original archives, including voice, field and header rows.
// Deliberately drop each transaction without committing to the game.
#[cfg(test)]
#[test]
#[ignore = "requires game assets and two external single-card archives"]
fn legacy_full_card_archives_stage_without_extending_to_other_prints() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let game = PathBuf::from(std::env::var("ATELIER_FOIL_GAME")?);
    let key = fs::read(std::env::var("ATELIER_FOIL_KEY")?)?;
    let ctx = AtelierContext::open(tmp.path().join("data"), key)?.reader(&game)?;
    for owner in ["10474120", "10874110"] {
        let path = PathBuf::from(std::env::var(format!("ATELIER_FACE_{owner}"))?);
        let mut zip = open_archive(&path, tmp.path())?;
        let mut batch = Import {
            ctx: &ctx,
            tx: Transaction::new(tmp.path()),
            owners: BTreeSet::new(),
            written: BTreeMap::new(),
            cross: false,
        };
        batch.manifest(&mut zip, &[owner.to_owned()].into(), &mut |_, _| {})?;
        batch.sync_layers()?;
        batch.sync_foils()?;
        for suffix in [0, 1, 3] {
            let name = format!("{TEXTURES}{owner}{suffix}");
            let path = &asset(&ctx, &name)?.path;
            assert_eq!(batch.tx.contains(path), suffix != 3);
            if suffix == 1 {
                let image = unpack(&ctx, &name, &batch.tx.current(path)?)?;
                assert!(texture(&ctx, &name, &image, false)?.rgba()?.width() > 0);
            }
        }
    }
    Ok(())
}

fn import_scope(mut scope: PackScope) -> PackScope {
    if !scope.homes && !scope.cards && !scope.stages {
        scope = PackScope {
            cards: true,
            homes: true,
            stages: true,
        };
    }
    scope
}

/// Local file import bypasses the web selector. Inspect exactly the selected
/// owners before showing the native confirmation, including old dat ZIPs.
pub fn conflicts(
    ctx: &AtelierContext,
    path: &Path,
    scope: PackScope,
    single: Option<i64>,
) -> Result<Vec<String>> {
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut zip = open_archive(path, scratch.path())?;
    let mut conflicts = Vec::new();
    let leaders = "atelier-leaders-v1.json";
    if zip.len() == 1 && zip.index_for_name(leaders).is_some() {
        let rows: BTreeMap<u32, Value> = serde_json::from_slice(&entry(&mut zip, leaders)?)?;
        for id in rows.keys() {
            if crate::leaders::installed(ctx, *id)?.is_some() {
                conflicts.push(format!("主战者 {id} · 立绘、表情与语音"));
            }
        }
        return Ok(conflicts);
    }
    let chosen = selected(ctx, import_scope(scope), single)?;
    let mut incoming = BTreeMap::<String, BTreeSet<&str>>::new();
    if zip.index_for_name("manifest").is_some() {
        let rows: Vec<Item> = serde_json::from_slice(&entry(&mut zip, "manifest")?)?;
        for row in rows {
            if !chosen.contains(&row.owner) {
                continue;
            }
            let tag = match row.kind.as_str() {
                "card-name" => "卡名",
                "summon-name" => "召唤物",
                "field" => "战场取景",
                "home-text" => "台词",
                _ => resource_tag(ctx, &row.owner, &row.name),
            };
            incoming.entry(row.owner).or_default().insert(tag);
        }
    } else {
        let files: BTreeSet<_> = zip
            .file_names()
            .filter_map(|n| n.rsplit(['/', '\\']).next())
            .collect();
        for owner in &chosen {
            if !ctx
                .backup_roots()
                .iter()
                .any(|root| root.join(owner).is_dir())
            {
                continue;
            }
            for name in allowed(ctx, owner)? {
                if ctx
                    .assets
                    .get(&name)
                    .and_then(|a| a.path.file_name()?.to_str())
                    .is_some_and(|n| files.contains(n))
                {
                    incoming
                        .entry(owner.clone())
                        .or_default()
                        .insert(resource_tag(ctx, owner, &name));
                }
            }
        }
    }
    // Only owners in the selected payload can collide. An unrelated broken
    // voice pack must not stop a card-only import during conflict detection.
    let local = installed_records(
        ctx,
        owner_records(ctx, incoming.keys().cloned(), None, false)?,
    )?;
    for (owner, tags) in incoming {
        let Some((_, current)) = local.get(&owner) else {
            continue;
        };
        let overlap = tags.intersection(current).copied().collect::<Vec<_>>();
        if overlap.is_empty() {
            continue;
        }
        let title = owner
            .parse::<i64>()
            .ok()
            .and_then(|id| ctx.cards.iter().find(|c| c.id == id))
            .map(|c| format!("{} ({owner})", c.name))
            .unwrap_or(owner);
        conflicts.push(format!("{title} · {}", overlap.join("、")));
    }
    Ok(conflicts)
}

pub(super) fn read(
    ctx: &mut AtelierContext,
    scope: PackScope,
    single: Option<i64>,
    path: &Path,
    cross: bool,
    progress: &mut Progress<'_>,
) -> Result<usize> {
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut zip = open_archive(path, scratch.path())?;
    let selected = selected(ctx, import_scope(scope), single)?;
    read_selected(
        ctx,
        &mut zip,
        scratch.path(),
        &selected,
        cross,
        None,
        progress,
    )
}

// The workshop already selected exact backup owners. Do not expand a selection
// through the catalogue (two cards can share the same display name).
pub(super) fn read_selected(
    ctx: &mut AtelierContext,
    zip: &mut Archive,
    scratch: &Path,
    selected: &BTreeSet<String>,
    cross: bool,
    workshop: Option<&[Value]>,
    progress: &mut Progress<'_>,
) -> Result<usize> {
    let mut batch = Import {
        ctx,
        tx: Transaction::new(scratch),
        owners: BTreeSet::new(),
        written: BTreeMap::new(),
        cross,
    };
    if zip.index_for_name("manifest").is_some() {
        batch.manifest(zip, selected, progress)?;
    } else {
        batch.plain_zip(zip, selected)?;
    }
    batch.sync_layers()?;
    batch.sync_foils()?;
    batch.record_homes()?;
    let Import {
        mut tx,
        owners,
        written,
        ..
    } = batch;
    if let Some(rows) = workshop {
        workshop_install::stage(ctx, &mut tx, rows, selected)?;
    }
    let touched: BTreeSet<_> = written.values().chain(owners.iter()).collect();
    let mut history = 0;
    for owner in touched {
        if library::capture_before(ctx, &mut tx, owner, false)? {
            history += 1;
        }
    }
    let tracked = tx.contains(&workshop_install::path(ctx));
    Ok(commit(ctx, &mut tx, owners, progress)?.saturating_sub(usize::from(tracked) + history))
}
