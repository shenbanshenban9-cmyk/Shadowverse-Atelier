//! A recipe is portable. Only short names from the local foil catalogue are accepted.
//! The generated mask is private to this material and carries its recipe for re-edit/export.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};

const FOLDER: &str = "Card/Common/Foil/Textures/";
const TAG: &str = "AtelierFoil1:";
const WIDTH: usize = 424;
const HEIGHT: usize = 512;
const MASK_BYTES: usize = WIDTH * HEIGHT / 8;
const GROUPS: [&str; 3] = ["Back", "Middle", "Front"];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recipe {
    v: u8,
    layers: Vec<Paint>,
    mask: Mask,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    masked: Option<bool>,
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
    pixels: Vec<u8>,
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
    channels: [[bool; 4]; 2],
}

impl Recipe {
    pub(super) fn parse(json: &str) -> Result<Self> {
        ensure!(json.len() <= 49152, "闪卡配方过长");
        let mut recipe: Self = serde_json::from_str(json).context("闪卡配方格式不正确")?;
        ensure!(
            recipe.v == 1 && (1..=12).contains(&recipe.layers.len()),
            "需要 1 至 12 层闪卡素材"
        );
        let m = &mut recipe.mask;
        if m.kind == 4 {
            ensure!(
                m.bits.len() == MASK_BYTES.div_ceil(3) * 4,
                "手绘蒙版大小无效"
            );
            let buf = STANDARD.decode(&m.bits).context("手绘蒙版内容无效")?;
            ensure!(buf.len() == MASK_BYTES, "手绘蒙版长度无效");
            m.pixels = (0..WIDTH * HEIGHT)
                .map(|i| {
                    if buf[i / 8] & (128 >> (i % 8)) != 0 {
                        255
                    } else {
                        0
                    }
                })
                .collect();
        } else {
            ensure!(m.bits.is_empty(), "非手绘蒙版含有笔迹");
        }
        ensure!(
            recipe.layers.iter().filter(|l| l.displacement()).count() <= 2,
            "游戏材质最多支持两层扰动"
        );
        let unit = |n| (0.0..=1.0).contains(&n);
        ensure!(
            m.kind <= 4
                && unit(m.x)
                && unit(m.y)
                && unit(m.feather)
                && [m.w, m.h].iter().all(|n| (0.05..=2.0).contains(n)),
            "闪卡范围参数越界"
        );
        for l in &recipe.layers {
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
        recipe.layout()?;
        Ok(recipe)
    }
    // Each pair of paint slots shares one channel. Slots 1/2 sample the
    // primary texture, slots 3/4 the secondary. Blue belongs to displacement.
    fn layout<'a>(&'a self) -> Result<Layout<'a>> {
        let maps: Vec<_> = self.layers.iter().filter(|l| l.displacement()).collect();
        let mut paint: Vec<_> = self.layers.iter().filter(|l| !l.displacement()).collect();
        let active =
            |l: &Paint| (self.mask.kind == 0 && !self.mask.invert) || l.masked.unwrap_or(true);
        let assign = |order: &[&'a Paint]| -> Option<Layout<'a>> {
            let mut layout = Layout {
                paint: [None; 12],
                channels: [[true; 4]; 2],
            };
            for (i, map) in maps.iter().enumerate() {
                layout.channels[i][2] = active(map);
            }
            let mut i = 0;
            for &layer in order {
                if i % 2 == 1 && active(layout.paint[i - 1]?) != active(layer) {
                    i += 1;
                }
                if maps.len() == 2 && i == 6 {
                    i = 8;
                }
                if i >= 12 {
                    return None;
                }
                layout.paint[i] = Some(layer);
                layout.channels[i / 2 % 2][[1, 3, 0][i / 4]] = active(layer);
                i += 1;
            }
            Some(layout)
        };
        if let Some(layout) = assign(&paint) {
            return Ok(layout);
        }
        // Only re-group additions and subtractions within the same alpha pass.
        for run in paint.split_mut(|l| l.blend == 3) {
            run.sort_by_key(|l| !active(l));
        }
        assign(&paint).context("这组蒙版超出游戏通道上限，请将同一蒙版范围的图层相邻排列或减少一层")
    }
    pub(super) fn mask(&self) -> RgbaImage {
        let m = &self.mask;
        let pixel = |a: u8| Rgba([if m.invert { 255 - a } else { a }; 4]);
        if m.kind == 4 {
            let mut data = m.pixels.clone();
            soften(&mut data, (m.feather * 24.).round() as usize);
            return RgbaImage::from_fn(WIDTH as u32, HEIGHT as u32, |x, y| {
                pixel(data[y as usize * WIDTH + x as usize])
            });
        }
        RgbaImage::from_fn(128, 128, |col, row| {
            let x = (col as f32 / 127.0 - m.x) * 2.0 / m.w;
            let y = (row as f32 / 127.0 - m.y) * 2.0 / m.h;
            let radius = if m.kind == 3 { y.abs() } else { x.hypot(y) };
            let t = ((1.0 - radius) / m.feather.max(0.001)).clamp(0.0, 1.0);
            let fill = t * t * (3.0 - 2.0 * t);
            let a = (255.0
                * match m.kind {
                    0 => 1.0,
                    2 => 1.0 - fill,
                    _ => fill,
                })
            .round() as u8;
            pixel(a)
        })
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
                for j in 0..3 {
                    color[j] = u8::from_str_radix(&l.tint[1 + 2 * j..3 + 2 * j], 16)? as f32
                        / 510.0
                        * if l.blend == 3 { 1. } else { l.alpha };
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
    let parsed = Recipe::parse(json)?;
    tex.tree.get_mut("m_Name")?.set_str(&if sub {
        "AtelierMaskSub".into()
    } else {
        format!("{TAG}{json}")
    })?;
    tex.meta.mip_count = 1;
    tex.meta.format = atelier_tex::TextureFormat::Rgba32;
    let enabled = parsed.layout()?.channels[usize::from(sub)];
    let mut image = parsed.mask();
    for pixel in image.pixels_mut() {
        for (channel, &masked) in pixel.0.iter_mut().zip(&enabled) {
            if !masked {
                *channel = 255;
            }
        }
    }
    Ok(image)
}
pub fn installed(ctx: &AtelierContext, art: &str) -> Result<Option<String>> {
    let m = Material::load(load_bundle(ctx, &name(ctx, art)?)?)?;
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
                Recipe::parse(json)?;
                return Ok(Some(format!("custom:{json}")));
            }
        }
    }
    Ok(None)
}

// Presets belong to the installation, not a game install or a card. A name
// is only ever a JSON key, never a file path. Reject stale overwrites.
pub fn presets(ctx: &AtelierContext, req: &serde_json::Value) -> Result<Vec<u8>> {
    use serde_json::{json, to_vec};
    let path = ctx.base_data.join("foil-presets.json");
    crate::backup::reject_links(&path)?;
    let mut rows: BTreeMap<String, String> = if path.exists() {
        ensure!(fs::metadata(&path)?.len() <= 16 << 20, "预设文件过大");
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
        crate::transaction::atomic_write(&path, &to_vec(&rows)?)?;
    }
    Ok(to_vec(&json!({"presets":rows}))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn sample() -> Value {
        json!({"v":1,"mask":{"kind":1,"x":0.5,"y":0.5,"w":0.9,"h":1.1,"feather":0.2},
            "layers":[{"tex":"tx_foil_test","tint":"#75CEf0","alpha":0.7,"blend":1,
                "motion":1,"scale":[1,1],"offset":[0,0],"u":0.1,"v":-0.1,"angle":30,
                "fixed":0,"rotation":0.1,"spiral":0.2,"flash":true,"speed":0.6,"min":0.1,"max":1}]})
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
        let tmp = tempfile::tempdir().unwrap();
        // macOS temp paths may start with a symlink, which backup validation rejects.
        let root = tmp.path().canonicalize().unwrap();
        let open = || AtelierContext::open(root.clone(), vec![]).unwrap();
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
