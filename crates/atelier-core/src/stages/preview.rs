//! Battle-stage picker thumbnails use their own texture, independent of the skybox.
use super::{crop_image, StageRecipe, COVER, PNG};
use crate::{bundles::put_asset, texture_io, transaction::Transaction, AtelierContext, Result};
use anyhow::{ensure, Context};
use atelier_tex::{read_png, resize_lanczos3, write_png, RgbaImage};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::fs;

// The 544 x 192 game sprite contains an eight-pixel shadow and gold rim.
const VIEW: (u32, u32) = (528, 176);
pub(crate) const PNG_LIMIT: u64 = 1 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct StagePreview {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
    // Android transfers the already cropped scene, so its thumbnail may contain
    // parts of the original source that are no longer in the scene image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

impl Default for StagePreview {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            zoom: 1.,
            src: None,
        }
    }
}

impl StagePreview {
    pub(crate) fn transferred(bytes: &[u8]) -> Result<Self> {
        let result = Self {
            src: Some(format!("{PNG}{}", STANDARD.encode(bytes))),
            ..Default::default()
        };
        result.check()?;
        Ok(result)
    }

    pub(super) fn check(&self) -> Result<()> {
        ensure!(
            (0.0..=1.).contains(&self.x)
                && (0.0..=1.).contains(&self.y)
                && (1.0..=5.).contains(&self.zoom),
            "场地预览构图无效"
        );
        if let Some(src) = &self.src {
            ensure!(
                src.len() <= (PNG_LIMIT as usize).div_ceil(3) * 4 + PNG.len(),
                "场地预览过大"
            );
            let data = STANDARD.decode(src.strip_prefix(PNG).context("场地预览格式无效")?)?;
            ensure!(
                data.get(16..20) == Some(VIEW.0.to_be_bytes().as_slice())
                    && data.get(20..24) == Some(VIEW.1.to_be_bytes().as_slice()),
                "场地预览必须为 528 × 176"
            );
        }
        Ok(())
    }
}

pub(crate) fn render(recipe: &StageRecipe) -> Result<RgbaImage> {
    if let Some(preview) = &recipe.preview {
        preview.check()?;
        if let Some(src) = &preview.src {
            let image = read_png(&STANDARD.decode(&src[PNG.len()..])?)?;
            ensure!(image.dimensions() == VIEW, "场地预览尺寸错误");
            return Ok(image);
        }
    }
    crop_image(recipe, 3., Some(VIEW))
}

fn frame(mut template: RgbaImage, preview: &RgbaImage) -> Result<RgbaImage> {
    if template.dimensions() == (544, 192) {
        image::imageops::replace(&mut template, preview, 8, 8);
        return Ok(template);
    }
    // Older/different clients may use a separate border over a plain bitmap.
    Ok(resize_lanczos3(
        preview,
        template.width(),
        template.height(),
    )?)
}

pub(crate) fn prepare(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    stage: u32,
    recipe: &StageRecipe,
) -> Result<()> {
    let name = format!("{COVER}{stage}");
    if !ctx.assets.get(&name).is_some_and(|a| a.path.is_file()) {
        return Ok(());
    }
    let old = fs::read(texture_io::original_path(ctx, &name)?)?;
    let bundle = texture_io::unpack(ctx, &name, &old)?;
    let original = texture_io::texture(ctx, &name, &bundle, true)?.rgba()?;
    let image = frame(original, &render(recipe)?)?;
    let result = texture_io::encode_texture_asset(
        ctx,
        &name,
        &old,
        &[(texture_io::leaf(&name).into(), write_png(&image)?)],
        None,
    )?;
    put_asset(ctx, tx, &format!("战场-{stage}"), &name, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn striped() -> StageRecipe {
        let source = RgbaImage::from_fn(90, 180, |_, y| {
            if y < 90 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 255])
            }
        });
        StageRecipe {
            src: format!("{PNG}{}", STANDARD.encode(write_png(&source).unwrap())),
            y: 0.,
            ..Default::default()
        }
    }

    #[test]
    fn preview_can_pan_without_moving_scene() {
        let mut recipe = striped();
        let scene = super::super::crop_stage_source(&recipe, 16. / 9.).unwrap();
        assert_eq!(render(&recipe).unwrap()[(100, 100)].0, [255, 0, 0, 255]);
        recipe.preview = Some(StagePreview {
            y: 1.,
            zoom: 2.,
            ..Default::default()
        });
        assert_eq!(render(&recipe).unwrap()[(100, 100)].0, [0, 0, 255, 255]);
        assert_eq!(
            scene,
            super::super::crop_stage_source(&recipe, 16. / 9.).unwrap()
        );
        recipe.preview.as_mut().unwrap().zoom = 0.;
        assert!(recipe.check().is_err());
    }

    #[test]
    fn preview_preserves_game_frame_and_transfer_exposure() {
        let mut recipe = striped();
        recipe.white = 50.;
        let view = render(&recipe).unwrap();
        assert_eq!(view.dimensions(), VIEW);
        assert_eq!(view[(100, 100)].0, [255, 127, 127, 255]);
        let frame_color = Rgba([1, 2, 3, 4]);
        let framed = frame(RgbaImage::from_pixel(544, 192, frame_color), &view).unwrap();
        for p in [(7, 8), (536, 8), (12, 184), (12, 7)] {
            assert_eq!(framed[p], frame_color);
        }
        assert_eq!(framed[(535, 183)], view[(527, 175)]);
        recipe.preview = Some(StagePreview::transferred(&write_png(&view).unwrap()).unwrap());
        recipe.white = 80.;
        assert_eq!(render(&recipe).unwrap(), view);
        assert!(StagePreview::transferred(&write_png(&framed).unwrap()).is_err());
    }
}
