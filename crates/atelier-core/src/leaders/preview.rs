//! Android WebView preview only. Some devices silently sample an 8192-wide
//! texture as opaque black. Keep the texels and the original Spine geometry:
//! move complete regions onto smaller pages, including a bilinear sampling rim.
use anyhow::{ensure, Context, Result};
use atelier_tex::{write_png, RgbaImage};

const LIMIT: u32 = 4096;

struct Part<'a> {
    lines: &'a [&'a str],
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    rotated: bool,
    dest_x: u32,
    dest_y: u32,
}

fn field<'a>(lines: &[&'a str], key: &str) -> Option<&'a str> {
    lines.iter().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim())
    })
}

fn numbers<const N: usize>(s: &str) -> Option<[u32; N]> {
    let mut values = s.split(',').map(|v| v.trim().parse::<u32>().ok());
    let mut parsed = [0; N];
    for value in &mut parsed {
        *value = values.next()??;
    }
    values.next().is_none().then_some(parsed)
}

impl<'a> Part<'a> {
    fn parse(lines: &'a [&'a str]) -> Option<Self> {
        let [x, y, width, height] = numbers(field(lines, "bounds")?)?;
        let rotated = match field(lines, "rotate") {
            None | Some("false" | "0" | "180") => false,
            Some("true" | "90" | "270") => true,
            _ => return None,
        };
        Some(Self {
            lines,
            x,
            y,
            width,
            height,
            rotated,
            dest_x: 0,
            dest_y: 0,
        })
    }

    fn packed_size(&self) -> (u32, u32) {
        if self.rotated {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    fn write(&self, dst: &mut RgbaImage, src: &RgbaImage, text: &mut String) {
        use std::fmt::Write;
        for line in self.lines {
            if line
                .split_once(':')
                .is_some_and(|(key, _)| key.trim() == "bounds")
            {
                writeln!(
                    text,
                    "bounds:{},{},{},{}",
                    self.dest_x, self.dest_y, self.width, self.height
                )
                .unwrap();
            } else {
                writeln!(text, "{line}").unwrap();
            }
        }
        let (w, h) = self.packed_size();
        // Copy premultiplied pixels unchanged, plus a one-pixel guard for
        // filtering. At an original page edge duplicate the outermost texel.
        let src_stride = src.width() as usize * 4;
        let dst_stride = dst.width() as usize * 4;
        let bytes = w as usize * 4;
        let src_pixels = src.as_raw();
        let dst_pixels: &mut [u8] = dst.as_mut();
        for row in 0..h + 2 {
            let sy = (self.y + row).saturating_sub(1).min(src.height() - 1);
            let from = sy as usize * src_stride + self.x as usize * 4;
            let to = (self.dest_y + row - 1) as usize * dst_stride + self.dest_x as usize * 4;
            dst_pixels[to..to + bytes].copy_from_slice(&src_pixels[from..from + bytes]);
            let left = if self.x == 0 { from } else { from - 4 };
            let right = if self.x + w == src.width() {
                from + bytes - 4
            } else {
                from + bytes
            };
            dst_pixels[to - 4..to].copy_from_slice(&src_pixels[left..left + 4]);
            dst_pixels[to + bytes..to + bytes + 4].copy_from_slice(&src_pixels[right..right + 4]);
        }
    }
}

struct Shelf {
    y: u32,
    height: u32,
    used: u32,
}

#[derive(Default)]
struct Page<'a> {
    shelves: Vec<Shelf>,
    parts: Vec<Part<'a>>,
    width: u32,
    height: u32,
}

fn layout<'a>(regions: &'a [&'a str], dimensions: (u32, u32), limit: u32) -> Option<Vec<Page<'a>>> {
    let (width, height) = dimensions;
    let mut parts = Vec::new();
    let mut remaining = regions;
    let mut area = 0u64;
    while !remaining.is_empty() {
        let end = remaining
            .iter()
            .skip(1)
            .position(|line| !line.contains(':'))
            .map_or(remaining.len(), |n| n + 1);
        let part = Part::parse(&remaining[..end])?;
        let (w, h) = part.packed_size();
        if w == 0
            || h == 0
            || w > limit - 2
            || h > limit - 2
            || part.x.checked_add(w)? > width
            || part.y.checked_add(h)? > height
        {
            return None;
        }
        area += u64::from(w) * u64::from(h);
        if area > u64::from(width) * u64::from(height) || parts.len() >= 4096 {
            return None;
        }
        parts.push(part);
        remaining = &remaining[end..];
    }
    parts.sort_by_key(|p| {
        let (w, h) = p.packed_size();
        std::cmp::Reverse((h, w))
    });
    let mut pages: Vec<Page<'a>> = Vec::new();
    for mut part in parts {
        let (w, h) = part.packed_size();
        let (w, h) = (w + 2, h + 2);
        let best = pages
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                p.shelves
                    .iter()
                    .enumerate()
                    .filter(move |(_, r)| r.used + w <= limit && r.height >= h)
                    .map(move |(j, r)| (r.height - h, limit - r.used - w, i, j))
            })
            .min();
        let (i, j) = if let Some((_, _, i, j)) = best {
            (i, j)
        } else {
            let i = pages
                .iter()
                .position(|p| p.height + h <= limit)
                .unwrap_or(pages.len());
            if i == pages.len() {
                if pages.len() >= 12 {
                    return None;
                }
                pages.push(Page::default());
            }
            let p = &mut pages[i];
            let j = p.shelves.len();
            p.shelves.push(Shelf {
                y: p.height,
                height: h,
                used: 0,
            });
            p.height += h;
            (i, j)
        };
        let page = &mut pages[i];
        let shelf = &mut page.shelves[j];
        part.dest_x = shelf.used + 1;
        part.dest_y = shelf.y + 1;
        shelf.used += w;
        page.width = page.width.max(shelf.used);
        page.parts.push(part);
    }
    (!pages.is_empty()).then_some(pages)
}

/// The browser computes UVs from the declared page dimensions. Legacy layouts
/// (or individual sprites larger than a page) keep their original declarations
/// and only the temporary image is reduced, never the original game texture.
pub fn encode(
    atlas: &str,
    mut load: impl FnMut(&str) -> Result<RgbaImage>,
    mut emit: impl FnMut(&str, Vec<u8>),
) -> Result<String> {
    let lines = atlas.lines().map(str::trim).collect::<Vec<_>>();
    let mut output = String::with_capacity(atlas.len());
    for (index, section) in lines
        .split(|line| line.is_empty())
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        let name = section[0].trim_start_matches('\u{feff}');
        let stem = name.strip_suffix(".png").context("未识别的主战者图集页")?;
        let image = load(stem)?;
        let (width, height) = image.dimensions();
        let head = 1 + section[1..]
            .iter()
            .take_while(|line| line.contains(':'))
            .count();
        let headers = &section[1..head];
        let size = field(headers, "size").and_then(numbers::<2>);
        let large = width.max(height) > LIMIT;
        let pages = if large && size == Some([width, height]) {
            layout(&section[head..], (width, height), LIMIT)
        } else {
            None
        };
        if let Some(pages) = pages {
            for (number, page) in pages.into_iter().enumerate() {
                let target = format!("preview_{index}_{number}.png");
                let mut pixels = RgbaImage::new(page.width, page.height);
                output.push_str(&format!("{target}\nsize:{},{}\n", page.width, page.height));
                for line in headers {
                    if !line
                        .split_once(':')
                        .is_some_and(|(key, _)| key.trim() == "size")
                    {
                        output.push_str(line);
                        output.push('\n');
                    }
                }
                for part in page.parts {
                    part.write(&mut pixels, &image, &mut output);
                }
                output.push('\n');
                emit(&target, write_png(&pixels)?);
            }
        } else {
            let pixels = if large {
                let divisor = width.max(height).div_ceil(LIMIT);
                // Average source pixels directly. A two-pass floating point
                // resize would need a second, much larger intermediate on Android.
                image::imageops::thumbnail(
                    &image,
                    width.div_ceil(divisor),
                    height.div_ceil(divisor),
                )
            } else {
                image
            };
            output.push_str(name);
            output.push('\n');
            for line in &section[1..] {
                output.push_str(line);
                output.push('\n');
            }
            output.push('\n');
            emit(name, write_png(&pixels)?);
        }
    }
    ensure!(!output.is_empty(), "主战者图集为空");
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn wide_page_preserves_colour_rotation_and_offsets() {
        let atlas = "test.png\r\nsize:4104,10\r\nfilter:Linear,Linear\r\npma:true\r\n\
                     body\nbounds:1,1,4060,8\narm\nbounds:4062,0,10,42\nrotate:90\noffsets:1,3,12,48\n\n\
                     small.png\nsize:10,10\nfilter:Linear,Linear\nface\nbounds:0,0,10,10\n";
        let original = RgbaImage::from_fn(4104, 10, |x, y| {
            image::Rgba([(x % 203) as u8, y as u8, 80, 120])
        });
        let mut pages = HashMap::new();
        let converted = encode(
            atlas,
            |name| {
                Ok(if name == "test" {
                    original.clone()
                } else {
                    RgbaImage::new(10, 10)
                })
            },
            |name, png| {
                pages.insert(
                    name.to_owned(),
                    image::load_from_memory(&png).unwrap().into_rgba8(),
                );
            },
        )
        .unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(converted.matches("pma:true").count(), 1);
        assert!(converted.contains("arm\nbounds:1,1,10,42\nrotate:90\noffsets:1,3,12,48"));
        assert!(converted.contains("small.png\nsize:10,10"));
        let packed = &pages["preview_0_0.png"];
        assert!(converted.contains("body\nbounds:1,13,4060,8"));
        for y in 0..10 {
            for x in 0..42 {
                assert_eq!(
                    packed.get_pixel(x + 1, y + 1),
                    original.get_pixel(4062 + x, y)
                );
            }
        }
        assert_eq!(packed.get_pixel(43, 11), original.get_pixel(4103, 9));
        assert_eq!(packed.get_pixel(4060, 20), original.get_pixel(4060, 8));
        assert_eq!(packed.get_pixel(0, 12), original.get_pixel(0, 0));
        assert_eq!(packed.get_pixel(4061, 21), original.get_pixel(4061, 9));
    }

    #[test]
    fn splits_across_pages_and_rejects_out_of_bounds() {
        let rows = [
            "face",
            "bounds:0,0,9,10",
            "body",
            "bounds:9,0,10,7",
            "rotate:270",
            "hand",
            "bounds:16,0,8,9",
            "rotate:180",
        ];
        let pages = layout(&rows, (24, 10), 12).unwrap();
        assert_eq!(pages.len(), 3);
        assert_eq!((pages[0].width, pages[0].height), (11, 12));
        assert_eq!((pages[1].width, pages[1].height), (9, 12));
        assert_eq!((pages[2].width, pages[2].height), (10, 11));
        assert!(layout(&rows, (23, 10), 12).is_none());
        assert!(layout(&["bad", "bounds:4294967295,0,2,2"], (24, 10), 12).is_none());
    }

    #[test]
    fn oversized_single_region_keeps_logical_size() {
        let atlas = "big.png\nsize:8192,2\nfilter:Linear,Linear\nlong\nbounds:0,0,8192,2\n";
        let result = encode(
            atlas,
            |_| {
                Ok(RgbaImage::from_fn(8192, 2, |x, _| {
                    image::Rgba([if x % 2 == 0 { 20 } else { 60 }, 32, 64, 128])
                }))
            },
            |name, png| {
                assert_eq!(name, "big.png");
                let reduced = image::load_from_memory(&png).unwrap().into_rgba8();
                assert_eq!(reduced.dimensions(), (4096, 1));
                assert_eq!(reduced.get_pixel(4095, 0).0, [40, 32, 64, 128]);
            },
        )
        .unwrap();
        assert_eq!(result.trim(), atlas.trim());
    }
}
