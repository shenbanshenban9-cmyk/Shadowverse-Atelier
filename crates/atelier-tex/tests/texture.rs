use atelier_tex::{
    cubemap::*,
    decode, encode_mip_chain,
    header::*,
    mip_dimensions, read_png, write_png, DecodeOptions, EncodeOptions, Error, RgbaImage,
    TextureFormat::{self, *},
};
use image::Rgba;

const RAW: DecodeOptions = DecodeOptions {
    flip_vertical: false,
};
const MIPS: EncodeOptions = EncodeOptions {
    flip_vertical: true,
    mipmaps: true,
};

#[test]
fn unity_channels_and_ids() {
    for (id, bytes, expected) in [
        (1, &[29][..], [0, 0, 0, 29]),
        (3, &[1, 2, 3], [1, 2, 3, 255]),
        (4, &[1, 2, 3, 4], [1, 2, 3, 4]),
        (5, &[4, 1, 2, 3], [1, 2, 3, 4]),
        (14, &[3, 2, 1, 4], [1, 2, 3, 4]),
        (63, &[29], [29, 0, 0, 255]),
    ] {
        let fmt = TextureFormat::try_from(id).unwrap();
        assert_eq!(fmt as i32, id);
        assert_eq!(decode(bytes, 1, 1, fmt, RAW).unwrap()[(0, 0)].0, expected);
    }
    assert!(matches!(
        TextureFormat::try_from(-1),
        Err(Error::Format(-1))
    ));
}

#[test]
fn astc_void_extent_partial_blocks() {
    let block = [
        0xfc, 0xfd, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1, 1, 2, 2, 3, 3, 4, 4,
    ];
    for (index, side) in [4, 5, 6, 8, 10, 12].into_iter().enumerate() {
        for base in [48, 54] {
            let format = TextureFormat::try_from(base + index as i32).unwrap();
            let img = decode(&block.repeat(2), side + 1, side, format, RAW).unwrap();
            assert!(img.pixels().all(|p| p.0 == [1, 2, 3, 4]));
        }
    }
}

#[test]
fn odd_mips_and_edge_padding() {
    assert_eq!(mip_dimensions(7, 3, 3).unwrap(), [(7, 3), (3, 1), (1, 1)]);
    let src = RgbaImage::from_fn(7, 3, |x, y| Rgba([x as u8, y as u8 * 100, 4, 255]));
    for (format, len) in [
        (Rgb24, 75),
        (Rgba32, 100),
        (Dxt1, 32),
        (Dxt5, 64),
        (Bc7, 64),
    ] {
        let chain = encode_mip_chain(&src, format, MIPS).unwrap();
        assert_eq!(chain.mip_count, 3);
        assert_eq!(chain.complete_image_size, len);
        assert_eq!(chain.bytes.len(), len as usize);
        let size = format.level_size(7, 3).unwrap();
        let first = decode(&chain.bytes[..size], 7, 3, format, RAW).unwrap();
        assert!(first[(6, 0)][1] > 180 && first[(6, 2)][1] < 20);
    }
}

#[test]
fn rejects_bad_sizes_and_buffers_before_decoding() {
    for (w, h) in [
        (0, 1),
        (1, 0),
        (u32::MAX, u32::MAX),
        (8193, 8192),
        (1, 16385),
    ] {
        assert!(matches!(
            decode(&[], w, h, Bc7, RAW),
            Err(Error::Dimensions(..))
        ));
    }
    assert!(mip_dimensions(3, 3, 3).is_err());
    assert!(mip_dimensions(3, 3, 0).is_err());
    for len in [15, 17] {
        assert!(matches!(
            decode(&vec![0; len], 4, 4, Bc7, RAW),
            Err(Error::Length { .. })
        ));
    }
    let oversized = RgbaImage::from_raw(1, 1, vec![0; 8]).unwrap();
    assert!(matches!(
        encode_mip_chain(&oversized, Rgba32, MIPS),
        Err(Error::Length { .. })
    ));
    assert!(matches!(
        encode_mip_chain(&RgbaImage::new(1, 1), Astc4x4, MIPS),
        Err(Error::Unsupported(_))
    ));
}

fn close(a: Mat3, b: Mat3) {
    for (x, y) in a.into_iter().flatten().zip(b.into_iter().flatten()) {
        assert!((x - y).abs() < 1e-6);
    }
}

#[test]
fn unity_rotation_and_camera_chain_order() {
    let q = std::f32::consts::FRAC_1_SQRT_2;
    close(
        quat_to_mat3(Quat {
            x: q,
            y: 0.,
            z: 0.,
            w: q,
        }),
        STAGE_101_BASIS,
    );
    let z = unity_euler_deg_to_mat3(0., 0., 30.);
    let y = unity_euler_deg_to_mat3(0., 45., 0.);
    close(
        compose_camera_basis(&[z, STAGE_101_BASIS, y]),
        unity_euler_deg_to_mat3(90., 45., 30.),
    );
}

#[test]
fn cubemap_checks_limits_and_discards_alpha() {
    let src = RgbaImage::from_pixel(1, 1, Rgba([40, 50, 60, 0]));
    assert_eq!(
        project_cubemap_faces(&src, STAGE_101_BASIS, 5, true).unwrap(),
        [40, 50, 60, 255].repeat(150)
    );
    assert!(project_cubemap_faces(&src, STAGE_101_BASIS, 5, false).is_err());
    assert!(matches!(
        project_cubemap_faces(&src, STAGE_101_BASIS, 8192, true),
        Err(Error::TooLarge)
    ));
    assert!(matches!(
        project_cubemap_faces(&src, [[f32::NAN; 3]; 3], 4, false),
        Err(Error::Basis)
    ));
}

#[test]
fn trim_only_blank_rows_and_keep_short_content() {
    let mut img = RgbaImage::from_pixel(12, 14, Rgba([239, 255, 255, 255]));
    img[(0, 0)] = Rgba([0, 0, 0, 16]);
    for y in 3..10 {
        img[(5, y)] = Rgba([238, 255, 255, 17]);
    }
    let short = write_png(&img).unwrap();
    assert_eq!(trim_png(&short).unwrap(), short);
    img[(5, 10)] = Rgba([0, 0, 0, 255]);
    let cropped = trim_png(&write_png(&img).unwrap()).unwrap();
    assert_eq!(
        read_png(&cropped).unwrap(),
        image::imageops::crop_imm(&img, 0, 3, 12, 8).to_image()
    );
    assert_eq!(trim_png(&cropped).unwrap(), cropped);
    assert_eq!(trim_png(b"invalid").unwrap(), b"invalid");
}

#[test]
fn header_fallback_visible_bounds_and_threshold() {
    let mut header = RgbaImage::new(100, 20);
    header[(0, 0)] = Rgba([255, 255, 255, 16]);
    header[(4, 2)] = Rgba([0, 0, 0, 17]);
    header[(83, 14)] = Rgba([0, 0, 0, 160]);
    let scale = 80. / 848.;
    assert_eq!(
        header_transform(&RgbaImage::new(848, 1024), &header),
        Affine2D([
            [scale, 0., 4.],
            [0., scale, 2. + (13. - 1024. * scale) * 0.22]
        ])
    );
    assert!(make_header(&header, &RgbaImage::new(1, 4000), &header).is_err());
}
