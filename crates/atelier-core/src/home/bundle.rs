use super::{resource, resources};
use crate::{
    bundles::*,
    texture_io::{current_rgba, load_bundle, load_original_bundle, original_rgba, TextureRef},
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::spine_events::{rebind_home_spine_json, rebind_home_spine_skel};
use atelier_unity::{
    flatten_bundle, validate_references, BundleArchive, BundleCompression, ClassId as C,
    SerializedFile, TreeValue,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub fn home_cover_png(ctx: &AtelierContext, id: u32) -> Result<Vec<u8>> {
    let [cover, _] = super::previews::names(id);
    if ctx.assets.get(&cover).is_some_and(|a| a.path.is_file()) {
        return Ok(atelier_tex::write_png(&current_rgba(ctx, &cover)?)?);
    }
    home_preview_png(ctx, id, false)
}
pub fn original_home_cover_png(ctx: &AtelierContext, id: u32) -> Result<Vec<u8>> {
    let [cover, _] = super::previews::names(id);
    if ctx.assets.get(&cover).is_some_and(|a| a.path.is_file()) {
        return Ok(atelier_tex::write_png(&original_rgba(ctx, &cover)?)?);
    }
    home_preview_png(ctx, id, true)
}

/// Use the full illustration or prefab, never the cropped catalog thumbnail.
/// For an installed replacement read the actual prefab, including portable previews.
pub fn home_preview_png(ctx: &AtelierContext, id: u32, original: bool) -> Result<Vec<u8>> {
    let name = resource(id);
    let installed =
        !original && crate::texture_io::original_path(ctx, &name)? != ctx.assets[&name].path;
    if !installed {
        let full = format!("UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_{id}");
        if ctx.assets.get(&full).is_some_and(|a| a.path.is_file()) {
            return Ok(atelier_tex::write_png(&original_rgba(ctx, &full)?)?);
        }
    }
    let mut env = if installed {
        load_bundle(ctx, &name)?
    } else {
        load_original_bundle(ctx, &name)?
    };
    embed_home_dependencies(ctx, &mut env, id)?;
    let mut candidates = vec![];
    let mut pages = BTreeSet::new();
    let mut video = false;
    for (i, e) in cabs(&env) {
        let f = SerializedFile::parse(&e.data)?;
        for pid in ids(&f, C::TEXT_ASSET) {
            let t = f.read_tree(pid)?;
            let name = t.get("m_Name")?.as_str()?;
            video |= name == "craft_video.json";
            if name == "craft_home_preview.json" {
                let v: serde_json::Value = serde_json::from_slice(t.get("m_Script")?.bytes()?)?;
                let bytes = STANDARD.decode(v["image"].as_str().context("无效主界面预览")?)?;
                ensure!(bytes.len() <= 8 << 20, "主界面预览过大");
                return Ok(atelier_tex::write_png(
                    &image::load_from_memory(&bytes)?.to_rgba8(),
                )?);
            }
            if name.ends_with(".atlas") {
                for line in t.get("m_Script")?.as_str()?.lines() {
                    if let Some(stem) = line
                        .trim()
                        .strip_suffix(".png")
                        .or_else(|| line.trim().strip_suffix(".jpg"))
                    {
                        pages.insert(stem.to_owned());
                    }
                }
            }
        }
        for pid in ids(&f, C::TEXTURE_2D) {
            let t = f.read_tree(pid)?;
            let n = t.get("m_Name")?.as_str()?.to_owned();
            let area = t
                .get("m_Width")?
                .as_i64()?
                .saturating_mul(t.get("m_Height")?.as_i64()?);
            candidates.push((n.to_ascii_lowercase().starts_with("bg_"), area, i, pid, n));
        }
    }
    // The prefab's largest texture is usually just the background layer.
    // Use the donor's composed illustration, matching the editor preview.
    let donor = if original {
        id
    } else {
        installed_home_donor(ctx, id)?.unwrap_or(id)
    };
    let composed = if video {
        format!("UI/Home/utx_pict_Illustration_{donor}")
    } else {
        format!("UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_{donor}")
    };
    if ctx.assets.get(&composed).is_some_and(|a| a.path.is_file()) {
        return Ok(atelier_tex::write_png(&original_rgba(ctx, &composed)?)?);
    }
    let (_, _, i, pid, _) = candidates
        .into_iter()
        .filter(|v| !pages.contains(&v.4))
        .max()
        .context("缺少主界面静态封面")?;
    let f = SerializedFile::parse(&env.files[i].data)?;
    Ok(atelier_tex::write_png(
        &TextureRef::read(&env, pid, f.read_tree(pid)?)?.rgba()?,
    )?)
}
pub fn embed_home_dependencies(
    ctx: &AtelierContext,
    bundle: &mut BundleArchive,
    donor: u32,
) -> Result<()> {
    embed(
        ctx,
        bundle,
        &resource(donor),
        &load_original_bundle(ctx, "shader")?,
    )
}
fn rebind(env: &mut BundleArchive, target: u32, donor: u32) -> Result<()> {
    for e in env.files.iter_mut().filter(|e| e.is_serialized()) {
        let mut file = SerializedFile::parse(&e.data)?;
        for pid in ids(&file, C::TEXT_ASSET) {
            let mut t = file.read_tree(pid)?;
            let name = t.get("m_Name")?.as_str()?;
            let raw = t.get("m_Script")?.bytes()?;
            let out = if name.ends_with(".json") {
                rebind_home_spine_json(raw, target, donor)?
            } else if name.ends_with(".skel") {
                rebind_home_spine_skel(raw, target, donor)?
            } else {
                continue;
            };
            if out != raw {
                t.get_mut("m_Script")?.set_bytes(out)?;
                file.save_tree(pid, &t)?;
            }
        }
        e.data = file.encode()?;
    }
    Ok(())
}
fn root(file: &SerializedFile, entry: &TreeValue) -> Result<bool> {
    let (fid, id) = ptr(entry.get("second")?.get("asset")?)?;
    Ok(fid == 0
        && file
            .objects()
            .get(&id)
            .is_some_and(|o| o.class_id == C::GAME_OBJECT))
}
fn retarget_root(file: &mut SerializedFile, pid: i64, target: u32) -> Result<()> {
    let name = resource(target);
    let mut t = file.read_tree(pid)?;
    t.get_mut("m_Name")?.set_str(&format!("{name}.a"))?;
    let mut roots = vec![];
    for entry in t.get("m_Container")?.array_elements()? {
        if root(file, entry)? {
            roots.push(entry.clone());
        }
    }
    ensure!(roots.len() == 1, "主界面根节点不唯一");
    let preload = t.get_mut("m_PreloadTable")?;
    let mut known = preload
        .array_elements()?
        .iter()
        .map(ptr)
        .collect::<Result<BTreeSet<_>>>()?;
    for &id in file.objects().keys() {
        if known.insert((0, id)) {
            let mut p = preload.empty_element()?;
            set_ptr(&mut p, (0, id))?;
            preload.array_elements_mut()?.push(p);
        }
    }
    let len = preload.array_elements()?.len();
    roots[0].get_mut("first")?.set_str(&name)?;
    let info = roots[0].get_mut("second")?;
    info.get_mut("preloadIndex")?.set_i64(0)?;
    info.get_mut("preloadSize")?.set_i64(len.try_into()?)?;
    *t.get_mut("m_Container")?.array_elements_mut()? = roots;
    file.save_tree(pid, &t)?;
    Ok(())
}
pub fn retarget_home_bundle(bundle: &mut BundleArchive, target: u32) -> Result<Vec<u8>> {
    ensure!(target > 0, "无效主界面编号");
    rebase(bundle, target, |f, id| retarget_root(f, id, target))
}
pub(crate) fn rebase(
    bundle: &mut BundleArchive,
    target: u32,
    root: impl Fn(&mut SerializedFile, i64) -> Result<()>,
) -> Result<Vec<u8>> {
    let mut salt = [0; 16];
    getrandom::fill(&mut salt)?;
    let salt = hex::encode(salt);
    let mut mapping = BTreeMap::new();
    for entry in &bundle.files {
        let name = &entry.name;
        if name.starts_with("CAB-") {
            let stem = name.strip_suffix(".resS").unwrap_or(name);
            let hash = hex::encode(Sha256::digest(format!("{target}:{salt}:{stem}")));
            mapping.insert(stem.to_ascii_lowercase(), format!("CAB-{}", &hash[..32]));
        }
    }
    let rename = |path: &str| {
        path.split('/')
            .map(|part| {
                let stem = part.strip_suffix(".resS").unwrap_or(part);
                match mapping.get(&stem.to_ascii_lowercase()) {
                    Some(s) => format!("{s}{}", &part[stem.len()..]),
                    None => part.to_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join("/")
    };
    let mut first = true;
    for entry in &mut bundle.files {
        if entry.is_serialized() {
            let mut f = SerializedFile::parse(&entry.data)?;
            if first {
                let roots = ids(&f, C::ASSET_BUNDLE);
                ensure!(roots.len() == 1, "主界面入口不唯一");
                root(&mut f, roots[0])?;
                first = false;
            }
            for id in ids(&f, C::TEXTURE_2D).into_iter().chain(ids(&f, C::MESH)) {
                let mut t = f.read_tree(id)?;
                if let Some(path) = t
                    .optional_mut("m_StreamData")
                    .and_then(|v| v.optional_mut("path"))
                {
                    let next = rename(path.as_str()?);
                    if !next.is_empty() {
                        path.set_str(&next)?;
                        f.save_tree(id, &t)?;
                    }
                }
            }
            f.rename_externals(rename)?;
            entry.data = f.encode()?;
        }
        entry.name = rename(&entry.name);
    }
    Ok(bundle.encode(BundleCompression::Lz4)?)
}
pub fn validate_home_bundle(ctx: &AtelierContext, target: u32, raw: &[u8]) -> Result<()> {
    let original = load_original_bundle(ctx, &resource(target))?;
    let mut allowed = BTreeSet::new();
    for (_, e) in cabs(&original) {
        for ext in SerializedFile::parse(&e.data)?.externals() {
            allowed.insert(ext.path.to_ascii_lowercase());
        }
    }
    let env = BundleArchive::parse(raw)?;
    let mut roots = 0;
    let mut textures = BTreeSet::new();
    let mut pages = BTreeSet::new();
    let video = regex::Regex::new(r"^craft_video_[0-9]+\.png$")?;
    for (_, e) in cabs(&env) {
        let file = SerializedFile::parse(&e.data)?;
        for ext in file.externals() {
            ensure!(
                builtin(&ext.path)
                    || allowed.contains(&ext.path.to_ascii_lowercase())
                    || cab_id(&env, &ext.path).is_some(),
                "主界面公共依赖不兼容 {}",
                ext.path
            );
        }
        for pid in ids(&file, C::ASSET_BUNDLE) {
            let t = file.read_tree(pid)?;
            for p in t.get("m_Container")?.array_elements()? {
                if p.get("first")?.as_str()? == resource(target) && root(&file, p)? {
                    roots += 1;
                }
            }
        }
        for pid in ids(&file, C::TEXTURE_2D) {
            textures.insert(file.read_tree(pid)?.get("m_Name")?.as_str()?.to_owned());
        }
        for pid in ids(&file, C::TEXT_ASSET) {
            let t = file.read_tree(pid)?;
            if t.get("m_Name")?.as_str()?.ends_with(".atlas") {
                for line in t
                    .get("m_Script")?
                    .as_str()?
                    .lines()
                    .map(str::trim)
                    .filter(|s| video.is_match(s))
                {
                    pages.insert(line.trim_end_matches(".png").to_owned());
                }
            }
        }
    }
    ensure!(roots == 1, "主界面入口或根 GameObject 校验失败");
    ensure!(pages.is_subset(&textures), "视频图集页与纹理资源不一致");
    validate_references(&env, Some(&load_original_bundle(ctx, "shader")?))?;
    Ok(())
}
pub fn build_home_replacement(ctx: &AtelierContext, target: u32, donor: u32) -> Result<Vec<u8>> {
    let mut env = load_original_bundle(ctx, &resource(donor))?;
    embed_home_dependencies(ctx, &mut env, donor)?;
    flatten_bundle(&mut env)?;
    if !resources(ctx, target).is_empty() && !resources(ctx, donor).is_empty() {
        rebind(&mut env, target, donor)?;
    }
    let plain = retarget_home_bundle(&mut env, target)?;
    validate_home_bundle(ctx, target, &plain)?;
    Ok(plain)
}

/// Read the portable preview descriptor or the single installed prefab root.
pub fn installed_home_donor(ctx: &AtelierContext, id: u32) -> Result<Option<u32>> {
    if let Some(source) = super::saved_home_source(ctx, id)? {
        return Ok(Some(source));
    }
    let env = load_bundle(ctx, &resource(id))?;
    Ok(preview_source(&env, id)?.0)
}

/// Resolve from the staged prefab, not an unrelated previous installation.
pub(super) fn preview_source(
    env: &BundleArchive,
    id: u32,
) -> Result<(Option<u32>, Option<String>)> {
    let mut roots = BTreeSet::new();
    for (_, entry) in cabs(env) {
        let file = SerializedFile::parse(&entry.data)?;
        for pid in ids(&file, C::TEXT_ASSET) {
            let value = file.read_tree(pid)?;
            if value.get("m_Name")?.as_str()? == "craft_home_preview.json" {
                let info: serde_json::Value =
                    serde_json::from_slice(value.get("m_Script")?.bytes()?)?;
                let source = info["source"]
                    .as_u64()
                    .and_then(|x| u32::try_from(x).ok())
                    .filter(|&x| x != id && x > 0);
                return Ok((source, info["image"].as_str().map(str::to_owned)));
            }
        }
        for pid in ids(&file, C::ASSET_BUNDLE) {
            let value = file.read_tree(pid)?;
            for entry in value.get("m_Container")?.array_elements()? {
                if root(&file, entry)? {
                    let (_, target) = ptr(entry.get("second")?.get("asset")?)?;
                    let object = file.read_tree(target)?;
                    if let Some(source) = object
                        .get("m_Name")?
                        .as_str()?
                        .strip_prefix("hi_")
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        roots.insert(source);
                    }
                }
            }
        }
    }
    let donor = if roots.len() == 1 {
        roots.into_iter().next().filter(|&x| x != id)
    } else {
        None
    };
    Ok((donor, None))
}
