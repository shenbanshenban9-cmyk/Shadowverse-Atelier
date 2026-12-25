//! Header alignment in the game's non-square-pixel display space.
use crate::{
    read_png, resample::cubic, validate, validate_size, write_png, Error, Result, RgbaImage,
};
use image::{imageops, GrayImage, Luma, Rgba};
use rayon::prelude::*;

const W: u32 = 848;
const H: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine2D(pub [[f64; 3]; 2]);

fn affine(scale: f64, tx: f64, ty: f64) -> Affine2D {
    Affine2D([[scale, 0., tx], [0., scale, ty]])
}

// cv2.resize defaults to bilinear sampling at pixel centres, even when shrinking.
fn resize(src: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if src.dimensions() == (w, h) {
        return src.clone();
    }
    let axis = |i: u32, n: u32, m: u32| {
        let p = ((i as f32 + 0.5) * n as f32 / m as f32 - 0.5).max(0.);
        (p as u32, (p as u32 + 1).min(n - 1), p.fract())
    };
    RgbaImage::from_fn(w, h, |x, y| {
        let (i, j, u) = axis(x, src.width(), w);
        let (k, l, v) = axis(y, src.height(), h);
        Rgba(std::array::from_fn(|c| {
            let row = |y| (1. - u) * src[(i, y)][c] as f32 + u * src[(j, y)][c] as f32;
            ((1. - v) * row(k) + v * row(l)).round() as u8
        }))
    })
}

fn bounds(image: &RgbaImage, threshold: u8) -> [u32; 4] {
    let (mut x, mut y) = image.dimensions();
    let (mut right, mut bottom) = (0, 0);
    for (i, j, p) in image.enumerate_pixels() {
        if p[3] > threshold {
            x = x.min(i);
            y = y.min(j);
            right = right.max(i + 1);
            bottom = bottom.max(j + 1);
        }
    }
    if right == 0 {
        [0; 4]
    } else {
        [x, y, right - x, bottom - y]
    }
}

fn fallback(reference: &RgbaImage) -> Affine2D {
    let [x, y, bw, bh] = bounds(reference, 16).map(f64::from);
    let s = (bw / W as f64).max(bh / H as f64).max(0.01);
    affine(
        s,
        x + (bw - W as f64 * s) / 2.,
        y + (bh - H as f64 * s) * 0.22,
    )
}

fn gray(p: Rgba<u8>) -> f32 {
    0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32
}

// Fit the inverse transform about the visible window centre. One unit of span
// is one source pixel across the longer side of that window.
#[derive(Clone, Copy)]
struct Fit {
    x: f32,
    y: f32,
    span: f32,
    score: f32,
}

struct Template {
    points: Vec<(f32, f32, f32)>,
    mean: f32,
    variance: f32,
}

impl Template {
    fn new(reference: &RgbaImage, rect: [u32; 4], step: u32, radius: u32) -> Option<Self> {
        let [x, y, w, h] = rect;
        let side = w.max(h) as f32;
        let mut points = Vec::new();
        for j in (step / 2..h).step_by(step as usize) {
            for i in (step / 2..w).step_by(step as usize) {
                if reference[(x + i, y + j)][3] > 160 {
                    // Average only visible neighbours. Hidden artwork can be unrelated.
                    let mut sum = 0.;
                    let mut count = 0;
                    for v in j.saturating_sub(radius)..=(j + radius).min(h - 1) {
                        for u in i.saturating_sub(radius)..=(i + radius).min(w - 1) {
                            let p = reference[(x + u, y + v)];
                            if p[3] > 160 {
                                sum += gray(p);
                                count += 1;
                            }
                        }
                    }
                    points.push((
                        (i as f32 - (w - 1) as f32 / 2.) / side,
                        (j as f32 - (h - 1) as f32 / 2.) / side,
                        sum / count as f32,
                    ));
                }
            }
        }
        if points.len() < 16 {
            return None;
        }
        let n = points.len() as f32;
        let mean = points.iter().map(|p| p.2).sum::<f32>() / n;
        let mut variance = 0.;
        for p in &mut points {
            p.2 -= mean;
            variance += p.2 * p.2;
        }
        (variance > n * 4.).then_some(Self {
            points,
            mean,
            variance,
        })
    }

    // Normalized correlation with an additional penalty for luminance mismatch.
    fn score<const LINEAR: bool>(&self, source: &[f32], fit: Fit) -> f32 {
        let (mut sum, mut dot, mut energy) = (0., 0., 0.);
        for &(u, v, c) in &self.points {
            let x = (fit.x + u * fit.span).clamp(0., (W - 1) as f32);
            let y = (fit.y + v * fit.span).clamp(0., (H - 1) as f32);
            let sample = if LINEAR {
                let i = (x as usize).min(W as usize - 2);
                let j = (y as usize).min(H as usize - 2);
                let (dx, dy) = (x - i as f32, y - j as f32);
                let row = |k: usize| {
                    let start = k * W as usize + i;
                    (1. - dx) * source[start] + dx * source[start + 1]
                };
                (1. - dy) * row(j) + dy * row(j + 1)
            } else {
                source[y.round() as usize * W as usize + x.round() as usize]
            };
            let value = sample - self.mean;
            dot += value * c;
            energy += value * value;
            sum += value;
        }
        2. * dot / (self.variance + energy - 0.5 * sum * sum / self.points.len() as f32)
    }
}

fn register(art: &RgbaImage, reference: &RgbaImage) -> Option<Affine2D> {
    let rect = bounds(reference, 160);
    let [x, y, w, h] = rect;
    let side = w.max(h) as f32;
    let fine = Template::new(reference, rect, (w.max(h) / 80).max(1), 0)?;
    let coarse = Template::new(reference, rect, (w.max(h) / 24).max(1), 7);
    let coarse = coarse.as_ref().unwrap_or(&fine);
    let source: Vec<_> = art.pixels().copied().map(gray).collect();
    let luma = GrayImage::from_fn(W, H, |x, y| {
        Luma([source[(y * W + x) as usize].round() as u8])
    });
    let smooth: Vec<_> = imageops::fast_blur(&luma, 4.)
        .into_raw()
        .into_iter()
        .map(f32::from)
        .collect();
    let max_span = (W as f32 * side / w as f32).min(H as f32 * side / h as f32);
    // Low-pass both inputs before searching on an eight-pixel grid.
    let mut peaks: Vec<_> = (1..=(max_span / 16.).ceil() as usize)
        .into_par_iter()
        .map(|i| {
            let span = (i as f32 * 16.).min(max_span);
            let half_w = (span * w as f32 / side / 2.) as i32;
            let half_h = (span * h as f32 / side / 2.) as i32;
            let mut best = Fit {
                x: 0.,
                y: 0.,
                span,
                score: -1.,
            };
            for cy in (half_h..=H as i32 - half_h + 4).step_by(8) {
                for cx in (half_w..=W as i32 - half_w + 4).step_by(8) {
                    let mut candidate = Fit {
                        x: cx as f32,
                        y: cy as f32,
                        span,
                        score: 0.,
                    };
                    candidate.score = coarse.score::<false>(&smooth, candidate);
                    if candidate.score > best.score {
                        best = candidate;
                    }
                }
            }
            best
        })
        .collect();
    peaks.sort_by(|a, b| b.score.total_cmp(&a.score));
    peaks.truncate(6);
    let best = peaks
        .into_par_iter()
        .map(|mut best| {
            for step in [4., 2., 1., 0.5, 0.25, 0.125] {
                let centre = best;
                best.score = -1.;
                for ds in -2..=2 {
                    let span = centre.span + ds as f32 * step * 2.;
                    if span < 8. {
                        continue;
                    }
                    for dy in -2..=2 {
                        for dx in -2..=2 {
                            let mut candidate = Fit {
                                x: centre.x + dx as f32 * step,
                                y: centre.y + dy as f32 * step,
                                span,
                                score: 0.,
                            };
                            candidate.score = if step >= 2. {
                                coarse.score::<false>(&smooth, candidate)
                            } else {
                                fine.score::<true>(&source, candidate)
                            };
                            if candidate.score > best.score {
                                best = candidate;
                            }
                        }
                    }
                }
            }
            best
        })
        .max_by(|a, b| a.score.total_cmp(&b.score))?;
    if best.score < 0.85 {
        return None;
    }
    let scale = side as f64 / best.span as f64;
    Some(affine(
        scale,
        x as f64 + (w - 1) as f64 / 2. - best.x as f64 * scale,
        y as f64 + (h - 1) as f64 / 2. - best.y as f64 * scale,
    ))
}

fn validate_header(original: &RgbaImage, header: &RgbaImage) -> Result<()> {
    validate(original)?;
    validate(header)?;
    validate_size(header.height() * 5, header.height())
}

/// Returns the bounding-box fallback on weak matches. Invalid input is rejected
/// by `make_header`; this infallible query returns identity for invalid dimensions.
pub fn header_transform(original: &RgbaImage, header: &RgbaImage) -> Affine2D {
    if validate_header(original, header).is_err() {
        return affine(1., 0., 0.);
    }
    let reference = resize(header, header.height() * 5, header.height());
    register(&resize(original, W, H), &reference).unwrap_or_else(|| fallback(&reference))
}

pub fn make_header(
    original: &RgbaImage,
    header: &RgbaImage,
    replacement: &RgbaImage,
) -> Result<Vec<u8>> {
    validate_header(original, header)?;
    validate(replacement)?;
    let Affine2D([[s, _, tx], [_, _, ty]]) = header_transform(original, header);
    let rgb = resize(replacement, W, H);
    let (w, h) = header.dimensions();
    let view = RgbaImage::from_fn(h * 5, h, |x, y| {
        cubic(
            &rgb,
            ((x as f64 - tx) / s) as f32,
            ((y as f64 - ty) / s) as f32,
        )
    });
    // Height is unchanged. Integrate horizontal pixel overlap in integer units of 1/w.
    let result = RgbaImage::from_fn(w, h, |x, y| {
        let start = x * view.width();
        let end = start + view.width();
        let mut sum = [0; 3];
        for i in start / w..end.div_ceil(w) {
            let weight = end.min((i + 1) * w) - start.max(i * w);
            for c in 0..3 {
                sum[c] += view[(i, y)][c] as u32 * weight;
            }
        }
        let [r, g, b] = sum.map(|v| ((v + view.width() / 2) / view.width()) as u8);
        Rgba([r, g, b, header[(x, y)][3]])
    });
    write_png(&result)
}

/// Match workshop.trim_png: preserve original bytes on no-op or unreadable input.
pub fn trim_png(bytes: &[u8]) -> Result<Vec<u8>> {
    let image = match read_png(bytes) {
        Ok(image) => image,
        Err(Error::Image(_)) => return Ok(bytes.to_vec()),
        Err(err) => return Err(err),
    };
    let visible = |y: &u32| {
        (0..image.width()).any(|x| {
            let Rgba([r, g, b, a]) = image[(x, *y)];
            a > 16 && r.min(g).min(b) <= 238
        })
    };
    let mut rows = (0..image.height()).filter(visible);
    if let Some((top, bottom)) = rows.next().zip(rows.next_back()) {
        let height = bottom - top + 1;
        if height >= 8 && height < image.height() {
            return write_png(
                &imageops::crop_imm(&image, 0, top, image.width(), height).to_image(),
            );
        }
    }
    Ok(bytes.to_vec())
}
