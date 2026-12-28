//! Premium material transplants. Only the destination owns the face pointer.
use crate::{
    bundles::*,
    cards::foil_name,
    texture_io::{
        asset, crypt, leaf, load_bundle, load_original_bundle, main_ptr, original_path, TextureRef,
    },
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_tex::{resize_bicubic, resize_lanczos3, RgbaImage};
use atelier_unity::{
    write_tree, BundleArchive, BundleCompression, ClassId, SerializedFile, TreeValue,
};
use image::{imageops, Rgba};
use std::{collections::BTreeMap, fs, str::FromStr};

pub mod custom;
mod face;
pub mod native;
pub(crate) use face::sync_card_faces;
mod preview;
mod software;
pub use preview::{
    foil_preview_material, render_foil_preview, FoilPreviewBackend, FoilPreviewSequence,
};
pub use software::{render_layers_preview, Distortion, FoilLayer, FoilPreviewMaterial, Motion};

const TEMPLATE: &str = "108641201";
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoilAction {
    Current,
    Original,
    Common,
    CommonFrost,
    CommonSilk,
    Custom(String),
    DonorArt(String),
}
impl FromStr for FoilAction {
    type Err = String;
    fn from_str(value: &str) -> std::result::Result<Self, String> {
        Ok(match value {
            "current" => Self::Current,
            v if v.starts_with("custom:") => {
                let (_, json) = custom::Recipe::from_wire(&v[7..]).map_err(|e| e.to_string())?;
                Self::Custom(json.into_owned())
            }
            "original" => Self::Original,
            "common" => Self::Common,
            "common:frost" => Self::CommonFrost,
            "common:silk" => Self::CommonSilk,
            v if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => Self::DonorArt(v.into()),
            _ => return Err("无效的闪卡配置".into()),
        })
    }
}
type Layer = (&'static str, [f32; 3], f32);
impl FoilAction {
    fn layers(&self) -> &'static [Layer] {
        match self {
            Self::Common => &[
                ("_Back2", [1., 0.64, 0.48], 0.52),
                ("_Front1", [0.86, 0.62, 0.29], 0.76),
                ("_Front3", [0.34, 0.21, 0.11], 0.68),
            ],
            Self::CommonFrost => &[
                ("_Back3", [0.35, 0.64, 0.83], 0.57),
                ("_Back4", [0.61, 0.84, 1.], 0.70),
                ("_Front2", [0.36, 0.61, 0.85], 0.61),
            ],
            Self::CommonSilk => &[
                ("_Back1", [0.76, 0.51, 0.86], 0.53),
                ("_Back2", [0.70, 0.38, 0.65], 0.69),
                ("_Middle1", [0.42, 0.24, 0.50], 0.46),
                ("_Front2", [0.49, 0.37, 0.64], 0.77),
            ],
            _ => &[],
        }
    }
}
pub fn preset_mask(style: &FoilAction) -> RgbaImage {
    RgbaImage::from_fn(128, 128, |col, row| {
        let (x, y) = (col as f64 / 127., row as f64 / 127.);
        let gaussian = |a: f64, b: f64| (-a * a - b * b).exp();
        let weight = match style {
            FoilAction::Common => gaussian((x - 0.14) / 0.32, (y - 0.82) / 0.34),
            FoilAction::CommonFrost => gaussian((x - 0.88) / 0.24, (y - 0.24) / 0.29)
                .max(gaussian((x - 0.10) / 0.25, (y - 0.76) / 0.31)),
            _ => gaussian((y - 0.80 + 0.15 * x) / 0.16, 0.),
        };
        let v = (235. * weight).round_ties_even() as u8;
        Rgba([v, v, v, 255])
    })
}
// Accepted samples of Python Random(48219), frozen to avoid depending on a platform RNG.
// First 18 are rings, the remaining sprites are glints. The test checks toroidal spacing.
const CENTERS: [(u32, u32, u32); 36] = [
    (7, 256, 111),
    (37, 758, 111),
    (299, 84, 81),
    (163, 296, 75),
    (289, 234, 89),
    (734, 612, 108),
    (243, 611, 94),
    (671, 715, 72),
    (494, 292, 96),
    (652, 492, 111),
    (198, 470, 100),
    (14, 88, 69),
    (150, 381, 78),
    (550, 170, 89),
    (375, 13, 72),
    (424, 398, 112),
    (267, 350, 105),
    (551, 653, 104),
    (289, 709, 32),
    (448, 123, 19),
    (80, 656, 24),
    (371, 323, 25),
    (465, 674, 38),
    (42, 450, 21),
    (339, 578, 36),
    (265, 17, 26),
    (600, 561, 19),
    (419, 133, 18),
    (374, 612, 34),
    (143, 136, 19),
    (180, 162, 37),
    (101, 180, 32),
    (308, 538, 37),
    (641, 87, 34),
    (361, 685, 26),
    (736, 386, 29),
];
pub fn frost_bubbles(source: &RgbaImage) -> RgbaImage {
    let mut rgb = source.clone();
    for p in rgb.pixels_mut() {
        p[3] = 255;
    }
    let mut tile = RgbaImage::from_pixel(768, 768, Rgba([0, 0, 0, 255]));
    let Ok(rgb) = resize_bicubic(&rgb, 256, 256) else {
        return tile;
    };
    let ring = imageops::crop_imm(&rgb, 131, 132, 121, 119).to_image();
    let glint = imageops::crop_imm(&rgb, 113, 17, 42, 42).to_image();
    for (i, (x, y, d)) in CENTERS.into_iter().enumerate() {
        let sprite = resize_lanczos3(if i < 18 { &ring } else { &glint }, d, d)
            .expect("fixed sprite dimensions");
        for (a, b, p) in sprite.enumerate_pixels() {
            tile[((x + 768 + a - d / 2) % 768, (y + 768 + b - d / 2) % 768)] = *p;
        }
    }
    tile
}
fn preset(props: &mut TreeValue, action: &FoilAction) -> Result<()> {
    let layers = action.layers();
    for pair in props.get_mut("m_Floats")?.array_elements_mut()? {
        let key = pair.get("first")?.as_str()?.to_owned();
        let v = pair.get_mut("second")?;
        if key.contains("Intensity") || key.ends_with("_Distortion") {
            v.set_f32(0.)?;
        }
        if let Some(layer) = key
            .strip_prefix("_Flag")
            .and_then(|s| s.strip_suffix("MoveType"))
        {
            if !layers.iter().any(|(n, _, _)| &n[1..] == layer) {
                v.set_f32(-1.)?;
            }
        }
        for &(layer, _, speed) in layers {
            if matches!(
                key.strip_prefix(layer),
                Some("ScrollU" | "ScrollV" | "Rotate" | "FlashSpeed")
            ) {
                v.set_f32(v.as_f32()? * speed)?;
            }
        }
        if action == &FoilAction::CommonFrost
            && matches!(key.as_str(), "_Back3ScrollU" | "_Back3ScrollV")
        {
            v.set_f32(v.as_f32()? / 3.)?;
        }
    }
    for pair in props.get_mut("m_Colors")?.array_elements_mut()? {
        let key = pair.get("first")?.as_str()?;
        if let Some((_, tint, _)) = layers
            .iter()
            .find(|(n, _, _)| key.strip_suffix("Color") == Some(*n))
        {
            for (axis, &c) in ["r", "g", "b"].into_iter().zip(tint) {
                pair.get_mut("second")?.get_mut(axis)?.set_f32(c)?;
            }
        }
    }
    for pair in props.get_mut("m_TexEnvs")?.array_elements_mut()? {
        let key = pair.get("first")?.as_str()?.to_owned();
        let env = pair.get_mut("second")?;
        if !matches!(key.as_str(), "_MainTex" | "_MaskTex")
            && !layers
                .iter()
                .any(|(n, _, _)| key.strip_suffix("Tex") == Some(*n))
        {
            set_ptr(env.get_mut("m_Texture")?, (0, 0))?;
        }
        if action == &FoilAction::CommonFrost && key == "_Back3Tex" {
            for axis in ["x", "y"] {
                let v = env.get_mut("m_Scale")?.get_mut(axis)?;
                v.set_f32(v.as_f32()? / 3.)?;
            }
        }
    }
    Ok(())
}
pub struct Material {
    bundle: BundleArchive,
    cab: usize,
    file: SerializedFile,
    id: i64,
    tree: TreeValue,
}
impl Material {
    pub fn load(bundle: BundleArchive) -> Result<Self> {
        let mut found = None;
        for (cab, e) in cabs(&bundle) {
            let file = SerializedFile::parse(&e.data)?;
            if let Some(&id) = ids(&file, ClassId::MATERIAL).first() {
                found = Some((cab, file, id));
                break;
            }
        }
        let (cab, file, id) = found.context("缺少闪卡材质")?;
        let tree = file.read_tree(id)?;
        Ok(Self {
            bundle,
            cab,
            file,
            id,
            tree,
        })
    }
    fn shader(&self) -> Result<(String, i64)> {
        let (fid, id) = ptr(self.tree.get("m_Shader")?)?;
        Ok((
            (if fid == 0 {
                &self.bundle.files[self.cab].name
            } else {
                external(&self.file, fid)?
            })
            .to_ascii_lowercase(),
            id,
        ))
    }
}
fn name(ctx: &AtelierContext, art: &str) -> Result<String> {
    foil_name(ctx, art).context("无效闪卡编号")
}
pub fn effective_action(
    ctx: &AtelierContext,
    _art: &str,
    action: &FoilAction,
) -> Result<FoilAction> {
    if let FoilAction::DonorArt(donor) = action {
        let resource = name(ctx, donor)?;
        if !ctx.assets.get(&resource).is_some_and(|a| a.path.is_file()) {
            return Ok(FoilAction::Current);
        }
        let src = Material::load(load_bundle(ctx, &resource)?)?;
        for pair in src
            .tree
            .get("m_SavedProperties")?
            .get("m_TexEnvs")?
            .array_elements()?
        {
            if !matches!(pair.get("first")?.as_str()?, "_MainTex" | "_MaskTex")
                && ptr(pair.get("second")?.get("m_Texture")?)?.1 != 0
            {
                return Ok(action.clone());
            }
        }
        let common = Material::load(load_original_bundle(ctx, &name(ctx, TEMPLATE)?)?)?;
        if common.shader()? == src.shader()? {
            return Ok(FoilAction::Current);
        }
    }
    Ok(action.clone())
}
pub fn foil_requires_common_fallback(
    ctx: &AtelierContext,
    art: &str,
    action: &FoilAction,
) -> Result<bool> {
    Ok(effective_action(ctx, art, action)? != *action)
}

fn embed_texture(
    dst: &mut SerializedFile,
    bundle: &BundleArchive,
    cab: usize,
    id: i64,
    action: &FoilAction,
    slot: &str,
) -> Result<i64> {
    let file = SerializedFile::parse(&bundle.files[cab].data)?;
    ensure!(
        file.objects()
            .get(&id)
            .is_some_and(|o| o.class_id == ClassId::TEXTURE_2D),
        "特效贴图类型错误"
    );
    let mut tex = TextureRef::read(bundle, id, file.read_tree(id)?)?;
    let image = if let (FoilAction::Custom(json), "_MaskTex" | "_MaskTexSub") = (action, slot) {
        Some(custom::marked_mask(&mut tex, json, slot == "_MaskTexSub")?)
    } else if !action.layers().is_empty() && slot == "_MaskTex" {
        tex.meta.mip_count = 1;
        Some(preset_mask(action))
    } else if action == &FoilAction::CommonFrost && slot == "_Back3Tex" {
        Some(frost_bubbles(&tex.rgba()?))
    } else {
        None
    };
    if let Some(image) = image {
        (tex.meta.width, tex.meta.height) = image.dimensions();
        tex.tree.get_mut("m_Width")?.set_i64(image.width().into())?;
        tex.tree
            .get_mut("m_Height")?
            .set_i64(image.height().into())?;
        tex.replace(&image, false, None)?;
    } else if let Some(stream) = tex.tree.optional_mut("m_StreamData") {
        *stream = TreeValue::empty(stream.node())?;
    }
    Ok(dst.append_object_from(&file, id, write_tree(&tex.tree)?)?)
}
pub fn build_foil_replacement(
    ctx: &AtelierContext,
    art: &str,
    action: &FoilAction,
) -> Result<Vec<u8>> {
    build_replacement(ctx, art, action, false)
}

// A downloaded recipe refers to the game artwork. A locally installed donor
// mod must not leak into the converted archive, even if it is currently active.
pub(crate) fn build_workshop_foil(
    ctx: &AtelierContext,
    art: &str,
    action: &FoilAction,
) -> Result<Vec<u8>> {
    ensure!(*action != FoilAction::Current, "缺少可转换的闪卡配方");
    build_replacement(ctx, art, action, true)
}

fn build_replacement(
    ctx: &AtelierContext,
    art: &str,
    action: &FoilAction,
    from_original: bool,
) -> Result<Vec<u8>> {
    let target = name(ctx, art)?;
    asset(ctx, &target)?;
    let action = if from_original {
        if let FoilAction::DonorArt(donor) = action {
            let resource = name(ctx, donor)?;
            ensure!(
                asset(ctx, &resource)?.path.is_file(),
                "请先下载对应的闪卡资源 {resource}"
            );
            if art == donor {
                return Ok(fs::read(original_path(ctx, &target)?)?);
            }
        }
        action.clone()
    } else {
        effective_action(ctx, art, action)?
    };
    if action == FoilAction::Current {
        return Ok(fs::read(&asset(ctx, &target)?.path)?);
    }
    if action == FoilAction::Original {
        return Ok(fs::read(original_path(ctx, &target)?)?);
    }
    let mut dst = Material::load(load_original_bundle(ctx, &target)?)?;
    let common = !action.layers().is_empty();
    let resource = name(
        ctx,
        if let FoilAction::DonorArt(d) = &action {
            d
        } else {
            TEMPLATE
        },
    )?;
    let recipe = if let FoilAction::Custom(json) = &action {
        Some(custom::Recipe::parse(json)?)
    } else {
        None
    };
    let mut src = Material::load(if from_original || common || recipe.is_some() {
        load_original_bundle(ctx, &resource)?
    } else {
        load_bundle(ctx, &resource)?
    })?;
    let main = ptr(main_ptr(&mut dst.tree)?)?;
    let shader = src.shader()?;
    if shader != dst.shader()? {
        let (fid, id) = ptr(src.tree.get("m_Shader")?)?;
        ensure!(fid > 0, "来源使用私有着色器");
        let path = external(&src.file, fid)?;
        let shaders = load_original_bundle(ctx, "shader")?;
        let i = cab_id(&shaders, leaf(path)).context("着色器 CAB 不存在")?;
        ensure!(
            SerializedFile::parse(&shaders.files[i].data)?
                .objects()
                .get(&id)
                .is_some_and(|o| o.class_id == ClassId::SHADER),
            "来源闪卡着色器未通过验证"
        );
        let index = match dst
            .file
            .externals()
            .iter()
            .position(|e| e.path.eq_ignore_ascii_case(path))
        {
            Some(i) => (i + 1) as i32,
            None => dst
                .file
                .append_external(&src.file.externals()[fid as usize - 1].record)?,
        };
        set_ptr(dst.tree.get_mut("m_Shader")?, (index, id))?;
    }
    if let Some(r) = &recipe {
        r.select_variant(&mut src.tree)?;
    }
    let props = src.tree.get_mut("m_SavedProperties")?;
    if common {
        preset(props, &action)?;
    }
    let embedded = match recipe {
        Some(r) => r.configure(ctx, &mut dst.file, props, &action)?,
        None => BTreeMap::new(),
    };
    let mut copies = BTreeMap::new();
    for pair in props.get_mut("m_TexEnvs")?.array_elements_mut()? {
        let slot = pair.get("first")?.as_str()?.to_owned();
        let p = pair.get_mut("second")?.get_mut("m_Texture")?;
        if slot == "_MainTex" {
            set_ptr(p, main)?;
            continue;
        }
        if !embedded.is_empty() && !matches!(slot.as_str(), "_MaskTex" | "_MaskTexSub") {
            continue;
        }
        let (fid, id) = ptr(p)?;
        if id == 0 {
            continue;
        }
        let key = (
            fid,
            id,
            (common || !embedded.is_empty()).then(|| slot.clone()),
        );
        let new = match copies.get(&key) {
            Some(&n) => n,
            None => {
                let cab = if fid == 0 {
                    src.cab
                } else {
                    texture_dependency(ctx, &mut src.bundle, &resource, external(&src.file, fid)?)?
                };
                let n = embed_texture(&mut dst.file, &src.bundle, cab, id, &action, &slot)?;
                copies.insert(key, n);
                n
            }
        };
        set_ptr(p, (0, new))?;
    }
    for key in [
        "m_SavedProperties",
        "m_ValidKeywords",
        "m_InvalidKeywords",
        "m_ShaderKeywords",
        "disabledShaderPasses",
        "m_DisabledShaderPasses",
        "m_CustomRenderQueue",
        "m_LightmapFlags",
        "m_EnableInstancingVariants",
        "m_DoubleSidedGI",
    ] {
        if let (Some(a), Some(b)) = (dst.tree.optional_mut(key), src.tree.optional(key)) {
            a.clone_from(b);
        }
    }
    dst.file.save_tree(dst.id, &dst.tree)?;
    dst.bundle.files[dst.cab].data = dst.file.encode()?;
    let packed = dst.bundle.encode(BundleCompression::Lz4)?;
    let mut check = Material::load(BundleArchive::parse(&packed)?)?;
    ensure!(
        ptr(main_ptr(&mut check.tree)?)? == main && check.shader()? == shader,
        "闪卡材质写回校验失败"
    );
    for &id in copies.values().chain(embedded.values()) {
        let t = check.file.read_tree(id)?;
        ensure!(!t.get("image data")?.bytes()?.is_empty(), "特效贴图未内嵌");
    }
    crypt(ctx, &target, &packed)
}
#[test]
fn only_missing_donor_requires_fallback_without_game_files() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = AtelierContext::open(dir.path().into(), vec![]).unwrap();
    for action in [
        FoilAction::Current,
        FoilAction::Original,
        FoilAction::Common,
        FoilAction::CommonFrost,
        FoilAction::CommonSilk,
    ] {
        assert!(!foil_requires_common_fallback(&ctx, "123", &action).unwrap());
    }
    assert!(
        foil_requires_common_fallback(&ctx, "123", &FoilAction::DonorArt("456".into())).unwrap()
    );
}

#[test]
fn wrapped_spacing() {
    for (i, (x, y, d)) in CENTERS.into_iter().enumerate() {
        for &(a, b, r) in &CENTERS[..i] {
            let dist = |v: u32| v.min(768 - v);
            assert!(
                4 * (dist(x.abs_diff(a)).pow(2) + dist(y.abs_diff(b)).pow(2)) > (d + r + 18).pow(2)
            );
        }
    }
}

pub(crate) fn installed_preset(ctx: &AtelierContext, name: &str) -> Result<Option<&'static str>> {
    let material = Material::load(load_bundle(ctx, name)?)?;
    let colors = material
        .tree
        .get("m_SavedProperties")?
        .get("m_Colors")?
        .array_elements()?;
    for (wire, action) in [
        ("common", FoilAction::Common),
        ("common:frost", FoilAction::CommonFrost),
        ("common:silk", FoilAction::CommonSilk),
    ] {
        let mut matches = true;
        for (layer, tint, _) in action.layers() {
            let label = format!("{layer}Color");
            let mut found = false;
            for entry in colors {
                if entry.get("first")?.as_str()? == label {
                    found = (entry.get("second")?.get("r")?.as_f32()? - tint[0]).abs() < 0.001;
                    break;
                }
            }
            matches &= found;
        }
        if matches {
            return Ok(Some(wire));
        }
    }
    Ok(None)
}

// Match material settings and actual effect pixels, not container/path IDs.
// Those IDs change when a donor's textures are embedded in the target bundle.
fn portable_signature(ctx: &AtelierContext, resource: &str, mut mat: Material) -> Result<Vec<u8>> {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(format!("{:?}", mat.shader()?));
    for key in ["m_Floats", "m_Colors"] {
        digest.update(write_tree(mat.tree.get("m_SavedProperties")?.get(key)?)?);
    }
    let envs = mat
        .tree
        .get("m_SavedProperties")?
        .get("m_TexEnvs")?
        .array_elements()?
        .to_vec();
    for env in envs {
        let slot = env.get("first")?.as_str()?;
        if slot == "_MainTex" {
            continue;
        }
        digest.update(slot.as_bytes());
        let mut value = env.get("second")?.clone();
        let (fid, id) = ptr(value.get("m_Texture")?)?;
        set_ptr(value.get_mut("m_Texture")?, (0, 0))?;
        digest.update(write_tree(&value)?);
        if id == 0 {
            continue;
        }
        let cab = if fid == 0 {
            mat.cab
        } else {
            let external = external(&mat.file, fid)?.to_owned();
            texture_dependency(ctx, &mut mat.bundle, resource, &external)?
        };
        let file = SerializedFile::parse(&mat.bundle.files[cab].data)?;
        let texture = TextureRef::read(&mat.bundle, id, file.read_tree(id)?)?.rgba()?;
        digest.update(texture.width().to_le_bytes());
        digest.update(texture.height().to_le_bytes());
        digest.update(texture.as_raw());
    }
    for key in ["m_ValidKeywords", "m_ShaderKeywords", "m_CustomRenderQueue"] {
        if let Some(value) = mat.tree.optional(key) {
            digest.update(write_tree(value)?);
        }
    }
    Ok(digest.finalize().to_vec())
}

pub fn installed_portable_mode(
    ctx: &AtelierContext,
    art: &str,
    donors: &[String],
) -> Result<Option<String>> {
    let resource = name(ctx, art)?;
    if let Some(mode) = custom::installed(ctx, art)? {
        return Ok(Some(mode));
    }
    if let Some(mode) = installed_preset(ctx, &resource)? {
        return Ok(Some(mode.into()));
    }
    let current = portable_signature(
        ctx,
        &resource,
        Material::load(load_bundle(ctx, &resource)?)?,
    )?;
    for donor in donors {
        let Some(resource) = foil_name(ctx, donor) else {
            continue;
        };
        if !ctx.assets.get(&resource).is_some_and(|a| a.path.is_file()) {
            continue;
        }
        if let Ok(signature) = load_original_bundle(ctx, &resource)
            .and_then(Material::load)
            .and_then(|m| portable_signature(ctx, &resource, m))
        {
            if signature == current {
                return Ok(Some(donor.clone()));
            }
        }
    }
    Ok(None)
}
