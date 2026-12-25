//! Pixel data and Unity texture blocks. Container handling lives in atelier-unity.
pub mod codec;
pub mod cubemap;
pub mod format;
pub mod header;
mod resample;

pub use codec::{
    decode, encode_mip_chain, mip_dimensions, DecodeOptions, EncodeOptions, EncodedTexture,
};
pub use format::TextureFormat;
pub use image::RgbaImage;
use image::{ImageDecoder, ImageEncoder};
use std::io::Cursor;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid or oversized image {0}x{1}")]
    Dimensions(u32, u32),
    #[error("expected {expected} bytes, got {actual}")]
    Length { expected: usize, actual: usize },
    #[error("texture exceeds buffer limit")]
    TooLarge,
    #[error("invalid mip count {0}")]
    MipCount(u32),
    #[error("unknown Unity texture format {0}")]
    Format(i32),
    #[error("encoding {0:?} is unsupported")]
    Unsupported(TextureFormat),
    #[error("invalid camera basis")]
    Basis,
    #[error("texture decode failed: {0}")]
    Decode(&'static str),
    #[error(transparent)]
    Encode(#[from] texture_compressor::Error),
    #[error(transparent)]
    Image(#[from] image::ImageError),
}

/// Includes room for a full RGBA mip chain of a 64-megapixel image.
pub const MAX_BYTES: usize = 384 * 1024 * 1024;

fn validate_size(w: u32, h: u32) -> Result<()> {
    if w == 0 || h == 0 || w.max(h) > 16384 || w * h > 8192 * 8192 {
        return Err(Error::Dimensions(w, h));
    }
    Ok(())
}

fn check_length(actual: usize, expected: usize) -> Result<()> {
    if actual != expected {
        return Err(Error::Length { actual, expected });
    }
    Ok(())
}

fn validate(image: &RgbaImage) -> Result<()> {
    let (w, h) = image.dimensions();
    validate_size(w, h)?;
    check_length(image.as_raw().len(), (w * h * 4) as usize)
}

/// Pillow-compatible Lanczos3 filtering with premultiplied alpha.
pub fn resize_lanczos3(src: &RgbaImage, width: u32, height: u32) -> Result<RgbaImage> {
    validate(src)?;
    validate_size(width, height)?;
    validate_size(width, src.height())?;
    if src.dimensions() == (width, height) {
        return Ok(src.clone());
    }
    Ok(resample::downsample(src, width, height))
}

/// Pillow-compatible fractional crop, preserving the filter footprint outside the box.
pub fn crop_lanczos3(
    src: &RgbaImage,
    width: u32,
    height: u32,
    bounds: [f64; 4],
) -> Result<RgbaImage> {
    validate(src)?;
    validate_size(width, height)?;
    validate_size(width, src.height())?;
    let [x, y, r, b] = bounds;
    if !(0. <= x
        && x < r
        && r <= src.width() as f64
        && 0. <= y
        && y < b
        && b <= src.height() as f64)
    {
        return Err(Error::Dimensions(width, height));
    }
    Ok(resample::region(
        src,
        width,
        height,
        bounds.map(|v| v as f32 as f64),
        false,
    ))
}
pub fn resize_bicubic(src: &RgbaImage, width: u32, height: u32) -> Result<RgbaImage> {
    validate(src)?;
    validate_size(width, height)?;
    validate_size(width, src.height())?;
    Ok(resample::region(
        src,
        width,
        height,
        [0., 0., src.width() as f64, src.height() as f64],
        true,
    ))
}

pub fn read_png(bytes: &[u8]) -> Result<RgbaImage> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_BYTES as u64);
    let decoder = image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits)?;
    let (w, h) = decoder.dimensions();
    validate_size(w, h)?;
    if decoder.total_bytes() > MAX_BYTES as u64 {
        return Err(Error::TooLarge);
    }
    Ok(image::DynamicImage::from_decoder(decoder)?.into_rgba8())
}

pub fn write_png(image: &RgbaImage) -> Result<Vec<u8>> {
    validate(image)?;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes).write_image(
        image,
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(bytes)
}
