//! Material inputs shared by the native and software previews.
use super::*;
use std::collections::BTreeSet;

pub(super) const FPS: u32 = 24;
pub(super) const FRAMES: usize = 72;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FoilPreviewBackend {
    Direct3D,
    SoftwareLayers,
}

pub struct FoilPreviewSequence {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub backend: FoilPreviewBackend,
    pub frames: Vec<RgbaImage>,
}

pub(super) fn keywords(tree: &TreeValue) -> Result<Option<BTreeSet<String>>> {
    tree.optional("m_ValidKeywords")
        .map(|list| {
            list.array_elements()?
                .iter()
                .map(|v| Ok(v.as_str()?.to_owned()))
                .collect()
        })
        .transpose()
}

struct Slot {
    name: String,
    pointer: (i32, i64),
    scale: [f32; 2],
    offset: [f32; 2],
}

pub(super) struct Source<'a> {
    ctx: &'a AtelierContext,
    action: &'a FoilAction,
    resource: String,
    pub material: Material,
    slots: Vec<Slot>,
    pub values: BTreeMap<String, Vec<f32>>,
}

impl<'a> Source<'a> {
    fn load(ctx: &'a AtelierContext, art: &str, action: &'a FoilAction) -> Result<Self> {
        let resource = name(
            ctx,
            match action {
                FoilAction::Current | FoilAction::Original | FoilAction::Custom(_) => art,
                FoilAction::DonorArt(donor) => donor,
                _ => TEMPLATE,
            },
        )?;
        let common = !action.layers().is_empty();
        let mut material = Material::load(if matches!(action, FoilAction::Custom(_)) {
            let bytes = build_foil_replacement(ctx, art, action)?;
            crate::texture_io::unpack(ctx, &resource, &bytes)?
        } else if common || *action == FoilAction::Original {
            load_original_bundle(ctx, &resource)?
        } else {
            load_bundle(ctx, &resource)?
        })?;
        let custom_colors = matches!(action, FoilAction::Custom(_))
            || (!common && custom::material_mode(&material)?.is_some());
        let props = material.tree.get_mut("m_SavedProperties")?;
        if common {
            preset(props, action)?;
        }
        let mut values = BTreeMap::new();
        for pair in props.get("m_Floats")?.array_elements()? {
            values.insert(
                pair.get("first")?.as_str()?.to_owned(),
                vec![pair.get("second")?.as_f32()?],
            );
        }
        for pair in props.get("m_Colors")?.array_elements()? {
            let color = pair.get("second")?;
            let name = pair.get("first")?.as_str()?;
            let mut rgba = ["r", "g", "b", "a"]
                .map(|k| color.get(k)?.as_f32())
                .into_iter()
                .collect::<atelier_unity::Result<Vec<_>>>()?;
            if custom_colors
                && name.ends_with("Color")
                && ["_Back", "_Middle", "_Front"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
            {
                for c in &mut rgba[..3] {
                    *c = custom::shader_rgb(*c);
                }
            }
            values.insert(name.to_owned(), rgba);
        }
        let mut slots = Vec::new();
        for pair in props.get("m_TexEnvs")?.array_elements()? {
            let name = pair.get("first")?.as_str()?.to_owned();
            let env = pair.get("second")?;
            let xy = |key| -> Result<_> {
                let v = env.get(key)?;
                Ok([v.get("x")?.as_f32()?, v.get("y")?.as_f32()?])
            };
            let scale = xy("m_Scale")?;
            let offset = xy("m_Offset")?;
            values.insert(format!("{name}_ST"), [scale, offset].concat());
            slots.push(Slot {
                name,
                scale,
                offset,
                pointer: ptr(env.get("m_Texture")?)?,
            });
        }
        Ok(Self {
            ctx,
            action,
            resource,
            material,
            slots,
            values,
        })
    }

    pub fn texture(&mut self, name: &str) -> Result<Option<(String, RgbaImage)>> {
        if name == "_MaskTex" && !self.action.layers().is_empty() {
            return Ok(Some((name.into(), preset_mask(self.action))));
        }
        let Some((fid, id)) = self
            .slots
            .iter()
            .find(|s| s.name == name && s.pointer.1 != 0)
            .map(|s| s.pointer)
        else {
            return Ok(None);
        };
        let src = &mut self.material;
        let cab = if fid == 0 {
            src.cab
        } else {
            texture_dependency(
                self.ctx,
                &mut src.bundle,
                &self.resource,
                external(&src.file, fid)?,
            )?
        };
        let external;
        let file = if cab == src.cab {
            &src.file
        } else {
            external = SerializedFile::parse(&src.bundle.files[cab].data)?;
            &external
        };
        ensure!(
            file.objects()
                .get(&id)
                .is_some_and(|o| o.class_id == ClassId::TEXTURE_2D),
            "特效贴图类型错误"
        );
        let tex = TextureRef::read(&src.bundle, id, file.read_tree(id)?)?;
        let mut image = tex.rgba()?;
        if *self.action == FoilAction::CommonFrost && name == "_Back3Tex" {
            image = frost_bubbles(&image);
        }
        Ok(Some((tex.tree.get("m_Name")?.as_str()?.into(), image)))
    }

    fn float(&self, key: &str, suffix: &str, default: f32) -> f32 {
        self.values
            .get(&format!("{key}{suffix}"))
            .map_or(default, |v| v[0])
    }

    fn motion(&self, key: &str, slot: &Slot) -> Motion {
        let f = |suffix| self.float(key, suffix, 0.);
        Motion {
            scale: slot.scale,
            offset: slot.offset,
            u: f("ScrollU"),
            v: f("ScrollV"),
            angle: f("ScrollAngle"),
            rotation: f("Rotate"),
            fixed: f("FixedRotate"),
            spiral: f("Spiral"),
            motion: self.float(key, "_MoveType", 1.) as i32,
            radial: false,
        }
    }

    fn layers(&mut self) -> Result<FoilPreviewMaterial> {
        let keywords = keywords(&self.material.tree)?;
        let enabled = |kw: &str| keywords.as_ref().is_none_or(|set| set.contains(kw));
        let mut result = FoilPreviewMaterial::default();
        let primary = self.texture("_MaskTex")?;
        result.independent_masks = primary
            .as_ref()
            .is_some_and(|(tag, _)| tag.starts_with(custom::TAG));
        for i in 0..self.slots.len() {
            let slot = &self.slots[i];
            if slot.pointer.1 == 0 {
                continue;
            }
            let name = slot.name.clone();
            let Some(key) = name.strip_suffix("Tex") else {
                continue;
            };
            if let Some(index) = ["_Distortion1", "_Distortion2"]
                .iter()
                .position(|&n| n == key)
            {
                if !enabled(&format!("USE_DISTORTION{}", index + 1)) {
                    continue;
                }
                let mut motion = self.motion(key, slot);
                motion.fixed = 0.;
                let (label, image) = self.texture(&name)?.context("缺少扭曲贴图")?;
                motion.radial = label.to_ascii_lowercase().contains("_ring");
                result.distortion[index] = Some(Distortion {
                    image: tile(image, true)?,
                    motion,
                    intensity: [
                        self.float(key, "IntensityU", 0.),
                        self.float(key, "IntensityV", 0.),
                    ],
                });
                continue;
            }
            if !["_Back", "_Middle", "_Front"]
                .iter()
                .any(|prefix| key.starts_with(prefix))
                || !layer_enabled(key, enabled)
            {
                continue;
            }
            let motion = self.motion(key, slot);
            let (_, mut image) = self.texture(&name)?.context("缺少闪卡图层")?;
            let color = self
                .values
                .get(&format!("{key}Color"))
                .filter(|v| v.len() == 4);
            let blend = self.float(key, "_RenderType", 1.) as i32;
            let custom = result.independent_masks;
            if let Some(tint) = color {
                for p in image.pixels_mut() {
                    for c in 0..3 {
                        p[c] = (p[c] as f32 * tint[c].max(0.) * if custom { 2. } else { 1. })
                            .round_ties_even() as u8;
                    }
                }
            }
            let f = |suffix, default| self.float(key, suffix, default);
            result.layers.push(FoilLayer {
                image: tile(image, false)?,
                kind: key.into(),
                motion,
                flash: enabled("USE_FLASH") && f("_Flash", 0.) != 0.,
                speed: f("FlashSpeed", 1.),
                minimum: f("FlashMin", 0.),
                maximum: f("FlashMax", 1.),
                warp: f("_Distortion", 0.) as i32,
                blend,
                // Add/subtract already include the gain in RGB.
                alpha: if custom && blend != 3 {
                    1.
                } else {
                    color.map_or(1., |v| v[3])
                },
            });
        }
        // Custom maps carry Middle coverage in alpha. Keep all four planes at
        // their native resolution so transparent pixels retain RGB data too.
        let mask = |(_, img)| {
            if result.independent_masks {
                Ok(img)
            } else {
                tile(img, true)
            }
        };
        result.mask = primary.map(mask).transpose()?;
        result.secondary = self.texture("_MaskTexSub")?.map(mask).transpose()?;
        Ok(result)
    }
}

fn layer_enabled(key: &str, enabled: impl Fn(&str) -> bool) -> bool {
    match key {
        "_Back3" | "_Back4" => enabled("USE_BACK3_4"),
        "_Front3" | "_Front4" => enabled("USE_FRONT3_4"),
        "_Middle1" | "_Middle2" => enabled("USE_MIDDLE1_2"),
        "_Middle3" | "_Middle4" => enabled("USE_MIDDLE3_4"),
        _ => true,
    }
}

// Legacy fallback maps are uploaded to a 384-square texture array.
fn tile(mut image: RgbaImage, opaque: bool) -> Result<RgbaImage> {
    if opaque {
        for p in image.pixels_mut() {
            p[3] = 255;
        }
    }
    Ok(resize_bicubic(&image, 384, 384)?)
}

pub fn foil_preview_material(
    ctx: &AtelierContext,
    art: &str,
    action: &FoilAction,
) -> Result<FoilPreviewMaterial> {
    Source::load(ctx, art, action)?.layers()
}

pub fn render_foil_preview(
    ctx: &AtelierContext,
    art: &str,
    action: &FoilAction,
    face: &RgbaImage,
) -> Result<FoilPreviewSequence> {
    let mut source = Source::load(ctx, art, action)?;
    #[cfg(windows)]
    if let Ok(frames) = native::render(ctx, &mut source, face) {
        return Ok(frames);
    }
    render_layers_preview(&source.layers()?, face)
}

#[test]
fn optional_layer_keywords() {
    for key in ["_Back3", "_Front4", "_Middle1", "_Middle3"] {
        assert!(!layer_enabled(key, |_| false));
    }
    assert!(layer_enabled("_Front1", |_| false));
    assert!(layer_enabled("_Middle2", |k| k == "USE_MIDDLE1_2"));
}
