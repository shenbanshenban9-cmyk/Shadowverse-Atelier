use super::*;
use atelier_tex::RgbaImage;
use atelier_unity::{ClassId, SerializedFile};
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "android"))]
pub mod archive;
#[cfg(target_os = "android")]
thread_local! { static MOBILE_LIBRARY:std::cell::RefCell<Option<PathBuf>> = const {std::cell::RefCell::new(None)}; }
#[cfg(target_os = "android")]
pub fn set_mobile_library(path: PathBuf) {
    MOBILE_LIBRARY.with(|root| *root.borrow_mut() = Some(path));
}
#[cfg(target_os = "android")]
pub fn library(_ctx: &AtelierContext) -> Result<PathBuf> {
    MOBILE_LIBRARY
        .with(|root| root.borrow().clone())
        .context("请导入一代资源库")
}
#[cfg(not(target_os = "android"))]
pub fn library(ctx: &AtelierContext) -> Result<PathBuf> {
    archive::location(&ctx.base_data)
}
pub fn installed(dir: &Path) -> bool {
    // Android's private directory is only populated by the file picker, including
    // existing imports. PC previously discovered unverified loose files.
    dir.join("catalog.json").is_file()
        && (cfg!(target_os = "android") || dir.join("library.json").is_file())
}
pub fn catalog(dir: &Path) -> Result<Vec<Value>> {
    if !installed(dir) {
        return Ok(Vec::new());
    }
    let mut rows: Vec<Value> = serde_json::from_slice(&fs::read(dir.join("catalog.json"))?)?;
    for row in &mut rows {
        let id = row["id"].as_u64().context("一代编号无效")?;
        row["classic"] = json!(true);
        row["ready"] = json!(ready(&dir.join("Extras").join(id.to_string())));
    }
    Ok(rows)
}
pub fn page(dir: &Path, id: u32, page: u64) -> Result<RgbaImage> {
    ensure!(installed(dir), "请先导入一代主战者资源库");
    let bytes = fs::read(dir.join(format!("{id}-{page}.tex")))?;
    ensure!(bytes.len() >= 12, "一代贴图头损坏");
    let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let (w, h, kind) = (word(0), word(4), word(8));
    ensure!(
        [2048, 4096].contains(&w) && [2048, 4096].contains(&h),
        "不是高清贴图"
    );
    let fmt = match kind {
        34 => F::Etc2Rgb, // ETC1 blocks are compatible with ETC2 RGB.
        4 | 47..=53 => F::try_from(kind as i32)?,
        _ => anyhow::bail!("未知一代贴图格式"),
    };
    let size = fmt.level_size(w, h)?;
    let raw = &bytes[12..];
    let opt = DecodeOptions {
        flip_vertical: true,
    };
    let mut img = decode(raw.get(..size).context("贴图不完整")?, w, h, fmt, opt)?;
    if kind == 34 {
        ensure!(raw.len() == size * 2, "缺少透明通道");
        let alpha = decode(&raw[size..], w, h, fmt, opt)?;
        for (p, a) in img.pixels_mut().zip(alpha.pixels()) {
            p[3] = a[0];
        }
        // Small ETC1 face regions are magnified in the result scene. Keep
        // transparent borders and neighbouring atlas islands untouched.
        if w == 2048 && h == 2048 {
            let src = img.clone();
            for (x, y, p) in img.enumerate_pixels_mut() {
                if p[3] < 240 || x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                    continue;
                }
                let near = [
                    src[(x - 1, y)],
                    src[(x + 1, y)],
                    src[(x, y - 1)],
                    src[(x, y + 1)],
                ];
                if near.iter().any(|q| q[3] < 240) {
                    continue;
                }
                for c in 0..3 {
                    let v = i32::from(p[c]);
                    let sum: i32 = near.iter().map(|q| i32::from(q[c])).sum();
                    p[c] = (v + ((4 * v - sum) / 5).clamp(-12, 12)).clamp(0, 255) as u8;
                }
            }
        }
    }

    Ok(img)
}
pub fn ready(dir: &Path) -> bool {
    [
        "class.json",
        "vs.json",
        "lines.json",
        "deck.png",
        "portrait.png",
    ]
    .iter()
    .all(|n| dir.join(n).is_file())
        && (1..=6).chain([8]).chain(12..=24).all(|n| {
            dir.join(format!(
                "{n}.{}",
                if cfg!(target_os = "android") {
                    "wem"
                } else {
                    "acb"
                }
            ))
            .is_file()
        })
}
pub(super) struct Classic {
    pub id: u32,
    pub dir: PathBuf,
    pub lines: Lines,
    image: RgbaImage,
    atlas: String,
    cache: BTreeMap<u32, Vec<u8>>,
}
impl Classic {
    pub fn load(ctx: &AtelierContext, id: u32) -> Result<Self> {
        let root = library(ctx)?;
        ensure!(installed(&root), "请先导入一代主战者资源库");
        let rows: Vec<Value> = serde_json::from_slice(&fs::read(root.join("catalog.json"))?)?;
        ensure!(
            rows.iter().any(|r| r["id"].as_u64() == Some(id.into())),
            "资源库中没有这位一代主战者"
        );
        let dir = root.join("Extras").join(id.to_string());
        ensure!(ready(&dir), "一代配套资源不完整");
        let lines = serde_json::from_slice(
            &fs::read(dir.join("lines.json")).context("一代配套资源不完整")?,
        )?;
        let m: Value = serde_json::from_slice(&fs::read(root.join(format!("{id}.json")))?)?;
        let mut image = page(&root, id, 0)?;
        let mut atlas = m["atlas"]
            .as_str()
            .context("缺少一代图集")?
            .replace("\r", "");
        let pages = m["pages"].as_array().context("图集页错误")?;
        ensure!((1..=2).contains(&pages.len()), "不支持的图集页数");
        let size = regex::Regex::new(r"(?m)^size: *(\d+),(\d+)")?;
        if pages.len() == 2 {
            let other = page(&root, id, 1)?;
            let w = image.width().max(other.width());
            ensure!(
                image.width() == image.height() && other.width() == other.height(),
                "需要正方形图集"
            );
            let mut joined = RgbaImage::new(2 * w, w);
            for (i, img) in [&image, &other].into_iter().enumerate() {
                let img = image::imageops::resize(img, w, w, image::imageops::FilterType::Triangle);
                image::imageops::replace(&mut joined, &img, i as i64 * w as i64, 0)
            }
            image = joined;
            let second = format!("{}.png", pages[1].as_str().context("缺少页名")?);
            let (a, b) = atlas.split_once(&second).context("双页图集错误")?;
            let mut merged = format!(
                "PAGE.png\nsize: {},{}\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\n",
                w * 2,
                w
            );
            let coords = regex::Regex::new(r"(xy|size|orig|offset): *(-?\d+), *(-?\d+)")?;
            for (idx, part) in [a, b].into_iter().enumerate() {
                let dim = size.captures(part).context("缺少图集尺寸")?[1].parse::<f64>()?;
                ensure!(dim > 0., "无效图集尺寸");
                let regions = part
                    .split_once("repeat: none")
                    .context("图集格式不兼容")?
                    .1
                    .trim();
                merged.push_str(&coords.replace_all(regions, |c: &regex::Captures| {
                    let v = |j: usize| {
                        (c[j].parse::<f64>().unwrap_or_default() * w as f64 / dim).round() as i64
                    };
                    format!(
                        "{}: {}, {}",
                        &c[1],
                        v(2) + if &c[1] == "xy" {
                            idx as i64 * w as i64
                        } else {
                            0
                        },
                        v(3)
                    )
                }));
                merged.push('\n')
            }
            atlas = merged;
        }
        for p in image.pixels_mut() {
            for k in 0..3 {
                p[k] = ((p[k] as u16 * p[3] as u16 + 127) / 255) as u8
            }
        }
        Ok(Self {
            id,
            dir,
            lines,
            image,
            atlas,
            cache: BTreeMap::new(),
        })
    }
    pub fn model(&self, b: &mut atelier_unity::BundleArchive, role: &str, id: u32) -> Result<()> {
        let stem = format!("{role}_1001");
        let data = fs::read_to_string(self.dir.join(format!("{role}.json")))?
            .replace("TARGETID", &id.to_string());
        let atlas = format!(
            "{stem}.png\n{}",
            self.atlas
                .trim()
                .split_once('\n')
                .context("图集损坏")?
                .1
                .replace("repeat: none", "repeat: none\npma: true")
        );
        let mut done = 0;
        for idx in 0..b.files.len() {
            let e = &b.files[idx];
            if !e.is_serialized() {
                continue;
            }
            let mut f = SerializedFile::parse(&e.data)?;
            for pid in crate::bundles::ids(&f, ClassId::TEXT_ASSET) {
                let mut t = f.read_tree(pid)?;
                let name = t.get("m_Name")?.as_str()?.to_string();
                let (suffix, bytes) = if name == format!("{stem}.skel") {
                    ("json", data.as_bytes())
                } else if name == format!("{stem}.atlas") {
                    ("atlas", atlas.as_bytes())
                } else {
                    continue;
                };
                t.get_mut("m_Name")?
                    .set_str(&format!("{role}_classic_{}.{suffix}", self.id))?;
                t.get_mut("m_Script")?.set_bytes(bytes)?;
                f.save_tree(pid, &t)?;
                done += 1;
            }
            for pid in crate::bundles::ids(&f, ClassId::TEXTURE_2D) {
                let t = f.read_tree(pid)?;
                if t.get("m_Name")?.as_str()? != stem {
                    continue;
                }
                let mut tex = TextureRef::read(b, pid, t)?;
                tex.meta.width = self.image.width();
                tex.meta.height = self.image.height();
                tex.tree
                    .get_mut("m_Width")?
                    .set_i64(tex.meta.width.into())?;
                tex.tree
                    .get_mut("m_Height")?
                    .set_i64(tex.meta.height.into())?;
                // Avoid a second block compression pass on small ETC facial details.
                if self.image.width() <= 2048 && self.image.height() <= 2048 {
                    tex.meta.format = atelier_tex::TextureFormat::Rgba32;
                }
                tex.replace(&self.image, false, None)?;
                f.save_tree(pid, &tex.tree)?;
                done += 1;
            }
            b.files[idx].data = f.encode()?;
        }
        ensure!(done == 3, "二代骨骼模板已变更");
        Ok(())
    }
    pub fn picture(
        &self,
        ctx: &AtelierContext,
        n: &str,
        id: u32,
        raw: &[u8],
    ) -> Result<Option<Vec<u8>>> {
        let Some(slot) = (0..4).find(|&i| picture(id, i).as_deref().ok() == Some(n)) else {
            return Ok(None);
        };
        let path = match slot {
            0 => library(ctx)?.join(format!("{}.png", self.id)),
            1 => self.dir.join("deck.png"),
            _ => self.dir.join("portrait.png"),
        };
        let src = atelier_tex::read_png(&fs::read(path)?)?;
        let (w, h) = original_rgba(ctx, n)?.dimensions();
        let mut dst = RgbaImage::new(w, h);
        let img = if slot == 1 {
            image::imageops::resize(&src, w, h, image::imageops::FilterType::Lanczos3)
        } else {
            image::DynamicImage::ImageRgba8(src)
                .resize(w, h, image::imageops::FilterType::Lanczos3)
                .into_rgba8()
        };
        // The classic deck banner already contains the character.
        if slot != 2 {
            image::imageops::replace(
                &mut dst,
                &img,
                ((w - img.width()) / 2).into(),
                (h - img.height()).into(),
            );
        }
        Ok(Some(encode_texture_asset(
            ctx,
            n,
            raw,
            &[(leaf(n).into(), atelier_tex::write_png(&dst)?)],
            None,
        )?))
    }
    pub fn sound(&mut self, base: &[u8], id: u32) -> Result<(Vec<u8>, usize)> {
        #[cfg(not(target_os = "android"))]
        let bin = std::env::current_exe()?
            .with_file_name("assets")
            .join("audio");
        #[cfg(not(target_os = "android"))]
        let tools = atelier_audio::codec::ExternalTools {
            vgmstream: bin.join("vgmstream-cli.exe"),
            wav2wem: bin.join("wav2wem.exe"),
        };
        let mut changes = BTreeMap::new();
        for (event, (key, template)) in events(base, id)? {
            let num = match event {
                101..=105 => event - 81,
                201 => 15,
                202 => 16,
                301 => 1,
                401 => 2,
                501 => 4,
                601 => 3,
                701 => 5,
                801 => 6,
                901 => 8,
                1001..=1003 => event - 984,
                1101 => 14,
                1201 => 12,
                1301 => 13,
                1401 => 12,
                _ => continue,
            };
            #[cfg(target_os = "android")]
            let path = self.dir.join(format!("{num}.wem"));
            #[cfg(not(target_os = "android"))]
            let path = self.dir.join(format!("{num}.acb"));
            if !path.exists() {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(e) = self.cache.entry(num) {
                #[cfg(target_os = "android")]
                let encoded = {
                    let _ = template;
                    let media = fs::read(path)?;
                    pck::validate_wem(&media)?;
                    media
                };
                #[cfg(not(target_os = "android"))]
                let encoded = tools.convert_wav_to_wem(&tools.decode_acb(&path)?, &template)?;
                e.insert(encoded);
            }
            changes.insert(key, self.cache[&num].clone());
        }
        ensure!(!changes.is_empty(), "没有可用的一代语音");
        Ok((pck::replace_media(base, &changes)?, changes.len()))
    }
}

use atelier_tex::{decode, DecodeOptions, TextureFormat as F};
