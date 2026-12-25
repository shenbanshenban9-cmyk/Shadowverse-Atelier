use crate::{
    codec::encode_level, resample::cubic, validate, validate_size, Error, Result, RgbaImage,
    TextureFormat, MAX_BYTES,
};
use rayon::prelude::*;

pub type Mat3 = [[f32; 3]; 3];
pub const STAGE_101_BASIS: Mat3 = [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]];
const IDENTITY: Mat3 = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

#[derive(Clone, Copy, Debug)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

pub fn quat_to_mat3(Quat { x, y, z, w }: Quat) -> Mat3 {
    [
        [
            1. - 2. * (y * y + z * z),
            2. * (x * y - z * w),
            2. * (x * z + y * w),
        ],
        [
            2. * (x * y + z * w),
            1. - 2. * (x * x + z * z),
            2. * (y * z - x * w),
        ],
        [
            2. * (x * z - y * w),
            2. * (y * z + x * w),
            1. - 2. * (x * x + y * y),
        ],
    ]
}

fn transform([x, y, z]: [f32; 3], m: Mat3) -> [f32; 3] {
    std::array::from_fn(|i| x * m[0][i] + y * m[1][i] + z * m[2][i])
}

fn mul(a: Mat3, b: Mat3) -> Mat3 {
    a.map(|row| transform(row, b))
}

pub fn unity_euler_deg_to_mat3(x: f32, y: f32, z: f32) -> Mat3 {
    let (sx, cx) = x.to_radians().sin_cos();
    let (sy, cy) = y.to_radians().sin_cos();
    let (sz, cz) = z.to_radians().sin_cos();
    let rx = [[1., 0., 0.], [0., cx, -sx], [0., sx, cx]];
    let ry = [[cy, 0., sy], [0., 1., 0.], [-sy, 0., cy]];
    let rz = [[cz, -sz, 0.], [sz, cz, 0.], [0., 0., 1.]];
    mul(mul(ry, rx), rz)
}

/// Local rotations in child-to-parent order. Supply the Euler override for CameraRoot here.
pub fn compose_camera_basis(chain: &[Mat3]) -> Mat3 {
    chain
        .iter()
        .fold(IDENTITY, |basis, &local| mul(local, basis))
}

pub fn project_cubemap_faces(
    rgba: &RgbaImage,
    basis: Mat3,
    size: u32,
    compatibility: bool,
) -> Result<Vec<u8>> {
    validate(rgba)?;
    validate_size(size, size)?;
    if !compatibility && !size.is_multiple_of(4) {
        return Err(Error::Dimensions(size, size));
    }
    if !basis.iter().flatten().all(|v| v.is_finite()) {
        return Err(Error::Basis);
    }
    let format = if compatibility {
        TextureFormat::Rgba32
    } else {
        TextureFormat::Dxt1
    };
    let face_size = format.level_size(size, size)?;
    if 6 * face_size > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let (w, h) = (rgba.width() as f32, rgba.height() as f32);
    let axis = |p: u32| (p as f32 + 0.5) * 2. / size as f32 - 1.;
    let tan_half_fov = 30f32.to_radians().tan();
    let mut bytes = vec![0; 6 * face_size];
    bytes
        .par_chunks_mut(face_size)
        .enumerate()
        .try_for_each(|(face, dst)| -> Result<()> {
            // Four-row strips keep the peak working set independent of face height.
            for (strip, out) in dst
                .chunks_mut(if compatibility {
                    size as usize * 16
                } else {
                    size as usize * 2
                })
                .enumerate()
            {
                let row = strip as u32 * 4;
                let pixels = RgbaImage::from_fn(size, (size - row).min(4), |x, y| {
                    let (u, v) = (axis(x), axis(y + row));
                    let direction = match face {
                        0 => [1., -v, -u],
                        1 => [-1., -v, u],
                        2 => [u, 1., v],
                        3 => [u, -1., -v],
                        4 => [u, -v, 1.],
                        _ => [-u, -v, -1.],
                    };
                    let [dx, dy, dz] = transform(direction, basis);
                    let depth = dz.max(0.0001) * tan_half_fov;
                    let mx = ((0.5 + dx / (2. * depth * w / h)) * w).clamp(0., w - 1.);
                    let my = ((0.5 - dy / (2. * depth)) * h).clamp(0., h - 1.);
                    cubic(rgba, mx, my)
                });
                // Cubemap faces are stored in projection order, with no Texture2D flip.
                encode_level(&pixels, format, out)?;
            }
            Ok(())
        })?;
    Ok(bytes)
}
