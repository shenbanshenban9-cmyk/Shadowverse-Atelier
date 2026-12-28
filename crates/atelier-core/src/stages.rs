//! Battle field catalog, portable crop recipes and atomic scene replacement.
pub(crate) mod preview;
mod scene;
use crate::{
    bundles::{cabs, ids, put_asset},
    texture_io::{asset, load_bundle, original_path, original_rgba},
    transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_master::index::Asset;
use atelier_tex::{crop_lanczos3, read_png, write_png};
use atelier_unity::{ClassId, SerializedFile};
use base64::{engine::general_purpose::STANDARD, Engine};
pub use preview::StagePreview;
pub use scene::{camera_basis, rebuild_reduced_stage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};
pub(crate) const COVER: &str = "UI/BattleStage/utx_pict_stage_";
const PNG: &str = "data:image/png;base64,";
pub fn discover_stage_ids(assets: &BTreeMap<String, Asset>) -> Vec<u32> {
    assets
        .keys()
        .filter_map(|s| s.strip_prefix(COVER))
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|s| s.parse().ok())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
pub(crate) fn scenes(stage: u32) -> [String; 2] {
    [
        format!("Scenes/BGb{stage:05}_Reduction"),
        format!("Scenes/BGb{stage:05}_FullBake_Reduction"),
    ]
}
pub(crate) fn resources(stage: u32) -> [String; 6] {
    let [a, b] = scenes(stage);
    [
        format!("Battle/Textures/FieldLow/Field{stage:02}"),
        format!("Battle/Textures/FieldSuperLow/Field{stage:02}"),
        format!("Assets/_Wizard2Resources/3d/Env/Battle/BGb{stage:05}"),
        a,
        b,
        format!("{COVER}{stage}"),
    ]
}
#[derive(Clone, Copy, Debug, Default)]
pub struct StageStatus {
    pub id: u32,
    pub has_backup: bool,
    pub modified: bool,
}

// Backups survive a restore. Compare their contents before showing a modified badge.
pub fn stage_status(ctx: &AtelierContext, id: u32) -> Result<StageStatus> {
    let mut status = StageStatus {
        id,
        ..Default::default()
    };
    for asset in resources(id).iter().filter_map(|key| ctx.assets.get(key)) {
        if let Some(path) = crate::backup::owner_backup(ctx, &format!("战场-{id}"), &asset.path) {
            status.has_backup = true;
            if !asset.path.is_file()
                || crate::transaction::fingerprint(&path)?
                    != crate::transaction::fingerprint(&asset.path)?
            {
                status.modified = true;
                break;
            }
        }
    }
    Ok(status)
}

pub fn requires_post_fix(stage: u32) -> bool {
    matches!(stage, 4 | 5 | 101 | 108)
}

pub fn stage_cover_png(ctx: &AtelierContext, stage: u32) -> Result<Vec<u8>> {
    Ok(write_png(&crate::texture_io::current_rgba(
        ctx,
        &format!("{COVER}{stage}"),
    )?)?)
}
pub fn stage_layers(
    ctx: &AtelierContext,
    stage: u32,
    include_scene: bool,
) -> Result<Vec<(String, String)>> {
    ensure!(discover_stage_ids(&ctx.assets).contains(&stage), "未知场地");
    let [low, superlow, env, ..] = resources(stage);
    let mut layers = vec![
        (low, format!("Field{stage:02}")),
        (superlow, format!("Field{stage:02}")),
    ];
    if include_scene && ctx.assets.contains_key(&env) {
        let bundle = load_bundle(ctx, &env)?;
        for (_, e) in cabs(&bundle) {
            let file = SerializedFile::parse(&e.data)?;
            for id in ids(&file, ClassId::TEXTURE_2D) {
                let tree = file.read_tree(id)?;
                let name = tree.get("m_Name")?.as_str()?;
                if !["_nrm", "_normal", "_mask"]
                    .iter()
                    .any(|s| name.to_ascii_lowercase().ends_with(s))
                {
                    layers.push((env.clone(), name.to_owned()));
                }
            }
        }
    }
    Ok(layers)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StageRecipe {
    pub src: String,
    pub zoom: f64,
    pub x: f64,
    pub y: f64,
    pub white: f64,
    pub post_exposure: f32,
    pub neutral_post: bool,
    pub compatibility: bool,
    pub compatibility_size: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<StagePreview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stamp: Option<String>,
    #[serde(skip)]
    pub max_face_size: Option<u32>,
}
impl Default for StageRecipe {
    fn default() -> Self {
        Self {
            src: String::new(),
            zoom: 1.,
            x: 0.5,
            y: 0.5,
            white: 0.,
            post_exposure: 0.,
            neutral_post: false,
            compatibility: false,
            compatibility_size: 1024,
            preview: None,
            scene_hash: None,
            stamp: None,
            max_face_size: None,
        }
    }
}
impl StageRecipe {
    pub fn check(&self) -> Result<()> {
        ensure!(
            (1.0..=5.).contains(&self.zoom)
                && (0.0..=1.).contains(&self.x)
                && (0.0..=1.).contains(&self.y),
            "无效构图"
        );
        ensure!((0.0..=100.).contains(&self.white), "无效白化程度");
        if let Some(preview) = &self.preview {
            preview.check()?;
        }
        ensure!(
            self.post_exposure.is_finite() && matches!(self.compatibility_size, 1024 | 2048),
            "曝光无效或兼容模式分辨率不是 1024/2048"
        );
        Ok(())
    }
    pub(crate) fn source(&self) -> Result<Vec<u8>> {
        self.check()?;
        Ok(STANDARD.decode(self.src.strip_prefix(PNG).context("背景预览格式错误")?)?)
    }
}
pub fn crop_stage_source(recipe: &StageRecipe, aspect: f64) -> Result<Vec<u8>> {
    Ok(write_png(&crop_image(recipe, aspect, None)?)?)
}

fn crop_image(
    recipe: &StageRecipe,
    aspect: f64,
    preview_size: Option<(u32, u32)>,
) -> Result<atelier_tex::RgbaImage> {
    ensure!(aspect.is_finite() && aspect > 0., "无效宽高比");
    let mut src = read_png(&recipe.source()?)?;
    for p in src.pixels_mut() {
        p[3] = 255;
    }
    let (w, h) = (src.width() as f64, src.height() as f64);
    let (x, y, zoom) = preview_size
        .and(recipe.preview.as_ref())
        .map(|p| (p.x, p.y, p.zoom))
        .unwrap_or((recipe.x, recipe.y, recipe.zoom));
    let width = w.min(h * aspect) / zoom;
    let height = width / aspect;
    let left = (w - width).max(0.) * x;
    let top = (h - height).max(0.) * y;
    let (out_w, out_h) = preview_size.unwrap_or((
        width.round_ties_even().max(1.) as u32,
        height.round_ties_even().max(1.) as u32,
    ));
    let mut dst = crop_lanczos3(
        &src,
        out_w,
        out_h,
        [left, top, (left + width).min(w), (top + height).min(h)],
    )?;
    let white = (recipe.white / 100.) as f32;
    if white > 0. {
        for p in dst.pixels_mut() {
            for v in &mut p.0[..3] {
                *v = (*v as f32 + (255 - *v) as f32 * white) as u8;
            }
        }
    }
    Ok(dst)
}
pub(crate) fn prepared(ctx: &AtelierContext, stage: u32, r: &StageRecipe) -> Result<Vec<u8>> {
    let template = resources(stage)[0].clone();
    let aspect = if ctx.assets.contains_key(&template) {
        let image = original_rgba(ctx, &template)?;
        image.width() as f64 / image.height() as f64
    } else {
        let image = read_png(&r.source()?)?;
        image.width() as f64 / image.height() as f64
    };
    crop_stage_source(r, aspect)
}
pub(crate) fn recipe_path(ctx: &AtelierContext, stage: u32) -> PathBuf {
    ctx.data_dir.join(format!("背景编辑数据/{stage}/0.json"))
}
/// Only resume a composition if the installed scene still matches its saved hash.
/// Return the PNG separately so the editor never needs to handle a data URL.
pub fn saved_composition(
    ctx: &AtelierContext,
    stage: u32,
) -> Result<Option<(StageRecipe, Vec<u8>)>> {
    let file = recipe_path(ctx, stage);
    if !file.is_file() {
        return Ok(None);
    }
    let mut recipe: StageRecipe = serde_json::from_slice(&fs::read(file)?)?;
    let Some(hash) = recipe.scene_hash.take() else {
        return Ok(None);
    };
    let scene = asset(ctx, &scenes(stage)[0])?;
    if hash != hex::encode(crate::transaction::fingerprint(&scene.path)?) {
        return Ok(None);
    }
    let png = recipe.source()?;
    recipe.src = String::new();
    recipe.stamp = None;
    Ok(Some((recipe, png)))
}

pub(crate) fn current_recipe(
    ctx: &AtelierContext,
    stage: u32,
    raw: &[u8],
) -> Result<Option<StageRecipe>> {
    let file = recipe_path(ctx, stage);
    if !file.is_file() {
        return Ok(None);
    }
    let r: StageRecipe = serde_json::from_slice(&fs::read(file)?)?;
    let stamp = fs::metadata(&asset(ctx, &scenes(stage)[0])?.path)?
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos()
        .to_string();
    Ok((r.src.starts_with(PNG)
        && (r.scene_hash == Some(hex::encode(Sha256::digest(raw))) || r.stamp == Some(stamp)))
    .then_some(r))
}
pub(crate) fn stage_recipe(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    stage: u32,
    mut recipe: StageRecipe,
) -> Result<()> {
    recipe.scene_hash = Some(hex::encode(Sha256::digest(
        tx.current(&asset(ctx, &scenes(stage)[0])?.path)?,
    )));
    recipe.stamp = None;
    tx.put(recipe_path(ctx, stage), serde_json::to_vec(&recipe)?)
}
pub(crate) fn clear_recipes(ctx: &AtelierContext, tx: &mut Transaction, stage: u32) -> Result<()> {
    let path = recipe_path(ctx, stage);
    let parent = path.parent().unwrap();
    if parent.is_dir() {
        crate::backup::reject_links(parent)?;
        for item in fs::read_dir(parent)? {
            let file = item?;
            if file.file_type()?.is_file() && file.path().extension().is_some_and(|v| v == "json") {
                tx.put(file.path(), b"{}".to_vec())?;
            }
        }
    }
    Ok(())
}
pub fn apply_stage_backdrop(
    ctx: &AtelierContext,
    stage: u32,
    image_png: &[u8],
    recipe: &StageRecipe,
) -> Result<usize> {
    let _guard = ctx.operation_lock.lock().unwrap_or_else(|e| e.into_inner());
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    prepare_backdrop(ctx, &mut tx, stage, image_png, recipe)?;
    tx.commit_game(ctx, |_| {})
}

pub(crate) fn prepare_backdrop(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    stage: u32,
    image_png: &[u8],
    recipe: &StageRecipe,
) -> Result<()> {
    ensure!(discover_stage_ids(&ctx.assets).contains(&stage), "未知场地");
    let mut recipe = recipe.clone();
    if recipe.src.is_empty() {
        recipe.src = format!("{PNG}{}", STANDARD.encode(image_png));
    }
    let raw = prepared(ctx, stage, &recipe)?;
    let backdrop = scene::Backdrop::project(ctx, stage, &raw, &recipe)?;
    for name in scenes(stage) {
        if !ctx.assets.contains_key(&name) && name.contains("FullBake") {
            continue;
        }
        let current = fs::read(original_path(ctx, &name)?)?;
        let result = backdrop.rebuild(ctx, &name, &current, &recipe)?;
        put_asset(ctx, tx, &format!("战场-{stage}"), &name, result)?;
    }
    preview::prepare(ctx, tx, stage, &recipe)?;
    stage_recipe(ctx, tx, stage, recipe)
}
pub fn restore_stage(ctx: &AtelierContext, stage: u32) -> Result<usize> {
    let _guard = ctx.operation_lock.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(discover_stage_ids(&ctx.assets).contains(&stage), "未知场地");
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    let mut found = false;
    for name in resources(stage) {
        if let Some(a) = ctx.assets.get(&name) {
            if let Some(path) = crate::backup::owner_backup(ctx, &format!("战场-{stage}"), &a.path)
            {
                tx.put(a.path.clone(), fs::read(path)?)?;
                found = true;
            }
        }
    }
    ensure!(found, "此场地没有可用的原始备份");
    clear_recipes(ctx, &mut tx, stage)?;
    tx.commit_game(ctx, |_| {})
}

/// Reconstruct a landscape preview from the six stored skybox faces of an older mod.
pub fn installed_backdrop(
    ctx: &AtelierContext,
    stage: u32,
    width: u32,
) -> Result<atelier_tex::RgbaImage> {
    use atelier_tex::{cubemap::Mat3, decode, DecodeOptions, RgbaImage, TextureFormat};
    fn sample(image: &RgbaImage, u: f32, v: f32) -> image::Rgba<u8> {
        let x = ((u + 1.) * image.width() as f32 * 0.5 - 0.5).clamp(0., (image.width() - 1) as f32);
        let y =
            ((v + 1.) * image.height() as f32 * 0.5 - 0.5).clamp(0., (image.height() - 1) as f32);
        let (left, top) = (x as u32, y as u32);
        let (right, bottom) = (
            (left + 1).min(image.width() - 1),
            (top + 1).min(image.height() - 1),
        );
        let (dx, dy) = (x - left as f32, y - top as f32);
        let mut rgb = [255; 4];
        for (c, value) in rgb[..3].iter_mut().enumerate() {
            let a = f32::from(image[(left, top)][c]) * (1. - dx)
                + f32::from(image[(right, top)][c]) * dx;
            let b = f32::from(image[(left, bottom)][c]) * (1. - dx)
                + f32::from(image[(right, bottom)][c]) * dx;
            *value = (a * (1. - dy) + b * dy).round() as u8;
        }
        image::Rgba(rgb)
    }
    ensure!((16..=2560).contains(&width), "背景尺寸超限");
    let env = load_bundle(ctx, &scenes(stage)[0])?;
    let mut faces = None;
    for (_, entry) in crate::bundles::cabs(&env) {
        let f = SerializedFile::parse(&entry.data)?;
        for id in ids(&f, ClassId::CUBEMAP) {
            let value = f.read_tree(id)?;
            if value.get("m_Name")?.as_str()? != "CraftStageBackdrop" {
                continue;
            }
            let side = u32::try_from(value.get("m_Width")?.as_i64()?)?;
            let format =
                TextureFormat::try_from(i32::try_from(value.get("m_TextureFormat")?.as_i64()?)?)?;
            let bytes = value.get("image data")?.bytes()?;
            let step = bytes.len() / 6;
            let length = format.level_size(side, side)?;
            ensure!(bytes.len() % 6 == 0 && step >= length, "天空盒数据长度错误");
            faces = Some(
                (0..6)
                    .map(|i| {
                        decode(
                            &bytes[i * step..i * step + length],
                            side,
                            side,
                            format,
                            DecodeOptions {
                                flip_vertical: false,
                            },
                        )
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?,
            );
        }
    }
    let faces = faces.context("缺少取景原图，请先在电脑端重新保存背景")?;
    let basis: Mat3 = camera_basis(ctx, stage)?;
    let height = width * 9 / 16;
    Ok(RgbaImage::from_fn(width, height, |x, y| {
        let point = [
            (x as f32 + 0.5 - width as f32 / 2.) * 2. / height as f32,
            (height as f32 / 2. - 0.5 - y as f32) * 2. / height as f32,
            3f32.sqrt(),
        ];
        let mut ray = basis.map(|r| r.into_iter().zip(point).map(|(a, b)| a * b).sum::<f32>());
        let major = (1..3).fold(0, |i, j| if ray[j].abs() > ray[i].abs() { j } else { i });
        let divisor = ray[major].abs().max(f32::EPSILON);
        for axis in &mut ray {
            *axis /= divisor;
        }
        let [x, y, z] = ray;
        let face = 2 * major + usize::from(ray[major] < 0.);
        let (u, v) = [(-z, -y), (z, -y), (x, z), (x, -z), (x, -y), (-x, -y)][face];
        sample(&faces[face], u, v)
    }))
}

pub fn installed_recipe(ctx: &AtelierContext, stage: u32) -> Result<Option<StageRecipe>> {
    let raw = fs::read(&asset(ctx, &scenes(stage)[0])?.path)?;
    current_recipe(ctx, stage, &raw)
}
