//! The four even-odd paths in desktop_app/index.html, in the original 208×206 view box.
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, TextureHandle, Ui, Vec2};

const PATHS: [&str; 4] = [
    "M7 4H58V37H7ZM16 12V17H49V12ZM16 24V29H49V24ZM27 36H37V44H62V52H3V44H27ZM9 57H57V77H37V90Q37 99 25 99H19L16 90H24Q27 90 27 86V77H9ZM18 64V70H48V64ZM12 79L20 83L7 96L1 91ZM44 79L54 85L49 93L38 85ZM89 1L98 9Q86 21 65 32L60 23ZM90 28L99 36Q84 51 66 62L60 54ZM92 55L101 64Q83 85 58 99L52 90Z",
    "M47 2L57 0L66 16L56 20ZM8 19H95V31Q75 54 39 77Q47 88 99 86L96 98H54Q37 98 29 86L9 99L3 89L23 72Q52 55 74 32H8Z",
    "M6 12H95V25H57V81H99V95H2V81H43V25H6Z",
    "M13 7H25V31H36V43H25V71L37 67L38 79L3 92L0 80L13 76V43H2V31H13ZM58 3L71 0L77 15L65 19ZM40 18H99V30H67V39H94L91 78Q89 98 76 98H64L60 86H72Q79 86 79 77L82 51H65Q61 79 43 99L32 90Q54 68 54 30H40Z",
];
const W: usize = 208 * 3;
const H: usize = 206 * 3;
const CELL: usize = 9;

// Only absolute integer commands are used in these constants. Flatten quadratics
// before scan conversion so counters and overlapping strokes follow even-odd fill.
fn rasterize() -> Vec<u8> {
    let mut mask = vec![0; W * H];
    for (i, path) in PATHS.iter().enumerate() {
        let origin = vec2((i % 2 * 107) as f32, (i / 2 * 106) as f32);
        let mut edges = Vec::new();
        let mut first = Pos2::ZERO;
        let mut p = first;
        let mut bytes = path.bytes().peekable();
        while let Some(op) = bytes.next() {
            let mut num = || {
                bytes.next_if_eq(&b' ');
                let mut n = 0.;
                while let Some(d) = bytes.next_if(u8::is_ascii_digit) {
                    n = n * 10. + (d - b'0') as f32;
                }
                n
            };
            let end = match op {
                b'M' => {
                    first = pos2(num(), num());
                    p = first;
                    continue;
                }
                b'H' => pos2(num(), p.y),
                b'V' => pos2(p.x, num()),
                b'L' => pos2(num(), num()),
                b'Q' => {
                    let (start, control, end) = (p, pos2(num(), num()), pos2(num(), num()));
                    for step in 1..16 {
                        let t = step as f32 / 16.;
                        let next = start.lerp(control, t).lerp(control.lerp(end, t), t);
                        edges.push((p, next));
                        p = next;
                    }
                    end
                }
                b'Z' => first,
                _ => unreachable!(),
            };
            edges.push((p, end));
            p = end;
        }
        let mut xs = Vec::new();
        for (row, line) in mask.as_chunks_mut::<W>().0.iter_mut().enumerate() {
            let y = (row as f32 + 0.5) / 3. - origin.y;
            xs.clear();
            for &(a, b) in &edges {
                if (a.y > y) != (b.y > y) {
                    let x = a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
                    xs.push(((origin.x + x) * 3.).round() as usize);
                }
            }
            xs.sort_unstable();
            for pair in xs.as_chunks::<2>().0 {
                line[pair[0]..pair[1]].fill(255);
            }
        }
    }
    mask
}

struct Particle {
    uv: Rect,
    noise: Vec2,
    phase: f32,
    size: f32,
    offset: Vec2,
    z: f32,
    blend: f32,
}
fn particles(mask: &[u8]) -> Vec<Particle> {
    let mut points = Vec::new();
    let mut seed = 1223_u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f32 / u32::MAX as f32
    };
    let uv = |x: usize, y: usize| pos2(x as f32 / W as f32, y as f32 / H as f32);
    for y in (0..H).step_by(CELL) {
        for x in (0..W).step_by(CELL) {
            let (end_x, end_y) = ((x + CELL).min(W), (y + CELL).min(H));
            if (y..end_y).any(|row| mask[row * W + x..row * W + end_x].contains(&255)) {
                points.push(Particle {
                    uv: Rect::from_min_max(uv(x, y), uv(end_x, end_y)),
                    noise: Vec2::angled(random() * std::f32::consts::TAU) * 3.5,
                    phase: random() * std::f32::consts::TAU,
                    size: 0.86 + random() * 0.33,
                    offset: Vec2::ZERO,
                    z: 0.,
                    blend: 0.,
                });
            }
        }
    }
    points
}
impl Particle {
    fn step(&mut self, delta: Option<Vec2>, radius: f32, time: f32, ease: f32) {
        let (mut offset, mut z, mut blend) = (Vec2::ZERO, 0., 0.);
        if let Some(d) = delta.filter(|d| d.length_sq() < radius * radius) {
            let dist = d.length();
            let u = dist / radius;
            let depth = (1. - u * u).powi(3);
            offset = d / dist.max(1.) * (u * (1. - u).powi(2) * 44.) + self.noise * depth;
            offset.y += (time * 5. + self.phase).sin() * depth * 2.;
            z = depth * 25.;
            blend = ((1. - u) * 2.2).min(1.);
        }
        self.offset += (offset - self.offset) * ease;
        self.z += (z - self.z) * ease;
        self.blend += (blend - self.blend) * ease;
        if self.blend < 0.015 && blend == 0. {
            self.blend = 0.;
            self.z = 0.;
            self.offset = Vec2::ZERO;
        }
    }
}

pub(super) struct Title {
    mask: TextureHandle,
    points: Vec<Particle>,
    moving: bool,
}
impl Title {
    pub fn new(ui: &Ui) -> Self {
        let mask = rasterize();
        Self {
            points: particles(&mask),
            moving: false,
            mask: ui.ctx().load_texture(
                "title",
                egui::ColorImage::new(
                    [W, H],
                    mask.into_iter().map(Color32::from_white_alpha).collect(),
                ),
                egui::TextureOptions::LINEAR,
            ),
        }
    }
    pub fn paint(
        &mut self,
        ui: &Ui,
        rect: Rect,
        pointer: Option<Pos2>,
        time: f32,
        ease: f32,
    ) -> bool {
        let ink = if ui.visuals().dark_mode {
            Color32::from_rgb(245, 247, 255)
        } else {
            Color32::from_rgb(8, 9, 11)
        };
        let pointer = pointer.filter(|p| rect.contains(*p));
        if pointer.is_none() && !self.moving {
            ui.painter().image(
                self.mask.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                ink,
            );
            return false;
        }
        let mut base = egui::Mesh::with_texture(self.mask.id());
        let mut dots = egui::Mesh::default();
        let to_screen = |uv: Pos2| rect.min + uv.to_vec2() * rect.size();
        self.moving = false;
        for p in &mut self.points {
            let center = to_screen(p.uv.center());
            p.step(
                pointer.map(|pos| center - pos),
                (rect.width() * 0.19).min(62.),
                time,
                ease,
            );
            let cell = Rect::from_min_max(to_screen(p.uv.min), to_screen(p.uv.max));
            base.add_rect_with_uv(cell, p.uv, ink.gamma_multiply(1. - p.blend));
            if p.blend > 0. {
                self.moving = true;
                let size = cell.width() * p.size * 200. / (200. + p.z);
                let pos = center + p.offset + vec2(0., p.z * 0.25);
                dots.add_colored_rect(
                    Rect::from_center_size(pos, Vec2::splat(size)),
                    ink.gamma_multiply(p.blend * (1. - p.z / 115.)),
                );
            }
        }
        ui.painter().add(base);
        ui.painter().add(dots);
        self.moving
    }
}

#[test]
fn all_four_glyphs_scatter_and_converge() {
    let mut points = particles(&rasterize());
    assert!(
        (1500..=2500).contains(&points.len()),
        "{} particles",
        points.len()
    );
    for i in 0..4 {
        let p = points
            .iter_mut()
            .find(|p| {
                let c = p.uv.center();
                (c.x > 0.5) == (i % 2 == 1) && (c.y > 0.5) == (i >= 2)
            })
            .unwrap();
        let ease = 1. - (-16_f32 / 86.).exp();
        p.step(Some(vec2(10., 0.)), 45., 0., ease);
        assert!(p.z > 0. && p.blend > 0. && p.offset != Vec2::ZERO);
        for _ in 0..40 {
            p.step(None, 45., 0., ease);
        }
        assert_eq!((p.z, p.blend, p.offset), (0., 0., Vec2::ZERO));
    }
}
