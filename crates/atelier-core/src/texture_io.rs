//! Encrypted UnityFS bridge. Texture path IDs are scoped to one serialized file.
use crate::{backup::prior_backup, context::MASTER, master_edits, AtelierContext, Result};
use anyhow::{bail, ensure, Context};
use atelier_master::{crypto, index::Asset};
use atelier_tex::{
    decode, encode_mip_chain, read_png, DecodeOptions, EncodeOptions, RgbaImage, TextureFormat,
};
use atelier_unity::{
    write_tree, BundleArchive, BundleCompression, ClassId, SerializedFile, TreeValue,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const TEXTURES: &str = "Assets/_Wizard2Resources/Card/Textures/";
pub(crate) const MATERIALS: &str = "Card/Materials/";
pub(crate) fn leaf(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}
pub(crate) fn asset<'a>(ctx: &'a AtelierContext, name: &str) -> Result<&'a Asset> {
    ctx.assets
        .get(name)
        .with_context(|| format!("缺少资源 {name}"))
}
/// The matching game index is authoritative only for content-addressed pictures.
/// Sound banks and master tables use different identifiers.
pub fn verified_picture(path: &Path, expected: &str) -> bool {
    expected.len() == 26
        && expected
            .bytes()
            .all(|c| c.is_ascii_uppercase() || (b'2'..=b'7').contains(&c))
        && crate::backup::reject_links(path).is_ok()
        && crate::home::recovery::matches_file(path, expected).unwrap_or(false)
}

pub fn card_baseline(ctx: &AtelierContext, name: &str) -> bool {
    let Some(a) = ctx.assets.get(name) else {
        return false;
    };
    let Some(file) = a.path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let Ok(path) = original_path(ctx, name) else {
        return false;
    };
    if file.len() != 26 {
        return path != a.path && path.is_file();
    }
    if !verified_picture(&path, file) {
        return false;
    }
    if let Some(base) = name.strip_suffix("_back") {
        return card_baseline(ctx, &format!("{base}_front"));
    }
    true
}

pub fn original_path(ctx: &AtelierContext, name: &str) -> Result<PathBuf> {
    if name == MASTER {
        if let Some(path) = master_edits::baseline_path(ctx)? {
            return Ok(path);
        }
    }
    let path = &asset(ctx, name)?.path;
    let file = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("资源文件名无效")?;
    let saved = prior_backup(&ctx.backup_roots(), file);
    if (name.starts_with(TEXTURES) || name.starts_with("Card/Header/")) && file.len() == 26 {
        if let Some(first) = &saved {
            if !verified_picture(first, file) {
                if verified_picture(path, file) {
                    return Ok(path.clone());
                }
                if let Some(other) =
                    crate::backup::matching_backup(&ctx.backup_roots(), file, |p| {
                        p != first && verified_picture(p, file)
                    })
                {
                    return Ok(other);
                }
            }
        }
    }
    Ok(saved.unwrap_or_else(|| path.clone()))
}
pub(crate) fn crypt(ctx: &AtelierContext, name: &str, raw: &[u8]) -> Result<Vec<u8>> {
    Ok(crypto::decrypt_bytes(
        raw,
        &ctx.base_key,
        asset(ctx, name)?.seed,
    )?)
}
pub(crate) fn unpack(ctx: &AtelierContext, name: &str, raw: &[u8]) -> Result<BundleArchive> {
    let plain = crypt(ctx, name, raw)?;
    if name.starts_with("Scenes/BGb") && name.ends_with("_Reduction") {
        Ok(BundleArchive::parse_scene(&plain)?)
    } else {
        Ok(BundleArchive::parse(&plain)?)
    }
}
pub fn load_bundle(ctx: &AtelierContext, name: &str) -> Result<BundleArchive> {
    unpack(ctx, name, &fs::read(&asset(ctx, name)?.path)?)
}
pub fn load_original_bundle(ctx: &AtelierContext, name: &str) -> Result<BundleArchive> {
    unpack(ctx, name, &fs::read(original_path(ctx, name)?)?)
}

#[derive(Debug, Clone, Copy)]
pub struct TextureMeta {
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
    pub mip_count: u32,
}
pub struct TextureRef {
    pub path_id: i64,
    pub meta: TextureMeta,
    pub(crate) tree: TreeValue,
}
impl TextureRef {
    pub(crate) fn read(bundle: &BundleArchive, path_id: i64, mut tree: TreeValue) -> Result<Self> {
        let number = |key| tree.get(key)?.as_i64();
        let meta = TextureMeta {
            width: number("m_Width")?.try_into()?,
            height: number("m_Height")?.try_into()?,
            format: TextureFormat::try_from(i32::try_from(number("m_TextureFormat")?)?)?,
            mip_count: tree
                .optional("m_MipCount")
                .map(TreeValue::as_i64)
                .transpose()?
                .unwrap_or(1)
                .max(1)
                .try_into()?,
        };
        let required = meta.format.level_size(meta.width, meta.height)?;
        if tree.get("image data")?.bytes()?.is_empty() {
            let stream = tree.get("m_StreamData")?;
            let path = leaf(stream.get("path")?.as_str()?);
            let offset = usize::try_from(stream.get("offset")?.as_i64()?)?;
            let size = usize::try_from(stream.get("size")?.as_i64()?)?;
            let data = bundle
                .files
                .iter()
                .find(|f| leaf(&f.name).eq_ignore_ascii_case(path))
                .and_then(|f| f.data.get(offset..)?.get(..size))
                .context("贴图流缺失或越界")?;
            tree.get_mut("image data")?.set_bytes(data)?;
        }
        ensure!(
            tree.get("image data")?.bytes()?.len() >= required,
            "纹理数据不完整"
        );
        Ok(Self {
            path_id,
            meta,
            tree,
        })
    }
    pub fn rgba(&self) -> Result<RgbaImage> {
        let TextureMeta {
            width,
            height,
            format,
            ..
        } = self.meta;
        let bytes = self.tree.get("image data")?.bytes()?;
        Ok(decode(
            &bytes[..format.level_size(width, height)?],
            width,
            height,
            format,
            DecodeOptions {
                flip_vertical: true,
            },
        )?)
    }
    pub(crate) fn replace(
        &mut self,
        image: &RgbaImage,
        force_bc7: bool,
        donor: Option<&TextureRef>,
    ) -> Result<()> {
        ensure!(
            image.dimensions() == (self.meta.width, self.meta.height),
            "裁切尺寸不匹配"
        );
        let matching = if let Some(src) = donor {
            image.dimensions() == (src.meta.width, src.meta.height) && src.rgba()? == *image
        } else {
            false
        };
        if let Some(src) = donor.filter(|_| matching) {
            for key in [
                "image data",
                "m_TextureFormat",
                "m_MipCount",
                "m_MipMap",
                "m_CompleteImageSize",
                "m_ColorSpace",
                "m_PlatformBlob",
            ] {
                if let (Some(dst), Some(value)) =
                    (self.tree.optional_mut(key), src.tree.optional(key))
                {
                    dst.clone_from(value);
                }
            }
        } else {
            let format = if force_bc7 {
                TextureFormat::Bc7
            } else {
                writable(self.meta.format)
            };
            let encoded = encode_mip_chain(
                image,
                format,
                EncodeOptions {
                    flip_vertical: true,
                    mipmaps: self.meta.mip_count > 1,
                },
            )?;
            self.tree.get_mut("image data")?.set_bytes(encoded.bytes)?;
            self.tree
                .get_mut("m_TextureFormat")?
                .set_i64(format as i64)?;
            self.tree
                .get_mut("m_CompleteImageSize")?
                .set_i64(encoded.complete_image_size.into())?;
            if let Some(v) = self.tree.optional_mut("m_MipCount") {
                v.set_i64(encoded.mip_count.into())?;
            }
            if let Some(v) = self.tree.optional_mut("m_MipMap") {
                v.set_bool(encoded.mip_count > 1)?;
            }
        }
        if let Some(stream) = self.tree.optional_mut("m_StreamData") {
            stream.get_mut("path")?.set_str("")?;
            stream.get_mut("size")?.set_i64(0)?;
            stream.get_mut("offset")?.set_i64(0)?;
        }
        Ok(())
    }
}
pub(crate) fn writable(format: TextureFormat) -> TextureFormat {
    use TextureFormat::*;
    match format {
        Bc7 | Dxt1 | Dxt5 | Rgba32 | Rgb24 => format,
        _ => Rgba32,
    }
}

pub(crate) fn named(bundle: &BundleArchive, name: &str) -> Result<(usize, TextureRef)> {
    let mut found = None;
    for (index, entry) in bundle
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.is_serialized())
    {
        let file = SerializedFile::parse(&entry.data)?;
        for (&pid, obj) in file.objects() {
            if obj.class_id != ClassId::TEXTURE_2D {
                continue;
            }
            let tree = file.read_tree(pid)?;
            if tree.get("m_Name")?.as_str()? == name {
                ensure!(found.is_none(), "贴图无法唯一定位：{name}");
                found = Some((index, TextureRef::read(bundle, pid, tree)?));
            }
        }
    }
    found.with_context(|| format!("未找到贴图 {name}"))
}
/// Preview only. Multiple embedded timelines can carry the same atlas page.
/// Keep the strict unique-name requirement for all editable textures.
pub fn leader_atlas_page(bundle: &BundleArchive, name: &str) -> Result<RgbaImage> {
    for entry in bundle.files.iter().filter(|e| e.is_serialized()) {
        let file = SerializedFile::parse(&entry.data)?;
        for (&pid, obj) in file.objects() {
            if obj.class_id != ClassId::TEXTURE_2D {
                continue;
            }
            let tree = file.read_tree(pid)?;
            if tree.get("m_Name")?.as_str()? == name {
                return TextureRef::read(bundle, pid, tree)?.rgba();
            }
        }
    }
    anyhow::bail!("未找到主战者图集 {name}")
}
pub fn read_texture_rgba(
    bundle: &BundleArchive,
    texture_name: &str,
) -> Result<(RgbaImage, TextureMeta)> {
    let (_, t) = named(bundle, texture_name)?;
    Ok((t.rgba()?, t.meta))
}

pub struct MaterialMainTex {
    pub texture: TextureRef,
    pub material_id: i64,
    pub file_id: i32,
    cab: usize,
    external: Option<SerializedFile>,
}
pub(crate) fn main_ptr(tree: &mut TreeValue) -> Result<&mut TreeValue> {
    for pair in tree
        .get_mut("m_SavedProperties")?
        .get_mut("m_TexEnvs")?
        .array_elements_mut()?
    {
        if pair.get("first")?.as_str()? == "_MainTex" {
            return Ok(pair.get_mut("second")?.get_mut("m_Texture")?);
        }
    }
    bail!("材质缺少 _MainTex")
}
fn pointed(bundle: &BundleArchive, file: &SerializedFile, id: i64) -> Result<TextureRef> {
    ensure!(
        file.objects()
            .get(&id)
            .is_some_and(|o| o.class_id == ClassId::TEXTURE_2D),
        "_MainTex 未指向 Texture2D"
    );
    TextureRef::read(bundle, id, file.read_tree(id)?)
}
pub fn read_material_main_texture(
    ctx: &AtelierContext,
    name: &str,
    bundle: &BundleArchive,
    use_original: bool,
) -> Result<MaterialMainTex> {
    for (cab, entry) in bundle
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.is_serialized())
    {
        let file = SerializedFile::parse(&entry.data)?;
        let Some((&material_id, _)) = file
            .objects()
            .iter()
            .find(|(_, o)| o.class_id == ClassId::MATERIAL)
        else {
            continue;
        };
        let mut mat = file.read_tree(material_id)?;
        let ptr = main_ptr(&mut mat)?;
        let file_id = i32::try_from(ptr.get("m_FileID")?.as_i64()?)?;
        let pid = ptr.get("m_PathID")?.as_i64()?;
        if file_id == 0 {
            return Ok(MaterialMainTex {
                texture: pointed(bundle, &file, pid)?,
                material_id,
                file_id,
                cab,
                external: None,
            });
        }
        ensure!(file_id > 0, "无效的外链编号");
        let expected = leaf(
            &file
                .externals()
                .get(file_id as usize - 1)
                .context("外链 CAB 缺失")?
                .path,
        );
        for dep in ctx.deps.get(name).into_iter().flatten() {
            if !ctx.assets.get(dep).is_some_and(|a| a.path.is_file()) {
                continue;
            }
            let source = if use_original {
                load_original_bundle(ctx, dep)?
            } else {
                load_bundle(ctx, dep)?
            };
            for entry in source
                .files
                .iter()
                .filter(|e| e.is_serialized() && leaf(&e.name).eq_ignore_ascii_case(expected))
            {
                let other = SerializedFile::parse(&entry.data)?;
                if other.objects().contains_key(&pid) {
                    return Ok(MaterialMainTex {
                        texture: pointed(&source, &other, pid)?,
                        material_id,
                        file_id,
                        cab,
                        external: Some(other),
                    });
                }
            }
        }
        bail!("未定位到进化材质引用的主贴图 {expected}:{pid}")
    }
    bail!("未找到材质 {name}")
}

struct Target {
    cab: usize,
    texture: TextureRef,
    clone_from: Option<(i64, SerializedFile)>,
}
impl Target {
    fn find(
        ctx: &AtelierContext,
        name: &str,
        bundle: &BundleArchive,
        texture_name: &str,
        original: bool,
    ) -> Result<Self> {
        if name.starts_with(MATERIALS) {
            let mat = read_material_main_texture(ctx, name, bundle, original)?;
            Ok(Self {
                cab: mat.cab,
                texture: mat.texture,
                clone_from: mat.external.map(|file| (mat.material_id, file)),
            })
        } else {
            let (cab, texture) = named(bundle, texture_name)?;
            Ok(Self {
                cab,
                texture,
                clone_from: None,
            })
        }
    }
    fn save(mut self, bundle: &mut BundleArchive) -> Result<()> {
        let entry = &mut bundle.files[self.cab];
        let mut file = SerializedFile::parse(&entry.data)?;
        let t = &mut self.texture;
        if let Some((mid, source)) = self.clone_from {
            t.tree.get_mut("m_Name")?.set_str("Craft_MainTex")?;
            let id = file.append_object_from(&source, t.path_id, write_tree(&t.tree)?)?;
            let mut mat = file.read_tree(mid)?;
            let ptr = main_ptr(&mut mat)?;
            ptr.get_mut("m_FileID")?.set_i64(0)?;
            ptr.get_mut("m_PathID")?.set_i64(id)?;
            file.save_tree(mid, &mat)?;
        } else {
            file.save_tree(t.path_id, &t.tree)?;
        }
        entry.data = file.encode()?;
        Ok(())
    }
}
pub(crate) fn texture(
    ctx: &AtelierContext,
    name: &str,
    bundle: &BundleArchive,
    original: bool,
) -> Result<TextureRef> {
    Ok(Target::find(ctx, name, bundle, leaf(name), original)?.texture)
}
pub fn current_rgba(ctx: &AtelierContext, name: &str) -> Result<RgbaImage> {
    texture(ctx, name, &load_bundle(ctx, name)?, false)?.rgba()
}
pub fn original_rgba(ctx: &AtelierContext, name: &str) -> Result<RgbaImage> {
    texture(ctx, name, &load_original_bundle(ctx, name)?, true)?.rgba()
}

pub(crate) fn copy_face_to_material(
    ctx: &AtelierContext,
    name: &str,
    mut material: BundleArchive,
    face: &str,
    staged: &[u8],
) -> Result<Vec<u8>> {
    let donor = texture(ctx, face, &unpack(ctx, face, staged)?, false)?;
    let mut main = Target::find(ctx, name, &material, leaf(name), false)?;
    let (w, h) = (main.texture.meta.width, main.texture.meta.height);
    let mut image = donor.rgba()?;
    if image.dimensions() != (w, h) {
        image = atelier_tex::resize_lanczos3(&image, w, h)?;
    }
    main.texture.replace(&image, true, Some(&donor))?;
    main.save(&mut material)?;
    finish(ctx, name, material, [leaf(name)])
}

pub fn encode_texture_asset(
    ctx: &AtelierContext,
    name: &str,
    current_encrypted: &[u8],
    replacements: &[(String, Vec<u8>)],
    donor_asset: Option<&str>,
) -> Result<Vec<u8>> {
    encode_textures(
        ctx,
        name,
        current_encrypted,
        replacements,
        donor_asset,
        false,
    )
}

/// Keep the target bundle, sprite rectangle and asset IDs. Matching original
/// previews can reuse their compressed pixels without a lossy re-encode.
pub(crate) fn encode_home_preview(
    ctx: &AtelierContext,
    name: &str,
    base: &[u8],
    image: &RgbaImage,
    donor: Option<&TextureRef>,
) -> Result<Vec<u8>> {
    let mut bundle = unpack(ctx, name, base)?;
    let key = leaf(name);
    let mut target = Target::find(ctx, name, &bundle, key, true)?;
    let meta = target.texture.meta;
    let fitted;
    let image = if image.dimensions() == (meta.width, meta.height) {
        image
    } else {
        let w = f64::from(image.width());
        let h = f64::from(image.height());
        let aspect = f64::from(meta.width) / f64::from(meta.height);
        let x = (w - h * aspect).max(0.) * 0.5;
        let y = (h - w / aspect).max(0.) * 0.5;
        fitted = atelier_tex::crop_lanczos3(image, meta.width, meta.height, [x, y, w - x, h - y])?;
        &fitted
    };
    target.texture.replace(image, false, donor)?;
    target.save(&mut bundle)?;
    finish(ctx, name, bundle, [key])
}

pub(crate) fn import_texture_image(
    ctx: &AtelierContext,
    name: &str,
    current: &[u8],
    png: Vec<u8>,
) -> Result<Vec<u8>> {
    let portable = [
        TEXTURES,
        MATERIALS,
        "Card/Header/",
        "Card/IconCrest/",
        "UI/Emblem/",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix));
    encode_textures(
        ctx,
        name,
        current,
        &[(leaf(name).to_owned(), png)],
        None,
        portable,
    )
}

// An exported full image already covers the whole UV rectangle. A square
// texture can hold a portrait, and neither resolution nor aspect is fixed
// across games and earlier MODs. A named layer, atlas or mask is different.
fn portable_full_image(name: &str) -> bool {
    [
        TEXTURES,
        "Card/Header/log_",
        "Card/IconCrest/CRT_",
        "UI/Emblem/utx_tex_em_",
    ]
    .iter()
    .find_map(|prefix| name.strip_prefix(prefix))
    .or_else(|| name.strip_prefix(MATERIALS)?.strip_suffix("_M"))
    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

// Hand-cropped replacements must still match the editor's declared output.
fn card_face_layout(name: &str, source: (u32, u32), target: (u32, u32)) -> bool {
    let id = name.strip_prefix(TEXTURES).or_else(|| {
        name.strip_prefix(MATERIALS)
            .and_then(|s| s.strip_suffix("_M"))
    });
    if !id.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    let display = |size| matches!(size, (424, 512) | (848, 1024) | (1696, 2048));
    let storage = |(w, h)| w == h && matches!(h, 512 | 1024 | 2048);
    (display(source) && storage(target)) || (storage(source) && display(target))
}

fn fit_texture(
    image: RgbaImage,
    (width, height): (u32, u32),
    portable: bool,
    name: &str,
) -> Result<RgbaImage> {
    let (w, h) = image.dimensions();
    if (w, h) == (width, height) {
        return Ok(image);
    }
    // Other portable textures may differ by up to 1% due to rounding.
    let x = u64::from(w) * u64::from(height);
    let y = u64::from(h) * u64::from(width);
    ensure!(
        (portable && portable_full_image(name))
            || card_face_layout(name, (w, h), (width, height))
            || (portable && x.abs_diff(y).saturating_mul(100) <= x.max(y)),
        "裁切尺寸不匹配（{name}）：图片 {w}×{h}，游戏贴图 {width}×{height}。请按目标比例重新裁切。"
    );
    Ok(atelier_tex::resize_lanczos3(&image, width, height)?)
}

fn encode_textures(
    ctx: &AtelierContext,
    name: &str,
    current_encrypted: &[u8],
    replacements: &[(String, Vec<u8>)],
    donor_asset: Option<&str>,
    portable: bool,
) -> Result<Vec<u8>> {
    ensure!(!replacements.is_empty(), "缺少替换图");
    let card = name.starts_with(TEXTURES) || name.starts_with(MATERIALS);
    let mut bundle = unpack(ctx, name, current_encrypted)?;
    for (key, raw) in replacements {
        let mut target = Target::find(ctx, name, &bundle, key, false)?;
        let image = fit_texture(
            read_png(raw)?,
            (target.texture.meta.width, target.texture.meta.height),
            portable,
            name,
        )?;
        if replacements.len() == 1 {
            let path = original_path(ctx, name)?;
            if path != asset(ctx, name)?.path {
                let backup = fs::read(path)?;
                let original = unpack(ctx, name, &backup)?;
                if Target::find(ctx, name, &original, key, true)?
                    .texture
                    .rgba()?
                    == image
                {
                    return Ok(backup);
                }
            }
        }
        let donor = donor_asset
            .filter(|s| card && (s.starts_with(TEXTURES) || s.starts_with(MATERIALS)))
            .map(|s| texture(ctx, s, &load_bundle(ctx, s)?, false))
            .transpose()?;
        target.texture.replace(&image, card, donor.as_ref())?;
        target.save(&mut bundle)?;
    }
    finish(
        ctx,
        name,
        bundle,
        replacements.iter().map(|(key, _)| key.as_str()),
    )
}
pub(crate) fn encode_low(
    ctx: &AtelierContext,
    name: &str,
    current: &[u8],
    raw: &[u8],
    key: &str,
) -> Result<Vec<u8>> {
    let mut bundle = unpack(ctx, name, current)?;
    let mut target = Target::find(ctx, name, &bundle, key, false)?;
    let meta = target.texture.meta;
    let image = atelier_tex::resize_lanczos3(&read_png(raw)?, meta.width, meta.height)?;
    target.texture.replace(&image, true, None)?;
    target.save(&mut bundle)?;
    finish(ctx, name, bundle, [key])
}
fn finish<'a>(
    ctx: &AtelierContext,
    name: &str,
    bundle: BundleArchive,
    keys: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<u8>> {
    let packed = bundle.encode(BundleCompression::Lz4)?;
    drop(bundle);
    let check = BundleArchive::parse(&packed)?;
    for key in keys {
        let target = Target::find(ctx, name, &check, key, false)?;
        ensure!(target.clone_from.is_none(), "写回后主贴图仍为外链");
        target.texture.rgba()?;
    }
    crypt(ctx, name, &packed)
}

#[cfg(test)]
mod face_layout_tests {
    use super::*;

    #[test]
    fn face_coordinates_keep_the_full_frame_in_both_directions() {
        let name = format!("{TEXTURES}109311100");
        let art = RgbaImage::from_fn(848, 1024, |x, y| {
            image::Rgba([(x / 4) as u8, (y / 4) as u8, 80, 255])
        });
        let converted = fit_texture(art.clone(), (1024, 1024), false, &name).unwrap();
        assert_eq!(converted.dimensions(), (1024, 1024));
        let restored = fit_texture(converted, (848, 1024), true, &name).unwrap();
        for (x, y) in [(0, 0), (847, 0), (424, 512), (0, 1023), (847, 1023)] {
            for (a, b) in restored[(x, y)].0.into_iter().zip(art[(x, y)].0) {
                assert!(a.abs_diff(b) <= 1);
            }
        }
    }

    #[test]
    fn only_recognized_card_layouts_are_converted() {
        for name in [
            format!("{TEXTURES}109311100"),
            format!("{MATERIALS}109311101_M"),
        ] {
            for size in [512, 1024, 2048] {
                for src in [(424, 512), (848, 1024), (1696, 2048)] {
                    assert!(card_face_layout(&name, src, (size, size)));
                }
            }
            assert!(fit_texture(RgbaImage::new(700, 1024), (1024, 1024), false, &name).is_err());
        }
        for name in [
            "Card/Header/log_109311100_layer",
            "UI/Emblem/109311100",
            "Card/IconCrest/109311100",
            "Card/Materials/109311100_mask",
            "Assets/_Wizard2Resources/Card/Textures/test",
            "Scenes/BGb00001_Reduction",
        ] {
            for portable in [false, true] {
                assert!(
                    fit_texture(RgbaImage::new(848, 1024), (1024, 1024), portable, name).is_err()
                );
            }
        }
    }

    #[test]
    fn downloaded_faces_resize_to_the_actual_target_without_trimming() {
        for (id, w, h) in [("900611100", 570, 689), ("103741200", 762, 923)] {
            let name = format!("{TEXTURES}{id}");
            let img = RgbaImage::from_fn(w, h, |x, y| {
                image::Rgba([
                    (255 * x / (w - 1)) as u8,
                    (255 * y / (h - 1)) as u8,
                    60,
                    255,
                ])
            });
            assert!(fit_texture(img.clone(), (1024, 1024), false, &name).is_err());
            let out = fit_texture(img, (1024, 1024), true, &name).unwrap();
            assert_eq!(out.dimensions(), (1024, 1024));
            for (x, y) in [(0, 0), (1023, 0), (0, 1023), (1023, 1023), (512, 512)] {
                let p = out[(x, y)].0;
                assert!(p[0].abs_diff((255 * x / 1023) as u8) <= 1);
                assert!(p[1].abs_diff((255 * y / 1023) as u8) <= 1);
            }
        }
    }

    #[test]
    fn only_portable_images_with_whole_resource_ids_can_change_aspect() {
        for name in [
            format!("{TEXTURES}104741200"),
            format!("{MATERIALS}104741210_M"),
            "Card/Header/log_104741200".into(),
            "Card/IconCrest/CRT_104741200".into(),
            "UI/Emblem/utx_tex_em_104741200".into(),
        ] {
            for target in [(131, 197), (177, 177), (256, 64)] {
                let image = RgbaImage::new(153, 204);
                assert!(fit_texture(image.clone(), target, false, &name).is_err());
                assert_eq!(
                    fit_texture(image, target, true, &name)
                        .unwrap()
                        .dimensions(),
                    target
                );
            }
        }
        for name in [
            format!("{TEXTURES}104741200_front"),
            format!("{MATERIALS}104741210_mask"),
            "Card/Header/log_104741200_mask".into(),
            "Card/IconCrest/CRT_".into(),
            "Scenes/BGb00001_Reduction".into(),
        ] {
            assert!(fit_texture(RgbaImage::new(153, 204), (256, 64), true, &name).is_err());
        }
    }
}
