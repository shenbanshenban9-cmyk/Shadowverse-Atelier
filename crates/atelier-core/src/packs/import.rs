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
    fn record_homes(&mut self) -> Result<()> {
        for (name, owner) in &self.written {
            if let Some(n) = id(owner, "主界面-").filter(|&n| *name == home::resource(n)) {
                home::recovery::stage(self.ctx, &mut self.tx, n, None)?;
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
                home::validate_home_bundle(ctx, n, &raw)?;
                crypt(ctx, name, &raw)?
            } else {
                self.resource(zip, item, raw, recipes.get(owner))?
            };
            self.put(owner, name, data)?;
        }
        for (owner, r) in recipes {
            let stage = id(&owner, "战场-").context("无效场地")?;
            ensure!(
                self.written.contains_key(&stages::scenes(stage)[0]),
                "背景配置缺少对应场景"
            );
            stages::stage_recipe(ctx, &mut self.tx, stage, r)?;
        }
        Ok(())
    }
}
/// Import exactly one locally paused owner. The game may have updated or the
/// same resource may now belong to another active mod. Do not overwrite it.
pub(super) fn resume(ctx: &mut AtelierContext, path: &Path, owner: &str) -> Result<usize> {
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    let items: Vec<Item> = serde_json::from_slice(&entry(&mut zip, "manifest")?)?;
    ensure!(
        !items.is_empty() && items.iter().all(|r| r.owner == owner),
        "停用记录与模组不符"
    );
    let names = allowed(ctx, owner)?;
    for item in &items {
        ensure!(names.contains(&item.name), "无效的停用资源");
        if item.kind == "recipe" || item.name == MASTER {
            continue;
        }
        let bytes = fs::read(&asset(ctx, &item.name)?.path)?;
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
        tx: Transaction::new(scratch.path()),
        owners: BTreeSet::new(),
        written: BTreeMap::new(),
        cross: false,
    };
    batch.manifest(
        &mut zip,
        &BTreeSet::from([owner.to_owned()]),
        &mut |_, _| {},
    )?;
    batch.record_homes()?;
    let Import { mut tx, owners, .. } = batch;
    commit(ctx, &mut tx, owners, &mut |_, _| {})
}
pub(super) fn read(
    ctx: &mut AtelierContext,
    mut scope: PackScope,
    single: Option<i64>,
    path: &Path,
    cross: bool,
    progress: &mut Progress<'_>,
) -> Result<usize> {
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut file = fs::File::open(path)?;
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)?;
    if &magic != b"PK" {
        let archive = scratch.path().join("payload");
        pack_crypto::decrypt_pack_file(path, &archive)?;
        file = fs::File::open(archive)?;
    }
    let mut zip = ZipArchive::new(file)?;
    if !scope.homes && !scope.cards && !scope.stages {
        scope = PackScope {
            cards: true,
            homes: true,
            stages: true,
        };
    }
    let selected = selected(ctx, scope, single)?;
    let mut batch = Import {
        ctx,
        tx: Transaction::new(scratch.path()),
        owners: BTreeSet::new(),
        written: BTreeMap::new(),
        cross,
    };
    if zip.index_for_name("manifest").is_some() {
        batch.manifest(&mut zip, &selected, progress)?;
    } else {
        batch.plain_zip(&mut zip, &selected)?;
    }
    batch.sync_layers()?;
    batch.record_homes()?;
    let Import { mut tx, owners, .. } = batch;
    commit(ctx, &mut tx, owners, progress)
}
