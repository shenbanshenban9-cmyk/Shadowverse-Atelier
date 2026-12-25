use crate::{
    check_length, resample::downsample, validate, validate_size, Error, Result, RgbaImage,
    TextureFormat, MAX_BYTES,
};
use image::{imageops, Rgba};
use std::borrow::Cow;
use texture_compressor::{encode_into_parallel, Effort, Format, ImageView, Settings};
use TextureFormat::*;

#[derive(Debug, Clone, Copy)]
pub struct DecodeOptions {
    pub flip_vertical: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct EncodeOptions {
    pub flip_vertical: bool,
    pub mipmaps: bool,
}

#[derive(Debug)]
pub struct EncodedTexture {
    pub bytes: Vec<u8>,
    pub mip_count: u32,
    pub complete_image_size: u32,
}

/// One complete level, including whole blocks for partial right/bottom edges.
pub fn decode(
    data: &[u8],
    width: u32,
    height: u32,
    format: TextureFormat,
    options: DecodeOptions,
) -> Result<RgbaImage> {
    check_length(data.len(), format.level_size(width, height)?)?;
    let (side, stride) = format.layout();
    let mut image = RgbaImage::new(width, height);
    if side == 1 {
        for (pixel, src) in image.pixels_mut().zip(data.chunks_exact(stride as usize)) {
            *pixel = Rgba(match format {
                Alpha8 => [0, 0, 0, src[0]],
                R8 => [src[0], 0, 0, 255],
                Rgb24 => [src[0], src[1], src[2], 255],
                Rgba32 => [src[0], src[1], src[2], src[3]],
                Argb32 => [src[1], src[2], src[3], src[0]],
                Bgra32 => [src[2], src[1], src[0], src[3]],
                _ => unreachable!(),
            });
        }
    } else if matches!(format, Dxt1 | Dxt5 | Bc4 | Bc5 | Bc7) {
        let mut block = [0; 64];
        let mut channels = [0; 32];
        let columns = width.div_ceil(4);
        for (i, src) in data.chunks_exact(stride as usize).enumerate() {
            match format {
                Dxt1 => bcdec_rs::bc1(src, &mut block, 16),
                Dxt5 => bcdec_rs::bc3(src, &mut block, 16),
                Bc7 => bcdec_rs::bc7(src, &mut block, 16),
                Bc4 => {
                    bcdec_rs::bc4(src, &mut channels, 4, false);
                    for (out, &r) in block.as_chunks_mut::<4>().0.iter_mut().zip(&channels) {
                        out.copy_from_slice(&[r, r, r, 255]); // Pillow's BC4 mode is L.
                    }
                }
                Bc5 => {
                    bcdec_rs::bc5(src, &mut channels, 8, false);
                    for (out, rg) in block
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(channels.as_chunks::<2>().0)
                    {
                        out.copy_from_slice(&[rg[0], rg[1], 0, 255]);
                    }
                }
                _ => unreachable!(),
            }
            let x = i as u32 % columns * 4;
            let y = i as u32 / columns * 4;
            let count = (width - x).min(4) as usize * 4;
            for row in 0..(height - y).min(4) {
                let dst = ((y + row) * width + x) as usize * 4;
                let start = row as usize * 16;
                image.as_mut()[dst..dst + count].copy_from_slice(&block[start..start + count]);
            }
        }
    } else {
        let (w, h, s) = (width as usize, height as usize, side as usize);
        let mut bgra = vec![0; w * h];
        // Some malformed ASTC bit streams can panic inside texture2ddecoder.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match format {
            Etc2Rgb => texture2ddecoder::decode_etc2_rgb(data, w, h, &mut bgra),
            Etc2Rgba8 => texture2ddecoder::decode_etc2_rgba8(data, w, h, &mut bgra),
            _ => texture2ddecoder::decode_astc(data, w, h, s, s, &mut bgra),
        }))
        .map_err(|_| Error::Decode("invalid block"))?
        .map_err(Error::Decode)?;
        for (pixel, word) in image.pixels_mut().zip(bgra) {
            let [b, g, r, a] = word.to_le_bytes();
            *pixel = Rgba([r, g, b, a]);
        }
    }
    if options.flip_vertical {
        imageops::flip_vertical_in_place(&mut image);
    }
    Ok(image)
}

pub fn mip_dimensions(width: u32, height: u32, mip_count: u32) -> Result<Vec<(u32, u32)>> {
    validate_size(width, height)?;
    if mip_count == 0 || mip_count > width.max(height).ilog2() + 1 {
        return Err(Error::MipCount(mip_count));
    }
    Ok((0..mip_count)
        .map(|i| ((width >> i).max(1), (height >> i).max(1)))
        .collect())
}

pub(crate) fn encode_level(image: &RgbaImage, format: TextureFormat, out: &mut [u8]) -> Result<()> {
    let (w, h) = image.dimensions();
    match format {
        Rgba32 => out.copy_from_slice(image),
        Rgb24 => {
            for (dst, src) in out.as_chunks_mut::<3>().0.iter_mut().zip(image.pixels()) {
                dst.copy_from_slice(&src.0[..3]);
            }
        }
        _ => {
            let bc = match format {
                Dxt1 => Format::Bc1,
                Dxt5 => Format::Bc3,
                Bc7 => Format::Bc7,
                _ => return Err(Error::Unsupported(format)),
            };
            let view = ImageView::rgba8(image, w, h, w as usize * 4)?;
            encode_into_parallel(view, &Settings::new(bc, Effort::Balanced), out)?;
        }
    }
    Ok(())
}

pub fn encode_mip_chain(
    rgba: &RgbaImage,
    format: TextureFormat,
    options: EncodeOptions,
) -> Result<EncodedTexture> {
    validate(rgba)?;
    if !matches!(format, Rgb24 | Rgba32 | Dxt1 | Dxt5 | Bc7) {
        return Err(Error::Unsupported(format));
    }
    let (w, h) = rgba.dimensions();
    let mip_count = if options.mipmaps {
        w.max(h).ilog2() + 1
    } else {
        1
    };
    let dimensions = mip_dimensions(w, h, mip_count)?;
    let sizes = dimensions
        .iter()
        .map(|&(w, h)| format.level_size(w, h))
        .collect::<Result<Vec<_>>>()?;
    let total = sizes.iter().sum::<usize>();
    if total > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let mut bytes = vec![0; total];
    let mut output = bytes.as_mut_slice();
    let mut level = Cow::Borrowed(rgba);
    for ((width, height), size) in dimensions.into_iter().zip(sizes) {
        if level.dimensions() != (width, height) {
            level = Cow::Owned(downsample(&level, width, height));
        }
        // Flip independently: downsampling and block padding operate in different spaces.
        let flipped;
        let source = if options.flip_vertical {
            flipped = imageops::flip_vertical(&*level);
            &flipped
        } else {
            &*level
        };
        let (dst, rest) = output.split_at_mut(size);
        encode_level(source, format, dst)?;
        output = rest;
    }
    Ok(EncodedTexture {
        bytes,
        mip_count,
        complete_image_size: total as u32,
    })
}
