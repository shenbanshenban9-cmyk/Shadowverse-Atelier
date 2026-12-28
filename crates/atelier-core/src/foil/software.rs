//! CPU equivalent of foilWebGL's fragment shader. Uniform math is evaluated
//! once per frame and polar coordinates and mask coverage once per pixel.
use super::{
    preview::{FPS, FRAMES},
    FoilPreviewBackend, FoilPreviewSequence,
};
use crate::Result;
use anyhow::ensure;
use atelier_tex::{resize_lanczos3, RgbaImage};
use image::Rgba;
use rayon::prelude::*;
use std::f32::consts::TAU;

type Pair = [f32; 2];
#[derive(Clone, Copy)]
pub struct Motion {
    pub u: f32,
    pub v: f32,
    pub angle: f32,
    pub rotation: f32,
    pub fixed: f32,
    pub offset: Pair,
    pub scale: Pair,
    pub spiral: f32,
    pub motion: i32,
    pub radial: bool,
}
pub struct FoilLayer {
    pub image: RgbaImage,
    pub kind: String,
    pub motion: Motion,
    pub flash: bool,
    pub speed: f32,
    pub minimum: f32,
    pub maximum: f32,
    pub warp: i32,
    pub blend: i32,
    pub alpha: f32,
}
pub struct Distortion {
    pub image: RgbaImage,
    pub motion: Motion,
    pub intensity: Pair,
}
#[derive(Default)]
pub struct FoilPreviewMaterial {
    pub layers: Vec<FoilLayer>,
    pub mask: Option<RgbaImage>,
    pub secondary: Option<RgbaImage>,
    pub independent_masks: bool,
    pub distortion: [Option<Distortion>; 2],
}

struct Point {
    xy: Pair,
    polar: Pair,
    mask: [f32; 8],
}
struct Transform {
    scale: Pair,
    offset: Pair,
    mode: Mapping,
}
enum Mapping {
    Plane { sin: f32, cos: f32 },
    Ring,
    Spiral { spin: f32, spiral: f32 },
}
impl Motion {
    fn at(self, t: f32) -> Transform {
        let (s, c) = self.angle.to_radians().sin_cos();
        let radial = self.radial || self.motion == 4 && self.spiral != 0.;
        let scroll = if !radial && self.motion == 3 { 0. } else { t };
        let offset = [
            self.offset[0] + (self.u * c - self.v * s) * scroll,
            self.offset[1] + (self.u * s + self.v * c) * scroll,
        ];
        let mut scale = self.scale;
        let mode = if self.radial {
            scale = scale.map(|s| (s * 100.).max(1.));
            Mapping::Ring
        } else if radial {
            Mapping::Spiral {
                spin: self.rotation * t,
                spiral: self.spiral,
            }
        } else {
            let angle = self.fixed.to_radians()
                + if self.motion == 2 {
                    0.
                } else {
                    self.rotation * TAU * t
                };
            let (sin, cos) = angle.sin_cos();
            Mapping::Plane { sin, cos }
        };
        Transform {
            scale,
            offset,
            mode,
        }
    }
}
impl Transform {
    fn uv(&self, p: &Point) -> Pair {
        let [x, y] = p.xy;
        let [a, r] = p.polar;
        let [u, v] = self.scale;
        let [du, dv] = self.offset;
        match self.mode {
            Mapping::Plane { sin, cos } => [
                (cos * x + sin * y + 0.5) * u + du,
                (cos * y - sin * x + 0.5) * v + dv,
            ],
            Mapping::Ring => [a * u + du, r * v + dv],
            Mapping::Spiral { spin, spiral } => [
                ((a + spin) - (a + spin).floor()) * u + du,
                r * v + spiral * a + dv,
            ],
        }
    }
}

// Normalized coordinates, LINEAR filtering, REPEAT at both edges.
fn sample(image: &RgbaImage, [u, v]: Pair) -> [f32; 4] {
    fn axis(t: f32, n: u32) -> (u32, u32, f32) {
        let x = (t - t.floor()) * n as f32 - 0.5;
        let base = x.floor();
        let a = if base < 0. { n - 1 } else { base as u32 };
        (a, if a + 1 == n { 0 } else { a + 1 }, x - base)
    }
    let (x, x1, dx) = axis(u, image.width());
    let (y, y1, dy) = axis(v, image.height());
    let [a, b, c, d] = [(x, y), (x1, y), (x, y1), (x1, y1)].map(|xy| image[xy].0.map(f32::from));
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * dx;
        let bottom = c[i] + (d[i] - c[i]) * dx;
        (top + (bottom - top) * dy) / 255.
    })
}

impl FoilLayer {
    fn channel(&self) -> usize {
        if self.kind.starts_with("_Back") {
            0
        } else if self.kind.starts_with("_Middle") {
            1
        } else {
            2
        }
    }
    fn mask_channel(&self, independent: bool) -> usize {
        if !independent {
            return self.channel();
        }
        let offset = if self.kind.ends_with(['3', '4']) {
            4
        } else {
            0
        };
        offset + [1, 3, 0][self.channel()]
    }
    fn strength(&self, t: f32) -> f32 {
        if !self.flash {
            return self.alpha;
        }
        let pulse = 0.5 - 0.5 * (t * self.speed * TAU).cos();
        self.alpha * (self.minimum + (self.maximum - self.minimum) * pulse)
    }
}

fn points(m: &FoilPreviewMaterial, w: u32, h: u32) -> Vec<Point> {
    (0..w * h)
        .map(|i| {
            let uv = [
                ((i % w) as f32 + 0.5) / w as f32,
                ((i / w) as f32 + 0.5) / h as f32,
            ];
            let primary = m
                .mask
                .as_ref()
                .map_or([97. / 255.; 4], |img| sample(img, uv));
            let secondary = m.secondary.as_ref().map_or([0.; 4], |img| sample(img, uv));
            let mask = if m.independent_masks {
                [
                    primary[0],
                    primary[1],
                    primary[2],
                    primary[3],
                    secondary[0],
                    secondary[1],
                    secondary[2],
                    secondary[3],
                ]
            } else {
                std::array::from_fn(|i| primary[i % 4].max(secondary[i % 4] * 0.5))
            };
            let [x, y] = uv.map(|v| v - 0.5);
            let polar = [(y * 1.15).atan2(x) / TAU + 0.5, x.hypot(y * 1.15)];
            Point {
                xy: [x, y],
                polar,
                mask,
            }
        })
        .collect()
}

fn frame(m: &FoilPreviewMaterial, face: &RgbaImage, points: &[Point], t: f32) -> RgbaImage {
    let distortion = m
        .distortion
        .each_ref()
        .map(|d| d.as_ref().map(|d| (d, d.motion.at(t))));
    let mut layers: Vec<_> = m
        .layers
        .iter()
        .map(|l| {
            (
                l.mask_channel(m.independent_masks),
                l,
                l.motion.at(t),
                l.strength(t),
            )
        })
        .collect();
    layers.sort_by_key(|(_, l, _, _)| l.channel());
    let mut out = face.clone();
    for (dst, p) in out.pixels_mut().zip(points) {
        let [w1, w2] = distortion.each_ref().map(|d| {
            let Some((d, mapping)) = d else {
                return [0.; 2];
            };
            let tex = sample(&d.image, mapping.uv(p));
            std::array::from_fn(|i| (tex[i] * 2. - 1.) * d.intensity[i])
        });
        // A distortion-only material also moves the painting itself. Keep
        // wrapped sampling for repeating effects, but clamp at the art edges.
        let shift: Pair = std::array::from_fn(|i| w1[i] * p.mask[2] + w2[i] * p.mask[6]);
        let mut rgb = if shift != [0.; 2] {
            let uv = std::array::from_fn(|i| {
                let edge = 0.5 / [face.width(), face.height()][i] as f32;
                (p.xy[i] + 0.5 + shift[i] * [0.5, -0.5][i]).clamp(edge, 1. - edge)
            });
            sample(face, uv)
        } else {
            dst.0.map(|v| v as f32 / 255.)
        };
        for (channel, l, mapping, strength) in &layers {
            let amount = (p.mask[*channel] * strength).clamp(0., 1.);
            if amount == 0. {
                continue;
            }
            let mut uv = mapping.uv(p);
            for i in 0..2 {
                uv[i] += match l.warp {
                    1 => w1[i],
                    2 => w2[i],
                    3 => w1[i] + w2[i],
                    _ => 0.,
                };
            }
            let effect = sample(&l.image, uv);
            let a = amount * effect[3];
            for i in 0..3 {
                rgb[i] += a * match l.blend {
                    3 => effect[i] - rgb[i],
                    2 => (1. - rgb[i]) * effect[i],
                    _ => effect[i],
                };
            }
        }
        rgb[3] = 1.;
        *dst = Rgba(rgb.map(|v| (v * 255.).round() as u8));
    }
    out
}

pub fn render_layers_preview(
    material: &FoilPreviewMaterial,
    face: &RgbaImage,
) -> Result<FoilPreviewSequence> {
    let (width, height) = (320, 386);
    let face = resize_lanczos3(face, width, height)?;
    for image in material
        .mask
        .iter()
        .chain(&material.secondary)
        .chain(material.layers.iter().map(|l| &l.image))
        .chain(material.distortion.iter().flatten().map(|d| &d.image))
    {
        ensure!(!image.is_empty(), "预览贴图为空");
    }
    let points = points(material, width, height);
    let render = |i: f32| frame(material, &face, &points, i / FPS as f32);
    let frames = (0..FRAMES)
        .into_par_iter()
        .map(|i| {
            let mut image = render(i as f32);
            // Speeds are independent. Blend into the pre-roll for a continuous loop.
            let left = FRAMES - i;
            if left < 8 {
                let k = left as f32 / 8.;
                let weight = k * k * (3. - 2. * k);
                for (a, b) in image.iter_mut().zip(render(-(left as f32)).iter()) {
                    *a = (*b as f32 + (*a as f32 - *b as f32) * weight).round() as u8;
                }
            }
            image
        })
        .collect();
    Ok(FoilPreviewSequence {
        width,
        height,
        fps: FPS,
        backend: FoilPreviewBackend::SoftwareLayers,
        frames,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn solid(rgb: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(1, 1, Rgba(rgb))
    }
    fn motion() -> Motion {
        Motion {
            u: 0.,
            v: 0.,
            angle: 0.,
            rotation: 0.,
            fixed: 0.,
            offset: [0.; 2],
            scale: [1.; 2],
            motion: 1,
            spiral: 0.,
            radial: false,
        }
    }
    fn layer(kind: &str, blend: i32, color: [u8; 4]) -> FoilLayer {
        FoilLayer {
            image: solid(color),
            kind: kind.into(),
            motion: motion(),
            flash: false,
            speed: 1.,
            minimum: 0.,
            maximum: 1.,
            warp: 0,
            blend,
            alpha: 1.,
        }
    }
    #[test]
    fn full_sequence_loops_with_nonperiodic_flash() {
        let mut light = layer("_Front1", 1, [255, 0, 0, 255]);
        light.flash = true;
        light.speed = 0.5;
        let material = FoilPreviewMaterial {
            layers: vec![light],
            mask: Some(solid([0, 0, 255, 255])),
            ..Default::default()
        };
        let sequence = render_layers_preview(&material, &solid([0, 0, 50, 255])).unwrap();
        assert_eq!(sequence.backend, FoilPreviewBackend::SoftwareLayers);
        assert_eq!(
            (sequence.width, sequence.height, sequence.fps),
            (320, 386, 24)
        );
        assert_eq!(sequence.frames.len(), 72);
        assert!(sequence.frames.iter().all(|f| f.dimensions() == (320, 386)));
        assert_eq!(sequence.frames[0][(0, 0)].0, [0, 0, 50, 255]);
        assert_eq!(sequence.frames[24][(0, 0)].0, [255, 0, 50, 255]);
        assert!(sequence.frames[71][(0, 0)][0] < 15);
    }

    #[test]
    fn masks_order_blends_and_pulse() {
        let mut front = layer("_Front1", 3, [0, 0, 255, 255]);
        front.flash = true;
        let m = FoilPreviewMaterial {
            mask: Some(solid([255, 255, 0, 0])),
            secondary: Some(solid([0, 0, 255, 255])),
            layers: vec![
                front,
                layer("_Middle1", 2, [128, 0, 0, 255]),
                layer("_Back1", 1, [64, 0, 0, 255]),
            ],
            ..Default::default()
        };
        let points = points(&m, 1, 1);
        let face = solid([0; 4]);
        assert_eq!(frame(&m, &face, &points, 0.)[(0, 0)].0, [160, 0, 0, 255]);
        assert_eq!(frame(&m, &face, &points, 0.5)[(0, 0)].0, [80, 0, 128, 255]);
    }
    #[test]
    fn custom_masks_preserve_rgba_slots_and_independent_displacement() {
        let mut m = FoilPreviewMaterial {
            independent_masks: true,
            mask: Some(solid([0, 255, 0, 0])),
            secondary: Some(solid([255, 0, 255, 255])),
            layers: vec![
                layer("_Back1", 1, [48, 0, 0, 255]),
                layer("_Back3", 1, [255, 0, 0, 255]),
                layer("_Middle2", 1, [0, 255, 0, 255]),
                layer("_Middle4", 1, [0, 49, 0, 255]),
                layer("_Front1", 1, [0, 0, 255, 255]),
                layer("_Front4", 1, [0, 0, 50, 255]),
            ],
            ..Default::default()
        };
        let output = frame(&m, &solid([0; 4]), &points(&m, 1, 1), 0.);
        assert_eq!(output[(0, 0)].0, [48, 49, 50, 255]);
        m.layers.clear();
        m.distortion = [-0.5, 0.5].map(|amount| {
            Some(Distortion {
                image: solid([255; 4]),
                intensity: [amount, 0.],
                motion: motion(),
            })
        });
        let face = RgbaImage::from_fn(4, 1, |x, _| Rgba([60 * x as u8, 0, 0, 255]));
        let actual = frame(&m, &face, &points(&m, 4, 1), 0.);
        assert_eq!(actual[(1, 0)][0], 120);
        std::mem::swap(&mut m.mask, &mut m.secondary);
        let actual = frame(&m, &face, &points(&m, 4, 1), 0.);
        assert_eq!(actual[(1, 0)][0], 0);
    }
    #[test]
    fn repeat_filter_and_combined_warp() {
        let mut l = layer("_Back", 1, [0; 4]);
        l.image = RgbaImage::from_fn(2, 1, |x, _| Rgba([255 * x as u8, 0, 0, 255]));
        assert_eq!(sample(&l.image, [-1., 0.])[0], 0.5);
        l.warp = 3;
        let m = FoilPreviewMaterial {
            mask: Some(solid([255; 4])),
            layers: vec![l],
            distortion: std::array::from_fn(|_| {
                Some(Distortion {
                    image: solid([255; 4]),
                    intensity: [0.125, 0.],
                    motion: motion(),
                })
            }),
            ..Default::default()
        };
        assert_eq!(
            frame(&m, &solid([0; 4]), &points(&m, 1, 1), 0.)[(0, 0)][0],
            255
        );
    }
    #[test]
    fn distortion_moves_the_painting_inside_the_mask_and_clamps_the_edges() {
        let face = RgbaImage::from_fn(4, 1, |x, _| Rgba([60 * x as u8, 0, 0, 255]));
        let m = FoilPreviewMaterial {
            mask: Some(RgbaImage::from_fn(4, 1, |x, _| {
                Rgba([if x == 0 { 0 } else { 255 }; 4])
            })),
            distortion: [
                Some(Distortion {
                    image: solid([255; 4]),
                    intensity: [0.5, 0.],
                    motion: motion(),
                }),
                None,
            ],
            ..Default::default()
        };
        let actual = frame(&m, &face, &points(&m, 4, 1), 0.);
        assert_eq!(
            actual.pixels().map(|p| p[0]).collect::<Vec<_>>(),
            [0, 120, 180, 180]
        );
    }
    #[test]
    fn motion_modes() {
        let p = Point {
            xy: [0.25, 0.],
            polar: [0.5, 0.25],
            mask: [0.; 8],
        };
        let mut m = Motion {
            u: 1.,
            rotation: 0.25,
            motion: 2,
            ..motion()
        };
        assert_eq!(m.at(1.).uv(&p), [1.75, 0.5]);
        m.motion = 3;
        assert_eq!(m.at(1.).uv(&p), [0.5, 0.25]);
        m.motion = 4;
        m.spiral = 1.;
        assert_eq!(m.at(1.).uv(&p), [1.75, 0.75]);
        m.radial = true;
        assert_eq!(m.at(1.).uv(&p), [51., 25.]);
    }
}
