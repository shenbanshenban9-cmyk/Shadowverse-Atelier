//! Portable Unity bundles and transfers to the other configured installation.
use crate::{
    bundles::*,
    context::MASTER,
    home, master_edits, packs,
    profiles::ServerMode,
    stages,
    texture_io::{asset, crypt, leaf, load_bundle, load_original_bundle, original_path, unpack},
    transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::pck;
use atelier_unity::{
    collect_pptrs, flatten_bundle, validate_references, visit_pptrs_mut, BundleArchive,
    BundleCompression, ClassId, SerializedFile,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

type Shaders = BTreeMap<String, String>;
/// Follow only the shared shader graph reachable from this payload. Local shader
/// dependencies are scoped by CAB, even if PathIDs collide across libraries.
fn embed_shaders(env: &mut BundleArchive, mut library: BundleArchive) -> Result<()> {
    let mut queue = vec![];
    for (_, e) in cabs(env) {
        let file = SerializedFile::parse(&e.data)?;
        for &id in file.objects().keys() {
            for (fid, pid) in collect_pptrs(&file.read_tree(id)?)? {
                if fid != 0 && pid != 0 {
                    if let Some(i) = cab_id(&library, external(&file, fid)?) {
                        queue.push((i, pid));
                    }
                }
            }
        }
    }
    let mut reachable = BTreeMap::<usize, BTreeSet<i64>>::new();
    let mut files = BTreeMap::new();
    while let Some((i, id)) = queue.pop() {
        if !reachable.entry(i).or_default().insert(id) {
            continue;
        }
        if let std::collections::btree_map::Entry::Vacant(v) = files.entry(i) {
            v.insert(SerializedFile::parse(&library.files[i].data)?);
        }
        let file = &files[&i];
        ensure!(
            file.objects()
                .get(&id)
                .is_some_and(|o| o.class_id == ClassId::SHADER),
            "来源公共着色器缺失或类型不符"
        );
        for (fid, pid) in collect_pptrs(&file.read_tree(id)?)? {
            if pid != 0 {
                queue.push((resolve(&library, i, file, fid)?, pid));
            }
        }
    }
    for (i, mut file) in files {
        file.retain_objects(|id| reachable[&i].contains(&id));
        library.files[i].data = file.encode()?;
    }
    env.files.extend(
        library
            .files
            .into_iter()
            .enumerate()
            .filter_map(|(i, e)| reachable.contains_key(&i).then_some(e)),
    );
    Ok(())
}
pub fn pack_material(
    ctx: &AtelierContext,
    name: &str,
    encrypted: &[u8],
) -> Result<(Vec<u8>, Shaders)> {
    let mut env = unpack(ctx, name, encrypted)?;
    let shader = load_original_bundle(ctx, "shader")?;
    embed(ctx, &mut env, name, &shader)?;
    embed_shaders(&mut env, shader)?;
    flatten_bundle(&mut env)?;
    ensure!(cabs(&env).count() == 1, "无法扁平化资源");
    validate_references(&env, None)?;
    Ok((env.encode(BundleCompression::Lz4)?, BTreeMap::new()))
}
pub fn rebind_material(
    ctx: &AtelierContext,
    plain: &[u8],
    source_shaders: &Shaders,
) -> Result<Vec<u8>> {
    let mut env = BundleArchive::parse(plain)?;
    let library = load_original_bundle(ctx, "shader")?;
    ensure!(cabs(&env).next().is_some(), "缺少资源 CAB");
    if source_shaders.is_empty() {
        validate_references(&env, Some(&library))?;
        return Ok(plain.to_vec());
    }
    let choices = shader_names(&library)?;
    let source_shaders: BTreeMap<_, _> = source_shaders
        .iter()
        .map(|(key, label)| (key.to_ascii_lowercase(), label))
        .collect();
    for e in env.files.iter_mut().filter(|e| e.is_serialized()) {
        let mut file = SerializedFile::parse(&e.data)?;
        for id in file.objects().keys().copied().collect::<Vec<_>>() {
            let mut t = file.read_tree(id)?;
            let mut map = BTreeMap::new();
            for (fid, pid) in collect_pptrs(&t)? {
                if fid == 0 || pid == 0 {
                    continue;
                }
                let key = format!("{}:{pid}", leaf(external(&file, fid)?).to_ascii_lowercase());
                if let Some(&label) = source_shaders.get(&key) {
                    let matches = choices
                        .get(label)
                        .filter(|v| v.len() == 1)
                        .with_context(|| format!("目标服着色器缺失或不唯一 {label}"))?;
                    let (cab, p) = &matches[0];
                    map.insert((fid, pid), (ensure_external(&mut file, cab)?, *p));
                }
            }
            if !map.is_empty() {
                visit_pptrs_mut(&mut t, |a, b| {
                    Ok(map.get(&(a, b)).copied().unwrap_or((a, b)))
                })?;
                file.save_tree(id, &t)?;
            }
        }
        e.data = file.encode()?;
    }
    let out = env.encode(BundleCompression::Lz4)?;
    validate_references(&BundleArchive::parse(&out)?, Some(&library))?;
    Ok(out)
}
#[derive(Debug, Clone, Copy)]
pub enum CrossServerKind {
    Card(i64),
    Stage(u32),
    Home(u32),
}
fn stage(source: &AtelierContext, dest: &AtelierContext, id: u32) -> Result<usize> {
    let names = stages::scenes(id);
    let current = fs::read(&asset(source, &names[0])?.path)?;
    if let Some(recipe) = stages::current_recipe(source, id, &current)? {
        return stages::apply_stage_backdrop(dest, id, &[], &recipe);
    }
    let scratch = tempfile::tempdir_in(&dest.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    for name in names {
        if !source.assets.contains_key(&name) && name.contains("FullBake") {
            continue;
        }
        let (plain, shaders) =
            pack_material(source, &name, &fs::read(&asset(source, &name)?.path)?)?;
        put_asset(
            dest,
            &mut tx,
            &format!("战场-{id}"),
            &name,
            crypt(dest, &name, &rebind_material(dest, &plain, &shaders)?)?,
        )?;
    }
    stages::clear_recipes(dest, &mut tx, id)?;
    tx.commit_game(dest, |_| {})
}
fn home_payload(ctx: &AtelierContext, id: u32) -> Result<(Vec<u8>, Shaders)> {
    let name = home::resource(id);
    let mut env = load_bundle(ctx, &name)?;
    let mut donor = id;
    let mut template = None;
    for (i, e) in cabs(&env) {
        let f = SerializedFile::parse(&e.data)?;
        for pid in ids(&f, ClassId::GAME_OBJECT) {
            if let Some(n) = f
                .read_tree(pid)?
                .get("m_Name")?
                .as_str()?
                .strip_prefix("hi_")
                .and_then(|s| s.parse().ok())
            {
                donor = n;
            }
        }
        for pid in ids(&f, ClassId::TEXT_ASSET) {
            let t = f.read_tree(pid)?;
            if t.get("m_Name")?.as_str()? == "craft_home_preview.json" {
                return pack_material(ctx, &name, &fs::read(&asset(ctx, &name)?.path)?);
            }
            template = Some((i, pid));
        }
    }
    if let Some((i, pid)) = template {
        let donor = home::saved_home_source(ctx, id)?.unwrap_or(donor);
        let full =
            format!("UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_{donor}");
        let image = if ctx.assets.get(&full).is_some_and(|a| a.path.is_file()) {
            atelier_tex::write_png(&crate::texture_io::original_rgba(ctx, &full)?)?
        } else {
            // An existing replacement may point at art the catalogue does not index.
            // Extract the poster from the installed prefab in that case.
            home::home_preview_png(ctx, id, false)
                .with_context(|| format!("读取主界面 {id} 当前预览（来源 {donor}）"))?
        };
        ensure!(image.len() <= 8 << 20, "主界面预览数据过大");
        let mut f = SerializedFile::parse(&env.files[i].data)?;
        let mut text = f.read_tree(pid)?;
        text.get_mut("m_Name")?.set_str("craft_home_preview.json")?;
        text.get_mut("m_Script")?.set_bytes(serde_json::to_vec(
            &serde_json::json!({"source":donor,"image":STANDARD.encode(image)}),
        )?)?;
        f.clone_object(pid, atelier_unity::write_tree(&text)?)?;
        env.files[i].data = f.encode()?;
    }
    pack_material(
        ctx,
        &name,
        &crypt(ctx, &name, &env.encode(BundleCompression::Lz4)?)?,
    )
}
fn transfer_home(source: &AtelierContext, dest: &AtelierContext, id: u32) -> Result<usize> {
    let owner = format!("主界面-{id}");
    let name = home::resource(id);
    let (plain, shaders) = home_payload(source, id).context("读取来源主界面")?;
    let mut env = BundleArchive::parse(
        &rebind_material(dest, &plain, &shaders).context("匹配目标服着色器")?,
    )?;
    // The embedded preview and reachable shader objects also need preload entries.
    let payload = home::retarget_home_bundle(&mut env, id)?;
    home::validate_home_bundle(dest, id, &payload).context("验证目标服主界面")?;
    let scratch = tempfile::tempdir_in(&dest.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    put_asset(dest, &mut tx, &owner, &name, crypt(dest, &name, &payload)?)?;
    for (language, sound) in home::resources(dest, id) {
        let path = &asset(dest, &sound)?.path;
        // The catalogue can list optional languages whose packs are not downloaded.
        if !path.is_file() {
            continue;
        }
        let original = original_path(dest, &sound)?;
        let base = fs::read(&original).with_context(|| format!("读取目标语音 {language}"))?;
        if let Some(asset) = source
            .assets
            .get(&sound)
            .filter(|asset| asset.path.is_file())
        {
            let source_bytes = fs::read(&asset.path)?;
            let mut clips = home::event_slots(&source_bytes, id)?;
            let mut changes = BTreeMap::new();
            for (event, (key, _)) in home::event_slots(&base, id)? {
                if let Some((_, clip)) = clips.remove(&event) {
                    changes.insert(key, clip);
                }
            }
            if !changes.is_empty() {
                let audio = pck::replace_media(&base, &changes)
                    .with_context(|| format!("转换主界面语音 {language}"))?;
                put_asset(dest, &mut tx, &owner, &sound, audio)?;
                continue;
            }
        }
        if original != *path {
            put_asset(dest, &mut tx, &owner, &sound, base)?;
        }
    }
    let mut lines = home::home_text_values(&fs::read(source.master_path()?)?, id)?;
    let current = fs::read(dest.master_path()?)?;
    let mut labels = home::home_text_values(&current, id)?;
    for (k, v) in &mut labels {
        *v = lines.remove(k).unwrap_or_default();
    }
    put_asset(
        dest,
        &mut tx,
        &owner,
        MASTER,
        home::apply_home_text(&current, id, &labels)?,
    )?;
    home::recovery::stage(dest, &mut tx, id, None)?;
    master_edits::stage_edits(dest, &mut tx, &BTreeSet::from([owner]))?;
    tx.commit(|_| {})
}
/// A separate, non-persisted profile keeps the caller's connection intact even
/// if the other game disappears during import or the transfer fails midway.
pub fn cross_server_transfer(ctx: &AtelierContext, kind: CrossServerKind) -> Result<usize> {
    transfer(ctx, kind, None)
}

/// Include editor changes in the portable archive without committing the source transaction.
pub fn transfer_card_edits(
    ctx: &AtelierContext,
    id: i64,
    edits: crate::cards::CardApplyRequest,
) -> Result<usize> {
    transfer(ctx, CrossServerKind::Card(id), Some(edits))
}

fn transfer(
    ctx: &AtelierContext,
    kind: CrossServerKind,
    edits: Option<crate::cards::CardApplyRequest>,
) -> Result<usize> {
    let _guard = ctx.operation_lock.lock().unwrap_or_else(|e| e.into_inner());
    let server = match ctx.server {
        ServerMode::Cn => ServerMode::Global,
        ServerMode::Global => ServerMode::Cn,
    };
    let mut dest = AtelierContext::open(ctx.base_data.clone(), ctx.base_key.clone())?;
    dest.switch_server(server, false)?;
    ensure!(
        dest.persistent.is_some() && ctx.persistent.is_some() && dest.persistent != ctx.persistent,
        "请先配置双服游戏路径"
    );
    match kind {
        CrossServerKind::Stage(id) => stage(ctx, &dest, id),
        CrossServerKind::Home(id) => transfer_home(ctx, &dest, id),
        CrossServerKind::Card(id) => {
            let scratch = tempfile::tempdir_in(&ctx.base_data)?;
            let archive = scratch.path().join("changes.zip");
            let mut tx = Transaction::new(scratch.path());
            if let Some(request) = edits {
                tx = crate::cards::stage_card_edits(ctx, id, request, tx)?.0;
            }
            packs::export_card(ctx, id, &archive, &tx)?;
            packs::import_cross(&mut dest, &archive)
        }
    }
}
