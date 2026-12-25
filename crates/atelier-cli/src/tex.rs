use atelier_tex::{
    cubemap::{project_cubemap_faces, Mat3, STAGE_101_BASIS},
    decode, encode_mip_chain,
    header::make_header,
    read_png, write_png, DecodeOptions, EncodeOptions, TextureFormat, MAX_BYTES,
};
use clap::Subcommand;
use std::{
    error::Error,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub enum Tex {
    Encode {
        #[arg(long = "in")]
        input: PathBuf,
        #[arg(long, value_parser = parse_format)]
        format: TextureFormat,
        #[arg(long)]
        mipmaps: bool,
        #[arg(long)]
        flip: bool,
        #[arg(long)]
        out: PathBuf,
    },
    Decode {
        #[arg(long = "in")]
        input: PathBuf,
        #[arg(long)]
        width: u32,
        #[arg(long)]
        height: u32,
        #[arg(long, value_parser = parse_format)]
        format: TextureFormat,
        #[arg(long)]
        flip: bool,
        #[arg(long)]
        out: PathBuf,
    },
    ProjectCubemap {
        #[arg(long = "in")]
        input: PathBuf,
        #[arg(long)]
        size: u32,
        #[arg(long)]
        compatibility: bool,
        /// Row-major camera matrix, defaults to stage 101.
        #[arg(long, allow_hyphen_values = true, value_parser = parse_basis)]
        basis: Option<Mat3>,
        #[arg(long)]
        out: PathBuf,
    },
    MakeHeader {
        #[arg(long)]
        original: PathBuf,
        #[arg(long)]
        header: PathBuf,
        #[arg(long)]
        replacement: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

fn parse_format(s: &str) -> Result<TextureFormat, String> {
    use TextureFormat::*;
    let name = s.to_ascii_lowercase();
    Ok(match name.as_str() {
        "bc1" | "dxt1" => Dxt1,
        "bc3" | "dxt5" => Dxt5,
        "bc4" => Bc4,
        "bc5" => Bc5,
        "bc7" => Bc7,
        "rgb24" => Rgb24,
        "rgba32" => Rgba32,
        "argb32" => Argb32,
        "bgra32" => Bgra32,
        "alpha8" => Alpha8,
        "r8" => R8,
        "etc2rgb" => Etc2Rgb,
        "etc2rgba8" => Etc2Rgba8,
        "astc4x4" => Astc4x4,
        "astc5x5" => Astc5x5,
        "astc6x6" => Astc6x6,
        "astc8x8" => Astc8x8,
        "astc10x10" => Astc10x10,
        "astc12x12" => Astc12x12,
        _ => name
            .parse::<i32>()
            .ok()
            .and_then(|id| id.try_into().ok())
            .ok_or_else(|| format!("无效纹理格式 {s}"))?,
    })
}

fn parse_basis(s: &str) -> Result<Mat3, String> {
    let mut parts = s.split(',');
    let mut matrix = [[0.; 3]; 3];
    for v in matrix.iter_mut().flatten() {
        *v = parts
            .next()
            .and_then(|n| n.trim().parse::<f32>().ok())
            .filter(|x| x.is_finite())
            .ok_or("需要 9 个有限浮点数")?;
    }
    if parts.next().is_some() {
        return Err("需要 9 个有限浮点数".into());
    }
    Ok(matrix)
}

fn read(path: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(atelier_tex::Error::TooLarge.into());
    }
    Ok(bytes)
}

impl Tex {
    pub fn run(self) -> Result<(), Box<dyn Error>> {
        let (out, bytes) = match self {
            Self::Encode {
                input,
                format,
                mipmaps,
                flip,
                out,
            } => {
                let texture = encode_mip_chain(
                    &read_png(&read(&input)?)?,
                    format,
                    EncodeOptions {
                        flip_vertical: flip,
                        mipmaps,
                    },
                )?;
                (out, texture.bytes)
            }
            Self::Decode {
                input,
                width,
                height,
                format,
                flip,
                out,
            } => {
                let image = decode(
                    &read(&input)?,
                    width,
                    height,
                    format,
                    DecodeOptions {
                        flip_vertical: flip,
                    },
                )?;
                (out, write_png(&image)?)
            }
            Self::ProjectCubemap {
                input,
                size,
                compatibility,
                basis,
                out,
            } => (
                out,
                project_cubemap_faces(
                    &read_png(&read(&input)?)?,
                    basis.unwrap_or(STAGE_101_BASIS),
                    size,
                    compatibility,
                )?,
            ),
            Self::MakeHeader {
                original,
                header,
                replacement,
                out,
            } => (
                out,
                make_header(
                    &read_png(&read(&original)?)?,
                    &read_png(&read(&header)?)?,
                    &read_png(&read(&replacement)?)?,
                )?,
            ),
        };
        fs::write(out, bytes)?;
        Ok(())
    }
}
