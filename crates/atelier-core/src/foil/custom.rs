//! A recipe is portable. Only short names from the local foil catalogue are accepted.
//! The generated mask is private to this material and carries its recipe for re-edit/export.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

const FOLDER: &str = "Card/Common/Foil/Textures/";
pub(super) const TAG: &str = "AtelierFoil1:";
const WIDTH: usize = 424;
const HEIGHT: usize = 512;
const MASK_BYTES: usize = WIDTH * HEIGHT / 8;
const RECIPE_BYTES: usize = 327_680;
const PRESETS_BYTES: usize = 16 << 20;
const GROUPS: [&str; 3] = ["Back", "Middle", "Front"];

// Unity converts serialized Color RGB from sRGB to linear before the foil
// shader doubles it. Alpha is a scalar, and never goes through this transfer.
fn material_rgb(channel: u8, gain: f32) -> f32 {
    let linear = channel as f32 * gain / 510.0;
    if linear <= 0.0031308 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn shader_rgb(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

// Version-specific fields may be absent, but explicit null is not a mask or a set.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recipe {
    v: u8,
    layers: Vec<Paint>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    mask: Option<Mask>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    masks: Option<Vec<Mask>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Paint {
    tex: String,
    tint: String,
    alpha: f32,
    blend: u8,
    motion: u8,
    scale: [f32; 2],
    offset: [f32; 2],
    u: f32,
    v: f32,
    angle: f32,
    fixed: f32,
    rotation: f32,
    spiral: f32,
    flash: bool,
    speed: f32,
    min: f32,
    max: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axis: Option<[f32; 2]>,
    // Missing on recipes made before layer targeting. They used a global mask.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    masked: Option<bool>,
    #[serde(
        default,
        rename = "maskSet",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    mask_set: Option<u8>,
}

impl Paint {
    fn displacement(&self) -> bool {
        let id = self.tex.strip_prefix("nt_").unwrap_or(&self.tex);
        id == "tx_foil_distortion" || id.starts_with("tx_foil_distortion_")
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Mask {
    kind: u8,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    feather: f32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    bits: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    invert: bool,
    #[serde(skip)]
    bitmap: Vec<u8>,
}

// A 424 x 512, top-down, MSB-first bitmap. All three clients round after
// each pass and extend edge pixels so feathering never darkens a full mask.
fn soften(data: &mut Vec<u8>, radius: usize) {
    if radius == 0 {
        return;
    }
    let mut work = vec![0u8; data.len()];
    for (width, rows, step, stride) in
        [(WIDTH, HEIGHT, 1, WIDTH), (HEIGHT, WIDTH, WIDTH, 1)].repeat(2)
    {
        for row in 0..rows {
            let base = row * stride;
            let at = |x: usize| data[base + x.min(width - 1) * step] as usize;
            let mut sum = at(0) * radius + (0..=radius).map(at).sum::<usize>();
            for x in 0..width {
                work[base + x * step] = ((sum + radius) / (2 * radius + 1)) as u8;
                sum = sum + at(x + radius + 1) - at(x.saturating_sub(radius));
            }
        }
        std::mem::swap(data, &mut work);
    }
}

fn valid(id: &str) -> bool {
    (id.starts_with("tx_foil_") || id.starts_with("nt_tx_foil_"))
        && id.len() <= 96
        && id.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

pub fn library(ctx: &AtelierContext) -> Vec<&str> {
    let mut list: Vec<_> = ctx
        .assets
        .iter()
        .filter_map(|(key, asset)| {
            let id = key.strip_prefix(FOLDER)?;
            (valid(id) && asset.path.is_file()).then_some(id)
        })
        .collect();
    list.sort_unstable();
    list
}

fn texture(ctx: &AtelierContext, id: &str) -> Result<(BundleArchive, usize, i64)> {
    ensure!(valid(id), "无效的闪卡素材名");
    let bundle = load_original_bundle(ctx, &format!("{FOLDER}{id}"))
        .with_context(|| format!("本地缺少闪卡素材 {id}"))?;
    let mut found = None;
    for (index, cab) in cabs(&bundle) {
        let file = SerializedFile::parse(&cab.data)?;
        let textures = ids(&file, ClassId::TEXTURE_2D);
        if let Some(&path) = textures.first() {
            ensure!(textures.len() == 1 && found.is_none(), "素材包含多个贴图");
            found = Some((index, path));
        }
    }
    let (index, path) = found.context("素材缺少贴图")?;
    Ok((bundle, index, path))
}

pub fn image(ctx: &AtelierContext, id: &str) -> Result<RgbaImage> {
    let (bundle, cab, path) = texture(ctx, id)?;
    let file = SerializedFile::parse(&bundle.files[cab].data)?;
    TextureRef::read(&bundle, path, file.read_tree(path)?)?.rgba()
}

struct Layout<'a> {
    paint: [Option<&'a Paint>; 12],
    channels: [[u8; 4]; 2],
}

impl Mask {
    fn validate(&mut self) -> Result<()> {
        if self.kind == 4 {
            ensure!(
                self.bits.len() == MASK_BYTES.div_ceil(3) * 4,
                "手绘蒙版大小无效"
            );
            self.bitmap = STANDARD.decode(&self.bits).context("手绘蒙版内容无效")?;
            ensure!(self.bitmap.len() == MASK_BYTES, "手绘蒙版长度无效");
        } else {
            ensure!(self.bits.is_empty(), "非手绘蒙版含有笔迹");
        }
        let unit = |n| (0.0..=1.0).contains(&n);
        ensure!(
            self.kind <= 4
                && unit(self.x)
                && unit(self.y)
                && unit(self.feather)
                && [self.w, self.h].iter().all(|n| (0.05..=2.0).contains(n)),
            "闪卡范围参数越界"
        );
        Ok(())
    }

    fn raster(&self, width: usize, height: usize) -> Vec<u8> {
        let mut data = if self.kind == 4 {
            let mut data = (0..WIDTH * HEIGHT)
                .map(|i| {
                    if self.bitmap[i / 8] & (128 >> (i % 8)) != 0 {
                        255
                    } else {
                        0
                    }
                })
                .collect();
            soften(&mut data, (self.feather * 24.).round() as usize);
            data
        } else if self.kind == 0 {
            vec![255; width * height]
        } else {
            (0..width * height)
                .map(|i| {
                    let x = ((i % width) as f32 / (width - 1) as f32 - self.x) * 2.0 / self.w;
                    let y = ((i / width) as f32 / (height - 1) as f32 - self.y) * 2.0 / self.h;
                    let radius = if self.kind == 3 { y.abs() } else { x.hypot(y) };
                    let t = ((1.0 - radius) / self.feather.max(0.001)).clamp(0.0, 1.0);
                    let fill = t * t * (3.0 - 2.0 * t);
                    (255.0 * if self.kind == 2 { 1.0 - fill } else { fill }).round() as u8
                })
                .collect()
        };
        if self.invert {
            data.iter_mut().for_each(|v| *v = 255 - *v);
        }
        data
    }
}

impl Recipe {
    pub(super) fn parse(json: &str) -> Result<Self> {
        Self::from_wire(json).map(|(recipe, _)| recipe)
    }
    pub(super) fn from_wire(raw: &str) -> Result<(Self, Cow<'_, str>)> {
        let (recipe, json) = Self::editor_state(raw)?;
        recipe.layout()?;
        Ok((recipe, json))
    }
    // An edit in progress may still need its layers reordered to fit the final material.
    fn editor_state(raw: &str) -> Result<(Self, Cow<'_, str>)> {
        // Android's JSONObject can escape every slash in a solid brush stroke.
        // Bound the wire input before unescaping, then count actual JSON bytes.
        ensure!(raw.len() <= 2 * RECIPE_BYTES, "闪卡配方过长");
        let json = if raw.contains(r"\/") {
            Cow::Owned(raw.replace(r"\/", "/"))
        } else {
            Cow::Borrowed(raw)
        };
        ensure!(json.len() <= RECIPE_BYTES, "闪卡配方过长");
        let mut recipe: Self = serde_json::from_str(&json).context("闪卡配方格式不正确")?;
        ensure!(
            (1..=12).contains(&recipe.layers.len()),
            "需要 1 至 12 层闪卡素材"
        );
        let masks = match (recipe.v, &mut recipe.mask, &mut recipe.masks) {
            (1, Some(mask), None) => std::slice::from_mut(mask),
            (2, None, Some(masks)) if (1..=8).contains(&masks.len()) => masks.as_mut_slice(),
            _ => anyhow::bail!("闪卡配方版本与蒙版不匹配，多蒙版配方需要 1 至 8 个蒙版"),
        };
        for mask in masks.iter_mut() {
            mask.validate()?;
        }
        ensure!(
            recipe.layers.iter().filter(|l| l.displacement()).count() <= 2,
            "游戏材质最多支持两层扰动"
        );
        let unit = |n| (0.0..=1.0).contains(&n);
        for l in &recipe.layers {
            ensure!(
                match recipe.v {
                    1 => l.mask_set.is_none(),
                    _ =>
                        l.masked.is_none()
                            && l.mask_set
                                .is_some_and(|set| u16::from(set) < (1u16 << masks.len())),
                },
                "闪卡图层蒙版选择无效"
            );
            ensure!(valid(&l.tex), "无效的闪卡素材名");
            ensure!(
                l.tint.len() == 7
                    && l.tint.starts_with('#')
                    && l.tint[1..].bytes().all(|b| b.is_ascii_hexdigit()),
                "无效的闪卡颜色"
            );
            ensure!(
                l.axis.unwrap_or([1., 1.]).iter().all(|a| a.abs() <= 1.)
                    && unit(l.alpha)
                    && unit(l.min)
                    && unit(l.max)
                    && l.min <= l.max
                    && (1..=3).contains(&l.blend)
                    && (1..=4).contains(&l.motion)
                    && (0.0..=8.0).contains(&l.speed)
                    && l.angle.abs() <= 360.0
                    && l.fixed.abs() <= 360.0
                    && l.scale.iter().all(|n| (0.05..=12.0).contains(n))
                    && [l.u, l.v, l.rotation, l.spiral, l.offset[0], l.offset[1]]
                        .iter()
                        .all(|n| n.abs() <= 4.0),
                "闪卡图层参数越界"
            );
        }
        Ok((recipe, json))
    }
    // Each pair of paint slots shares one channel. Slots 1/2 sample the
    // primary texture, slots 3/4 the secondary. Blue belongs to displacement.
    fn layout<'a>(&'a self) -> Result<Layout<'a>> {
        let maps: Vec<_> = self.layers.iter().filter(|l| l.displacement()).collect();
        let mut paint: Vec<_> = self.layers.iter().filter(|l| !l.displacement()).collect();
        let set = |l: &Paint| {
            l.mask_set.unwrap_or_else(|| {
                u8::from(
                    self.mask.as_ref().is_some_and(|m| m.kind == 0 && !m.invert)
                        || l.masked.unwrap_or(true),
                )
            })
        };
        let assign = |order: &[&'a Paint]| -> Option<Layout<'a>> {
            let mut layout = Layout {
                paint: [None; 12],
                channels: [[0; 4]; 2],
            };
            for (i, map) in maps.iter().enumerate() {
                layout.channels[i][2] = set(map);
            }
            let mut i = 0;
            for &layer in order {
                if i % 2 == 1 && set(layout.paint[i - 1]?) != set(layer) {
                    i += 1;
                }
                if maps.len() == 2 && i == 6 {
                    i = 8;
                }
                if i >= 12 {
                    return None;
                }
                layout.paint[i] = Some(layer);
                layout.channels[i / 2 % 2][[1, 3, 0][i / 4]] = set(layer);
                i += 1;
            }
            Some(layout)
        };
        if let Some(layout) = assign(&paint) {
            return Ok(layout);
        }
        // Only re-group additions and subtractions within the same alpha pass.
        for run in paint.split_mut(|l| l.blend == 3) {
            run.sort_by_key(|l| std::cmp::Reverse(set(l)));
        }
        assign(&paint).context("这组蒙版超出游戏通道上限，请将同一蒙版范围的图层相邻排列或减少一层")
    }
    fn render(&self, channels: [u8; 4]) -> RgbaImage {
        let masks = self.masks.as_deref().unwrap_or(self.mask.as_slice());
        let (width, height) = if masks.iter().any(|m| m.kind == 4) {
            (WIDTH, HEIGHT)
        } else {
            (128, 128)
        };
        // Zero selects the entire card and is also the neutral value for unused slots.
        let blank = Rgba(channels.map(|set| if set == 0 { 255 } else { 0 }));
        let mut image = RgbaImage::from_pixel(width as u32, height as u32, blank);
        let used = channels.iter().fold(0, |bits, set| bits | set);
        for (i, mask) in masks.iter().enumerate() {
            if used & (1 << i) == 0 {
                continue;
            }
            // Soften and invert each individual mask before taking the union.
            let coverage = mask.raster(width, height);
            for (channel, &set) in channels.iter().enumerate() {
                if set & (1 << i) == 0 {
                    continue;
                }
                for (dst, &src) in image.as_mut()[channel..]
                    .iter_mut()
                    .step_by(4)
                    .zip(&coverage)
                {
                    *dst = (*dst).max(src);
                }
            }
        }
        image
    }
    #[cfg(test)]
    fn mask(&self) -> RgbaImage {
        self.render([1; 4])
    }
    // Two distortion maps plus twelve colour maps and three fixed samplers
    // exceed GLES's 16-unit limit. The shipped 10-colour variant omits Middle3/4.
    pub(super) fn select_variant(&self, tree: &mut TreeValue) -> Result<()> {
        let dual = self.layers.iter().filter(|l| l.displacement()).count() == 2;
        let keys = tree.get_mut("m_ValidKeywords")?.array_elements_mut()?;
        let flag = if dual {
            "USE_DISTORTION2"
        } else {
            "USE_MIDDLE3_4"
        };
        let mut extra = keys.first().context("闪卡模板没有着色器参数")?.clone();
        extra.set_str(flag)?;
        keys.retain(|v| !matches!(v.as_str(), Ok("USE_MIDDLE3_4" | "USE_DISTORTION2")));
        keys.push(extra);
        Ok(())
    }
    // Disable *all* unused maps. Leaving a template pointer active can introduce
    // an untracked external dependency on the original card's particle resources.
    pub(super) fn configure(
        &self,
        ctx: &AtelierContext,
        dst: &mut SerializedFile,
        props: &mut TreeValue,
        action: &FoilAction,
    ) -> Result<BTreeMap<String, i64>> {
        let mut floats = BTreeMap::new();
        let mut colors = BTreeMap::new();
        let mut layers = BTreeMap::new();
        let layout = self.layout()?;
        let maps: Vec<_> = self.layers.iter().filter(|l| l.displacement()).collect();
        for (idx, l) in maps.iter().enumerate() {
            let key = format!("Distortion{}", idx + 1);
            layers.insert(format!("_{key}Tex"), *l);
            let axis = l.axis.unwrap_or([1., 1.]);
            for (name, value) in [
                ("ScrollU", l.u),
                ("ScrollV", l.v),
                ("ScrollAngle", l.angle),
                ("Rotate", l.rotation),
                ("Spiral", l.spiral),
                ("FlashMin", l.min),
                ("FlashMax", l.max),
                ("FlashSpeed", l.speed),
                ("IntensityU", l.alpha * 0.08 * axis[0]),
                ("IntensityV", l.alpha * 0.08 * axis[1]),
            ] {
                floats.insert(format!("_{key}{name}"), value);
            }
            for (name, value, base) in [
                ("MoveType", l.motion as f32, 2.),
                ("Flash", u8::from(l.flash) as f32, 0.),
            ] {
                floats.insert(format!("_{key}_{name}"), value);
                floats.insert(format!("_Flag{key}{name}"), value - base);
            }
        }
        for i in 0..12 {
            let key = format!("{}{}", GROUPS[i / 4], 1 + i % 4);
            let l = layout.paint[i];
            let mut color = [0.; 4];
            if let Some(l) = l {
                let gain = if l.blend == 3 { 1. } else { l.alpha };
                for (j, component) in color[..3].iter_mut().enumerate() {
                    let channel = u8::from_str_radix(&l.tint[1 + 2 * j..3 + 2 * j], 16)?;
                    *component = material_rgb(channel, gain);
                }
                color[3] = l.alpha;
                layers.insert(format!("_{key}Tex"), l);
                for (name, value) in [
                    ("ScrollU", l.u),
                    ("ScrollV", l.v),
                    ("ScrollAngle", l.angle),
                    ("Rotate", l.rotation),
                    ("FixedRotate", l.fixed.to_radians()),
                    ("Spiral", l.spiral),
                    ("FlashMin", l.min),
                    ("FlashMax", l.max),
                    ("FlashSpeed", l.speed),
                ] {
                    floats.insert(format!("_{key}{name}"), value);
                }
            }
            colors.insert(format!("_{key}Color"), color);
            colors.insert(format!("_{key}ColorSub"), [0.; 4]);
            for (name, value, base) in [
                ("ColorType", 1., 2.),
                ("Distortion", 0., 0.),
                (
                    "Flash",
                    if l.is_some_and(|l| l.flash) { 1. } else { 0. },
                    0.,
                ),
                ("MoveType", l.map_or(1., |l| l.motion as f32), 2.),
                ("RenderType", l.map_or(1., |l| l.blend as f32), 2.),
            ] {
                floats.insert(format!("_{key}_{name}"), value);
                floats.insert(format!("_Flag{key}{name}"), value - base);
            }
        }
        for pair in props.get_mut("m_Floats")?.array_elements_mut()? {
            let key = pair.get("first")?.as_str()?;
            let value = floats
                .get(key)
                .copied()
                .or_else(|| key.contains("Intensity").then_some(0.));
            if let Some(v) = value {
                pair.get_mut("second")?.set_f32(v)?;
            }
        }
        for pair in props.get_mut("m_Colors")?.array_elements_mut()? {
            if let Some(color) = colors.get(pair.get("first")?.as_str()?) {
                for (axis, c) in ["r", "g", "b", "a"].into_iter().zip(color) {
                    pair.get_mut("second")?.get_mut(axis)?.set_f32(*c)?;
                }
            }
        }
        let mut embedded = BTreeMap::new();
        let mut mask = 0u8;
        let mut template = None;
        for pair in props.get("m_TexEnvs")?.array_elements()? {
            if pair.get("first")?.as_str()? == "_MaskTex" {
                template = Some(ptr(pair.get("second")?.get("m_Texture")?)?);
            }
        }
        let template = template.filter(|p| p.1 != 0).context("闪卡模板缺少蒙版")?;
        for pair in props.get_mut("m_TexEnvs")?.array_elements_mut()? {
            let key = pair.get("first")?.as_str()?.to_owned();
            let env = pair.get_mut("second")?;
            if key == "_MainTex" {
                continue;
            }
            if matches!(key.as_str(), "_MaskTex" | "_MaskTexSub") {
                mask |= if key == "_MaskTex" { 1 } else { 2 };
                set_ptr(env.get_mut("m_Texture")?, template)?;
                continue;
            }
            let Some(l) = layers.remove(&key) else {
                set_ptr(env.get_mut("m_Texture")?, (0, 0))?;
                continue;
            };
            let path = if let Some(&n) = embedded.get(&l.tex) {
                n
            } else {
                let (bundle, cab, id) = texture(ctx, &l.tex)?;
                let local = embed_texture(dst, &bundle, cab, id, action, &key)?;
                embedded.insert(l.tex.clone(), local);
                local
            };
            set_ptr(env.get_mut("m_Texture")?, (0, path))?;
            for (field, pair) in [("m_Scale", l.scale), ("m_Offset", l.offset)] {
                for (axis, n) in ["x", "y"].into_iter().zip(pair) {
                    env.get_mut(field)?.get_mut(axis)?.set_f32(n)?;
                }
            }
        }
        ensure!(
            layers.is_empty() && mask == 3,
            "游戏材质缺少配方所需的图层或蒙版"
        );
        Ok(embedded)
    }
}
pub(super) fn marked_mask(tex: &mut TextureRef, json: &str, sub: bool) -> Result<RgbaImage> {
    let (parsed, json) = Recipe::from_wire(json)?;
    tex.tree.get_mut("m_Name")?.set_str(&if sub {
        "AtelierMaskSub".into()
    } else {
        format!("{TAG}{json}")
    })?;
    tex.meta.mip_count = 1;
    tex.meta.format = atelier_tex::TextureFormat::Rgba32;
    let channels = parsed.layout()?.channels[usize::from(sub)];
    Ok(parsed.render(channels))
}
pub fn installed(ctx: &AtelierContext, art: &str) -> Result<Option<String>> {
    let m = Material::load(load_bundle(ctx, &name(ctx, art)?)?)?;
    material_mode(&m)
}

pub(super) fn material_mode(m: &Material) -> Result<Option<String>> {
    for pair in m
        .tree
        .get("m_SavedProperties")?
        .get("m_TexEnvs")?
        .array_elements()?
    {
        if pair.get("first")?.as_str()? != "_MaskTex" {
            continue;
        }
        let (fid, id) = ptr(pair.get("second")?.get("m_Texture")?)?;
        if fid == 0 && id != 0 {
            let mask = m.file.read_tree(id)?;
            if let Some(json) = mask.get("m_Name")?.as_str()?.strip_prefix(TAG) {
                let (_, json) = Recipe::from_wire(json)?;
                return Ok(Some(format!("custom:{json}")));
            }
        }
    }
    Ok(None)
}

// Per-profile, per-card and per-art recovery data never enters exports or user presets.
fn recovery(ctx: &AtelierContext, req: &serde_json::Value) -> Result<Vec<u8>> {
    use serde_json::{json, to_vec};
    ensure!(
        req["server"] == json!(ctx.server),
        "区服已切换，请重新打开闪卡编辑器"
    );
    let card = req["card"].as_str().context("缺少卡牌编号")?;
    let art = req["art"].as_str().context("缺少卡面编号")?;
    ensure!(
        [card, art]
            .iter()
            .all(|id| (1..=16).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit())),
        "闪卡恢复编号无效"
    );
    let path = ctx
        .data_dir
        .join("foil-recovery")
        .join(format!("{card}-{art}.json"));
    crate::backup::reject_links(&path)?;
    match req["op"].as_str() {
        Some("load") => {
            if path.try_exists()? {
                ensure!(
                    fs::metadata(&path)?.len() <= RECIPE_BYTES as u64,
                    "闪卡恢复文件过大"
                );
                let raw = fs::read_to_string(&path)?;
                return Ok(to_vec(&json!({"mode": format!("custom:{raw}")}))?);
            }
        }
        Some("save") => {
            let raw = req["mode"]
                .as_str()
                .and_then(|s| s.strip_prefix("custom:"))
                .context("缺少自定义闪卡配方")?;
            let (_, data) = Recipe::editor_state(raw)?;
            crate::transaction::atomic_write(&path, data.as_bytes())?;
        }
        Some("clear") => {
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
        }
        _ => anyhow::bail!("无效的闪卡恢复操作"),
    }
    Ok(b"{}".to_vec())
}

// Presets belong to the installation, not a game install or a card. A name
// is only ever a JSON key, never a file path. Reject stale overwrites.
pub fn presets(ctx: &AtelierContext, req: &serde_json::Value) -> Result<Vec<u8>> {
    use serde_json::{json, to_vec};
    if req["action"] == "recovery" {
        return recovery(ctx, req);
    }
    let path = ctx.base_data.join("foil-presets.json");
    crate::backup::reject_links(&path)?;
    let mut rows: BTreeMap<String, String> = if path.exists() {
        ensure!(
            fs::metadata(&path)?.len() <= PRESETS_BYTES as u64,
            "预设文件过大"
        );
        serde_json::from_slice(&fs::read(&path)?).context("预设文件损坏，已保留原件")?
    } else {
        BTreeMap::new()
    };
    let action = req["action"].as_str().context("缺少预设操作")?;
    if action != "list" {
        let read_name = |field: &str| -> Result<String> {
            let name = req[field].as_str().unwrap_or("").trim();
            ensure!(
                (1..=40).contains(&name.chars().count()) && !name.chars().any(char::is_control),
                "预设名称须为 1 至 40 个字符"
            );
            Ok(name.to_string())
        };
        let name = read_name("name")?;
        ensure!(
            rows.get(&name).map(String::as_str) == req["expected"].as_str(),
            "预设已变动，请重新打开预设库"
        );
        match action {
            "save" => {
                ensure!(
                    rows.len() < 256 || rows.contains_key(&name),
                    "最多保存 256 个预设"
                );
                let mode = req["mode"].as_str().context("缺少配方")?;
                let recipe =
                    Recipe::parse(mode.strip_prefix("custom:").context("需要自定义闪卡配方")?)?;
                let normalized = serde_json::to_string(&recipe)?;
                ensure!(normalized.len() <= RECIPE_BYTES, "闪卡配方过长");
                rows.insert(name, format!("custom:{normalized}"));
            }
            "remove" => {
                rows.remove(&name).context("找不到预设")?;
            }
            "rename" => {
                let dest = read_name("newName")?;
                ensure!(!rows.contains_key(&dest), "同名预设已存在");
                let mode = rows.remove(&name).context("找不到预设")?;
                rows.insert(dest, mode);
            }
            _ => anyhow::bail!("无效预设操作"),
        }
        let encoded = to_vec(&rows)?;
        ensure!(
            encoded.len() <= PRESETS_BYTES,
            "预设文件过大，请先删除部分预设"
        );
        crate::transaction::atomic_write(&path, &encoded)?;
    }
    Ok(to_vec(&json!({"presets":rows}))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn unity_color_roundtrip_preserves_white_and_colored_glow() {
        assert!((material_rgb(255, 1.) - 0.735357).abs() < 1e-6);
        for gain in [0., 0.001, 0.25, 0.82, 0.84, 1.] {
            for channel in 0..=255 {
                let value = shader_rgb(material_rgb(channel, gain)) * 2.;
                assert!((value - channel as f32 * gain / 255.).abs() < 1e-6);
            }
        }
    }

    fn sample() -> Value {
        json!({"v":1,"mask":{"kind":1,"x":0.5,"y":0.5,"w":0.9,"h":1.1,"feather":0.2},
            "layers":[{"tex":"tx_foil_test","tint":"#75CEf0","alpha":0.7,"blend":1,
                "motion":1,"scale":[1,1],"offset":[0,0],"u":0.1,"v":-0.1,"angle":30,
                "fixed":0,"rotation":0.1,"spiral":0.2,"flash":true,"speed":0.6,"min":0.1,"max":1}]})
    }

    fn multiple(count: usize, sets: &[u8]) -> Value {
        let old = sample();
        let layers: Vec<_> = sets
            .iter()
            .enumerate()
            .map(|(index, set)| {
                let mut layer = old["layers"][0].clone();
                layer["maskSet"] = json!(set);
                layer["tex"] = json!(format!("tx_foil_test_{index}"));
                layer
            })
            .collect();
        json!({"v":2, "masks":vec![old["mask"].clone(); count], "layers":layers})
    }

    fn painted(index: usize) -> Value {
        let mut bits = vec![0; MASK_BYTES];
        bits[..MASK_BYTES / 2].fill(255);
        bits[MASK_BYTES / 2 + index] = 128;
        json!({"kind":4,"x":0.5,"y":0.5,"w":1,"h":1,"feather":0.5,
               "bits":STANDARD.encode(bits),"invert":!index.is_multiple_of(2)})
    }

    #[test]
    fn versioned_masks_reject_missing_unknown_and_mixed_fields() {
        let good = multiple(2, &[0, 1, 2, 3]);
        let valid = |v: &Value| Recipe::parse(&v.to_string()).is_ok();
        assert!(valid(&good));
        for set in [
            json!(null),
            json!(4),
            json!(-1),
            json!(0.5),
            json!("2"),
            json!(256),
        ] {
            let mut v = good.clone();
            v["layers"][0]["maskSet"] = set;
            assert!(!valid(&v));
        }
        for count in [0, 9] {
            assert!(!valid(&multiple(count, &[0])));
        }
        let mut mixed = good.clone();
        mixed["layers"][0]["masked"] = json!(false);
        assert!(!valid(&mixed));
        let mut missing = good.clone();
        missing["layers"][0]
            .as_object_mut()
            .unwrap()
            .remove("maskSet");
        assert!(!valid(&missing));
        let mut wrong = good.clone();
        wrong["mask"] = sample()["mask"].clone();
        assert!(!valid(&wrong));
        let mut legacy = sample();
        legacy["layers"][0]["masked"] = json!(false);
        assert!(valid(&legacy));
        legacy["layers"][0]["maskSet"] = json!(0);
        assert!(!valid(&legacy));
        let mut invalid = multiple(2, &[1]);
        invalid["masks"][1]["kind"] = json!(4);
        assert!(!valid(&invalid)); // Even an unused mask must be safe to edit later.
    }

    #[test]
    fn packed_channels_union_after_inversion_and_feathering() {
        let mut v = multiple(2, &[1, 2, 3, 0, 2, 1]);
        v["layers"][4]["tex"] = json!("tx_foil_distortion");
        v["layers"][5]["tex"] = json!("nt_tx_foil_distortion_line");
        let shapes = Recipe::parse(&v.to_string()).unwrap();
        assert_eq!(shapes.render([1, 2, 3, 0]).dimensions(), (128, 128));
        v["masks"][0] = painted(1);
        let r = Recipe::parse(&v.to_string()).unwrap();
        let channels = r.layout().unwrap().channels;
        assert_eq!(channels, [[0, 1, 2, 3], [0, 2, 1, 0]]);
        let [a, b] = channels.map(|set| r.render(set));
        assert_eq!(a.dimensions(), (424, 512));
        assert_eq!(b.dimensions(), (424, 512));
        assert!(a[(0, 0)][1] == 0 && a[(0, 511)][1] == 255);
        assert!((1..255).contains(&a[(0, 256)][1]));
        assert_eq!(a[(211, 255)][2], 255);
        assert_eq!(a[(0, 0)][2], 0);
        for (p, q) in a.pixels().zip(b.pixels()) {
            assert_eq!(p[0], 255);
            assert_eq!(p[3], p[1].max(p[2]));
            assert_eq!(q.0, [255, p[2], p[1], 255]);
        }
    }

    #[test]
    fn mask_layout_preserves_order_then_regroups_only_within_alpha_passes() {
        let order = |v: &Value| -> Result<Vec<String>> {
            let r = Recipe::parse(&v.to_string())?;
            Ok(r.layout()?
                .paint
                .iter()
                .flatten()
                .map(|l| l.tex.clone())
                .collect())
        };
        let names = |indices: &[u8]| {
            indices
                .iter()
                .map(|i| format!("tx_foil_test_{i}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            order(&multiple(2, &[1, 2, 1, 2])).unwrap(),
            names(&[0, 1, 2, 3])
        );
        let mut v = multiple(3, &[1, 2, 1, 2, 0, 3, 4, 3, 4]);
        v["layers"][4]["blend"] = json!(3);
        assert_eq!(order(&v).unwrap(), names(&[1, 3, 0, 2, 4, 6, 8, 5, 7]));
        assert!(order(&multiple(3, &[1, 2, 3, 4, 5, 6, 7])).is_err());
        let mut blocked = multiple(3, &[1, 2, 1, 2, 1, 2, 1]);
        for i in [1, 3, 5] {
            blocked["layers"][i]["blend"] = json!(3);
        }
        assert!(order(&blocked).is_err());
        let mut dual = multiple(3, &[1, 2, 3, 4, 5, 6, 7, 0]);
        dual["layers"][0]["tex"] = json!("tx_foil_distortion");
        dual["layers"][1]["tex"] = json!("tx_foil_distortion_line");
        assert!(order(&dual).is_err());
        dual["layers"].as_array_mut().unwrap().pop();
        let r = Recipe::parse(&dual.to_string()).unwrap();
        assert_eq!(r.layout().unwrap().channels, [[6, 3, 1, 5], [7, 4, 2, 0]]);
    }

    #[test]
    fn interrupted_editor_restores_only_the_same_art_and_profile() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let open = || AtelierContext::open(tmp.path().into(), vec![]);
        let mut recipe = multiple(8, &[128, 255, 0]);
        recipe["masks"] = json!((0..8).map(painted).collect::<Vec<_>>());
        let mode = format!("custom:{recipe}");
        let mut req = json!({"action":"recovery","server":"cn","op":"save",
            "card":"11064120","art":"110641201","mode":mode});
        presets(&open()?, &req)?;
        req["mode"] = json!("custom:{}");
        assert!(presets(&open()?, &req).is_err());
        req["op"] = json!("load");
        let read =
            |r: &Value| -> Result<Value> { Ok(serde_json::from_slice(&presets(&open()?, r)?)?) };
        assert_eq!(read(&req)?["mode"], mode);
        req["art"] = json!("110641200");
        assert!(read(&req)?["mode"].is_null());
        req["art"] = json!("../x");
        assert!(read(&req).is_err());
        req["art"] = json!("110641201");
        req["server"] = json!("global");
        assert!(read(&req).is_err());
        req["server"] = json!("cn");
        req["op"] = json!("clear");
        presets(&open()?, &req)?;
        req["op"] = json!("load");
        assert!(read(&req)?["mode"].is_null());
        Ok(())
    }

    #[test]
    fn eight_painted_masks_survive_preset_and_action_round_trip() -> Result<()> {
        let mut v = multiple(8, &[128, 255, 0]);
        v["masks"] = json!((0..8).map(painted).collect::<Vec<_>>());
        let json = v.to_string();
        assert!(json.len() > 280_000);
        let android = json.replace('/', r"\/");
        assert!(android.len() > RECIPE_BYTES);
        assert_eq!(
            format!("custom:{android}").parse::<FoilAction>().unwrap(),
            FoilAction::Custom(json.clone())
        );
        let mut mode = format!("custom:{json}");
        mode.push_str(&" ".repeat(RECIPE_BYTES - json.len()));
        assert!(mode.parse::<FoilAction>().is_ok());
        assert!(format!("{mode} ").parse::<FoilAction>().is_err());
        let tmp = crate::test_tempdir()?;
        let open = || AtelierContext::open(tmp.path().into(), vec![]);
        presets(
            &open()?,
            &json!({"action":"save","name":"八张","mode":mode}),
        )?;
        let rows = serde_json::from_slice::<Value>(&presets(&open()?, &json!({"action":"list"}))?)?;
        let restored = rows["presets"]["八张"].as_str().unwrap();
        assert!(restored.parse::<FoilAction>().is_ok());
        let decoded = serde_json::from_str::<Value>(&restored[7..])?;
        assert_eq!(decoded["layers"][0]["maskSet"], 128);
        assert_eq!(decoded["layers"][1]["maskSet"], 255);
        assert!(!decoded["layers"][0]
            .as_object()
            .unwrap()
            .contains_key("masked"));
        for i in 0..8 {
            assert_eq!(decoded["masks"][i]["bits"], v["masks"][i]["bits"]);
        }
        Ok(())
    }

    #[test]
    #[ignore = "needs ATELIER_FOIL_GAME and ATELIER_FOIL_KEY, writes only isolated copies"]
    fn workshop_faces_follow_edits_in_both_zip_orders() -> Result<()> {
        use crate::{cards, packs, texture_io};
        use sha2::{Digest, Sha256};
        use std::{fs::File, io::Write, path::PathBuf};
        use zip::{write::SimpleFileOptions, ZipWriter};

        let tmp = crate::test_tempdir()?;
        let game = PathBuf::from(std::env::var("ATELIER_FOIL_GAME")?);
        let key = fs::read(std::env::var("ATELIER_FOIL_KEY")?)?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), key)?.reader(&game)?;
        if let Ok(path) = std::env::var("ATELIER_FOIL_BACKUP") {
            ctx.settings.previous.push(path.into());
        }
        let owner = "11064120";
        let arts = ["110641200", "110641201"];
        let mut entries = Vec::new();
        let mut modes = Vec::new();
        for (index, art) in arts.into_iter().enumerate() {
            let face = cards::face_asset(&ctx, art).unwrap();
            let foil = name(&ctx, art)?;
            for resource in [&face, &foil] {
                let original = original_path(&ctx, resource)?;
                let copy = tmp.path().join(original.file_name().unwrap());
                fs::copy(original, &copy)?;
                ctx.assets.get_mut(resource).unwrap().path = copy;
            }
            let mut recipe = sample();
            recipe["layers"][0]["tex"] = json!(library(&ctx)
                .into_iter()
                .find(|s| !s.contains("distortion"))
                .context("缺少闪卡素材")?);
            recipe["layers"][0]["angle"] = json!(30 + index);
            let mode = format!("custom:{recipe}");
            let png = atelier_tex::write_png(&RgbaImage::from_pixel(
                848,
                1024,
                Rgba([40 + 130 * index as u8, 50, 170, 255]),
            ))?;
            let effect = (
                json!({"kind":"foil","name":foil,"art":art,"mode":mode}),
                vec![],
            );
            let image = (json!({"kind":"image","name":face}), png);
            entries.extend(if index == 0 {
                [effect, image]
            } else {
                [image, effect]
            });
            modes.push(mode);
        }
        let archive = tmp.path().join("android.zip");
        let mut zip = ZipWriter::new(File::create(&archive)?);
        let mut rows = Vec::new();
        for (i, (mut row, data)) in entries.into_iter().enumerate() {
            let file = format!("payload/{i}");
            row["owner"] = json!(owner);
            row["sha256"] = json!(hex::encode(Sha256::digest(&data)));
            row["file"] = json!(file);
            zip.start_file(file, SimpleFileOptions::default())?;
            zip.write_all(&data)?;
            rows.push(row);
        }
        zip.start_file("atelier-android.json", SimpleFileOptions::default())?;
        serde_json::to_writer(
            &mut zip,
            &json!({
                "format":"atelier-android","schema":1,"usb":1,"workshop":true,
                "count":1,"sourceServer":"cn","resources":rows,
                "edits":{"names":{},"fields":{},"homes":{},"stages":{}}
            }),
        )?;
        zip.finish()?;
        let token = "0".repeat(32);
        let inbox = ctx.data_dir.join("待导入");
        fs::create_dir_all(&inbox)?;
        let pending = inbox.join(format!("{token}.zip"));
        packs::convert_workshop_card(
            &ctx,
            &archive,
            &mut File::create(&pending)?,
            owner,
            "android",
            "cn",
        )?;
        packs::apply_android_inbox(&mut ctx, &token, &[format!("cards-{owner}")].into())?;
        for (index, art) in arts.into_iter().enumerate() {
            let face = cards::face_asset(&ctx, art).unwrap();
            let foil = name(&ctx, art)?;
            let expected = texture_io::current_rgba(&ctx, &face)?;
            assert_ne!(expected, texture_io::original_rgba(&ctx, &face)?);
            let bound = texture_io::read_material_main_texture(
                &ctx,
                &foil,
                &load_bundle(&ctx, &foil)?,
                false,
            )?;
            assert!(bound.file_id > 0);
            assert!(bound.texture.rgba()? == expected);
            assert_eq!(installed(&ctx, art)?.as_ref(), Some(&modes[index]));
            let later = RgbaImage::from_pixel(1024, 1024, Rgba([5, 220, 80, 255]));
            let image = cards::ImageEdit {
                png: atelier_tex::write_png(&later)?,
                donor_asset: None,
            };
            cards::apply_card_edits(
                &mut ctx,
                11064120,
                cards::CardApplyRequest {
                    images: [(face.clone(), image)].into(),
                    ..Default::default()
                },
            )?;
            let current = texture_io::current_rgba(&ctx, &face)?;
            assert!(current != expected && current == texture_io::current_rgba(&ctx, &foil)?);
        }
        Ok(())
    }

    #[test]
    #[ignore = "needs ATELIER_FOIL_GAME and ATELIER_FOIL_KEY, reads game resources only"]
    fn native_custom_material_round_trip() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let game = std::path::PathBuf::from(std::env::var("ATELIER_FOIL_GAME")?);
        let key = fs::read(std::env::var("ATELIER_FOIL_KEY")?)?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), key)?.reader(&game)?;
        let art = "110641200";
        let mut v = multiple(8, &[1, 2, 255, 8, 16, 32, 64]);
        v["masks"] = json!((0..8).map(painted).collect::<Vec<_>>());
        let textures = library(&ctx);
        let paint = textures
            .iter()
            .find(|s| !s.contains("distortion"))
            .context("缺少闪卡素材")?;
        let distortion = textures
            .iter()
            .find(|s| s.contains("tx_foil_distortion"))
            .context("缺少扰动素材")?;
        for (i, layer) in v["layers"].as_array_mut().unwrap().iter_mut().enumerate() {
            layer["tex"] = json!(if i < 5 { paint } else { distortion });
        }
        let json = v.to_string();
        let action = FoilAction::Custom(json.clone());
        let face = RgbaImage::from_pixel(424, 512, Rgba([100, 130, 150, 255]));
        let rendered = render_foil_preview(&ctx, art, &action, &face)?;
        assert!(!rendered.frames.is_empty());
        eprintln!(
            "preview {:?}, {} frames, {} recipe bytes",
            rendered.backend,
            rendered.frames.len(),
            json.len()
        );
        let bytes = build_foil_replacement(&ctx, art, &action)?;
        let target = name(&ctx, art)?;
        let asset = ctx.assets.get_mut(&target).unwrap();
        let path = tmp.path().join(asset.path.file_name().unwrap());
        fs::write(&path, bytes)?;
        asset.path = path;
        assert_eq!(
            installed_portable_mode(&ctx, art, &[])?,
            Some(format!("custom:{json}"))
        );
        let preview = foil_preview_material(&ctx, art, &FoilAction::Current)?;
        assert!(preview.independent_masks);
        assert_eq!(preview.layers.len(), 5);
        assert!(preview.distortion.iter().all(Option::is_some));
        let r = Recipe::parse(&json)?;
        let [p, s] = r.layout()?.channels.map(|set| r.render(set));
        assert!(preview.mask.as_ref() == Some(&p));
        assert!(preview.secondary.as_ref() == Some(&s));
        Ok(())
    }
    #[test]
    fn accepts_twelve_slots_and_rejects_malformed_parameters() {
        let mut value = sample();
        let mut slots = vec![value["layers"][0].clone(); 12];
        for (i, layer) in slots.iter_mut().enumerate() {
            layer["blend"] = json!(1 + i % 3);
            layer["motion"] = json!(1 + i % 4);
        }
        value["layers"] = json!(slots);
        assert!(Recipe::parse(&value.to_string()).is_ok());
        for (field, invalid) in [
            ("tex", json!("tx_foil_../a")),
            ("motion", json!(0)),
            ("blend", json!(4)),
            ("alpha", json!(2)),
            ("tint", json!("#ff")),
            ("max", json!(0)),
            ("offset", json!([0, 5])),
            ("scale", json!([0, 0])),
            ("unexpected", json!(false)),
        ] {
            let mut bad = value.clone();
            bad["layers"][2][field] = invalid;
            assert!(Recipe::parse(&bad.to_string()).is_err(), "{field}");
        }
        slots.push(slots[1].clone());
        value["layers"] = json!(slots);
        assert!(Recipe::parse(&value.to_string()).is_err());
        value["layers"] = json!([]);
        assert!(Recipe::parse(&value.to_string()).is_err());
    }

    #[test]
    fn painted_masks_round_trip_and_feather_on_both_sides() {
        let mut value = sample();
        let mut bits = vec![0; MASK_BYTES];
        bits[..MASK_BYTES / 2].fill(255);
        bits[MASK_BYTES - 1] = 1;
        value["mask"]["kind"] = json!(4);
        value["mask"]["bits"] = json!(STANDARD.encode(&bits));
        value["mask"]["feather"] = json!(0);
        let parse = |v: &Value| Recipe::parse(&v.to_string()).unwrap();
        let raw = parse(&value);
        let mask = parse(&serde_json::to_value(&raw).unwrap()).mask();
        assert_eq!(mask.dimensions(), (424, 512));
        assert_eq!(mask[(0, 255)].0, [255; 4]);
        assert_eq!(mask[(0, 256)].0, [0; 4]);
        assert_eq!(mask[(422, 511)].0, [0; 4]);
        assert_eq!(mask[(423, 511)].0, [255; 4]);
        value["mask"]["feather"] = json!(0.5);
        let soft = parse(&value).mask();
        assert_eq!(soft[(0, 0)].0, [255; 4]);
        assert!(soft[(0, 255)][0] < 255 && soft[(0, 256)][0] > 0);
        value["mask"]["invert"] = json!(true);
        let inverse = parse(&value).mask();
        for (a, b) in soft.as_raw().iter().zip(inverse.as_raw()) {
            assert_eq!(*a, 255 - *b);
        }
        value["mask"]["kind"] = json!(1);
        assert!(Recipe::parse(&value.to_string()).is_err());
        value["mask"]["kind"] = json!(4);
        for bad in [
            String::new(),
            STANDARD.encode(&bits[1..]),
            "!".repeat(MASK_BYTES.div_ceil(3) * 4),
        ] {
            value["mask"]["bits"] = json!(bad);
            assert!(Recipe::parse(&value.to_string()).is_err());
        }
    }

    #[test]
    fn displacement_maps_share_two_slots_and_validate_axes() {
        let mut value = sample();
        let mut a = value["layers"][0].clone();
        a["tex"] = json!("tx_foil_distortion");
        a["axis"] = json!([1, -0.5]);
        let mut b = a.clone();
        b["tex"] = json!("nt_tx_foil_distortion_line");
        value["layers"] = json!([a, b]);
        let parsed = Recipe::parse(&value.to_string()).unwrap();
        assert!(parsed.layers.iter().all(Paint::displacement));
        value["layers"] = json!([a, b, a]);
        assert!(Recipe::parse(&value.to_string()).is_err());
        value["layers"][2]["tex"] = json!("tx_foil_circle");
        assert!(Recipe::parse(&value.to_string()).is_ok());
        value["layers"][1]["axis"] = json!([0, 1.01]);
        assert!(Recipe::parse(&value.to_string()).is_err());
    }

    #[test]
    fn mask_extent_is_independent_of_preset_storage() {
        let mut value = sample();
        let center = Recipe::parse(&value.to_string()).unwrap().mask();
        assert_eq!(center.get_pixel(64, 64)[0], 255);
        assert_eq!(center.get_pixel(0, 0)[0], 0);
        value["mask"]["kind"] = json!(2);
        let edge = Recipe::parse(&value.to_string()).unwrap().mask();
        assert_eq!(edge.get_pixel(64, 64)[0], 0);
        assert_eq!(edge.get_pixel(0, 0)[0], 255);
        value["mask"]["kind"] = json!(3);
        // At height 1.1 the top edge is within the feather, not outside the strip.
        let feathered = Recipe::parse(&value.to_string()).unwrap().mask();
        assert!((1..255).contains(&feathered.get_pixel(0, 0)[0]));
        value["mask"]["h"] = json!(0.75);
        let stripe = Recipe::parse(&value.to_string()).unwrap().mask();
        assert_eq!(stripe.get_pixel(0, 64)[0], 255);
        assert_eq!(stripe.get_pixel(0, 0)[0], 0);
    }

    #[test]
    fn named_presets_survive_reopen_and_reject_stale_edits() {
        let tmp = crate::test_tempdir().unwrap();
        let open = || AtelierContext::open(tmp.path().into(), vec![]).unwrap();
        let list = || {
            serde_json::from_slice::<Value>(&presets(&open(), &json!({"action":"list"})).unwrap())
                .unwrap()
        };
        let save = json!({"action":"save","name":" 试色 ","mode":format!("custom:{}",sample())});
        presets(&open(), &save).unwrap();
        let mode = list()["presets"]["试色"].clone();
        assert!(mode.as_str().unwrap().starts_with("custom:"));
        assert!(presets(&open(), &save).is_err());
        presets(
            &open(),
            &json!({"action":"rename","name":"试色","newName":"晚霞","expected":mode}),
        )
        .unwrap();
        assert_eq!(list()["presets"]["晚霞"], mode);
        assert!(presets(
            &open(),
            &json!({"action":"remove","name":"晚霞","expected":"stale"})
        )
        .is_err());
        presets(
            &open(),
            &json!({"action":"remove","name":"晚霞","expected":mode}),
        )
        .unwrap();
        assert_eq!(list()["presets"], json!({}));
    }
}
