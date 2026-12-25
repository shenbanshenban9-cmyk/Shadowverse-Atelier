//! Resolve and decode resources on the worker. Never write into the source asset tree.
use anyhow::{Context, Result};
use eframe::egui::ColorImage;
use image::{codecs::webp::WebPDecoder, AnimationDecoder, ImageDecoder};
use std::{
    env, fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::Duration,
};

pub struct Assets {
    pub data: PathBuf,
    roots: Vec<PathBuf>,
}

impl Assets {
    pub fn discover(override_dir: Option<PathBuf>) -> Result<Self> {
        let exe = env::current_exe()?;
        let bin = exe.parent().context("无法定位程序目录")?;
        let mut roots = vec![
            bin.to_owned(),
            bin.join("desktop_app"),
            bin.join("../Resources"),
        ];
        let dev = bin
            .ancestors()
            .find(|p| p.join("crates/atelier-desktop/Cargo.toml").is_file());
        // Tests and debug builds may use a shared CARGO_TARGET_DIR outside this checkout.
        #[cfg(any(test, debug_assertions))]
        let dev = dev.or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .filter(|root| root.join("desktop_app").is_dir())
        });
        if let Some(root) = dev {
            roots.extend([root.join("desktop_app"), root.to_owned()]);
        }
        let release = bin.join("影之工坊数据");
        let data = override_dir
            .or_else(|| {
                env::var_os("SZB_CRAFT_DATA")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| match dev {
                Some(root) if !release.exists() => root.join("用户数据"),
                _ => release,
            });
        Ok(Self {
            data: std::path::absolute(data)?,
            roots,
        })
    }

    fn file(&self, name: &str) -> Option<PathBuf> {
        self.roots
            .iter()
            .map(|root| root.join(name))
            .find(|p| p.is_file())
    }

    pub fn key(&self) -> Result<Vec<u8>> {
        Ok(fs::read(
            self.file("candidate.bin")
                .context("找不到 candidate.bin，请检查安装目录")?,
        )?)
    }

    pub fn audio(&self) -> Option<PathBuf> {
        self.roots
            .iter()
            .map(|root| root.join("audio"))
            .find(|p| p.is_dir())
    }

    pub fn guide(&self) -> String {
        self.file("初次使用指南.md")
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_else(|| include_str!("../../../初次使用指南.md").to_owned())
    }

    fn leader_paths(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.roots[0].clone()];
        if let Some(root) = self.roots.last().filter(|p| p.join("dist").is_dir()) {
            let dist = root.join("dist");
            roots.push(dist.clone());
            let mut packages: Vec<_> = fs::read_dir(dist)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            packages.sort();
            roots.extend(packages.into_iter().rev());
        }
        roots.extend_from_slice(&self.roots[1..]);
        roots
            .into_iter()
            .map(|p| p.join("hero1223/leader_idle.webp"))
            .collect()
    }

    pub fn covers(&self) -> [Option<ColorImage>; 4] {
        [
            "hero1223/tile0.webp",
            "hero1223/tile1.webp",
            "home_entry.webp",
            "hero1223/hero.png",
        ]
        .map(|name| {
            let path = self.file(name)?;
            // The bundled Spine page contains disjoint limbs, not a rendered portrait.
            if name.ends_with("hero.png") && path.with_extension("atlas").is_file() {
                return None;
            }
            decode(&path)
        })
    }
}

pub struct IdleFrame {
    pub image: Arc<ColorImage>,
    pub delay: Duration,
}

// Decode away from both the UI and the game worker. Publish the first pose as
// soon as it is available, and stop if the window closes during decoding.
pub fn load_leader() -> mpsc::Receiver<IdleFrame> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("leader-idle".into())
        .spawn(move || {
            if let Ok(assets) = Assets::discover(None) {
                for path in assets.leader_paths() {
                    if fs::metadata(&path).is_ok_and(|m| m.len() <= 64 << 20) {
                        if let Ok(bytes) = fs::read(path) {
                            if decode_leader(&bytes, &tx).is_ok() {
                                return;
                            }
                        }
                    }
                }
            }
            // Baked from desktop_app/hero1223, skin JP, 00_idle, original 620×415 viewport.
            let _ = decode_leader(include_bytes!("../assets/hero1223/leader_idle.webp"), &tx);
        });
    rx
}

fn decode_leader(bytes: &[u8], tx: &mpsc::Sender<IdleFrame>) -> Result<()> {
    let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    anyhow::ensure!(decoder.has_animation() && (1..=2_000_000).contains(&pixels));
    decoder.set_background_color(image::Rgba([0; 4]))?;
    let mut count = 0;
    for frame in decoder.into_frames().take(500) {
        let Ok(frame) = frame else { break };
        if pixels * (count + 1) * 4 > 192 << 20 {
            break;
        }
        let (ms, den) = frame.delay().numer_denom_ms();
        let delay = Duration::from_secs_f64(f64::from(ms) / f64::from(den) / 1000.);
        let image =
            ColorImage::from_rgba_unmultiplied([w as usize, h as usize], frame.buffer().as_raw());
        if tx
            .send(IdleFrame {
                image: Arc::new(image),
                delay: if delay.is_zero() {
                    Duration::from_millis(50)
                } else {
                    delay
                },
            })
            .is_err()
        {
            return Ok(());
        }
        count += 1;
    }
    anyhow::ensure!(count > 0);
    Ok(())
}

#[test]
fn decodes_transparent_animation_with_per_frame_delays() {
    // Animation container around two independently encoded lossless WebP payloads.
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend(tag);
        out.extend((payload.len() as u32).to_le_bytes());
        out.extend(payload);
        if payload.len() % 2 == 1 {
            out.push(0);
        }
    }
    let mut body = b"WEBP".to_vec();
    chunk(&mut body, b"VP8X", &[0x12, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
    chunk(&mut body, b"ANIM", &[0; 6]);
    for (ms, alpha) in [(50, 255), (85, 0)] {
        let mut still = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut still)
            .encode(
                &[255, 0, 0, alpha].repeat(4),
                2,
                2,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        let mut frame = vec![0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, ms, 0, 0, 2];
        frame.extend(&still[12..]);
        chunk(&mut body, b"ANMF", &frame);
    }
    let mut bytes = Vec::new();
    chunk(&mut bytes, b"RIFF", &body);
    let (tx, rx) = mpsc::channel();
    decode_leader(&bytes, &tx).unwrap();
    let frames: Vec<_> = rx.try_iter().collect();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].delay, Duration::from_millis(50));
    assert_eq!(frames[1].delay, Duration::from_millis(85));
    assert_eq!(frames[0].image.pixels[0].a(), 255);
    assert_eq!(frames[1].image.pixels[0].a(), 0);
}

fn decode(path: &Path) -> Option<ColorImage> {
    let image = image::open(path).ok()?;
    let pixels = if image.width().max(image.height()) > 1600 {
        image.thumbnail(1600, 1600)
    } else {
        image
    }
    .into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        pixels.as_raw(),
    ))
}
