use super::*;
use atelier_core::{
    foil::{self, FoilAction, FoilPreviewBackend, FoilPreviewSequence, Motion},
    texture_io, AtelierContext,
};
use atelier_tex::{resize_lanczos3, RgbaImage};
use image::{codecs::webp::WebPEncoder, ExtendedColorType, ImageEncoder};

fn art_and_action<'a>(ctx: &AtelierContext, req: &'a Value) -> Result<(&'a str, FoilAction)> {
    let index = req["i"].as_u64().context("无效卡牌")? as usize;
    let card = ctx.cards.get(index).context("无效卡牌")?;
    let art = req["art"].as_str().context("缺少卡面")?;
    let action = req["action"]
        .as_str()
        .context("缺少效果")?
        .parse::<FoilAction>()
        .map_err(anyhow::Error::msg)?;
    let faces = cards::variant_faces(ctx, card);
    ensure!(
        faces.iter().any(|face| face.art == art),
        "卡面不属于当前卡牌"
    );
    if let FoilAction::DonorArt(ref donor) = action {
        ensure!(
            faces.iter().any(|face| &face.art == donor),
            "异画不属于当前卡牌"
        );
    }
    Ok((art, action))
}

fn thumbnail(image: &RgbaImage) -> Result<String> {
    let (width, height) = image.dimensions();
    let largest = width.max(height);
    let png = if largest > 384 {
        write_png(&resize_lanczos3(
            image,
            (width * 384 / largest).max(1),
            (height * 384 / largest).max(1),
        )?)?
    } else {
        write_png(image)?
    };
    Ok(format!("data:image/png;base64,{}", B64.encode(png)))
}

fn motion(value: &Motion) -> Value {
    json!({"u":value.u,"v":value.v,"angle":value.angle,"rotation":value.rotation,
        "fixed":value.fixed,"offset":value.offset,"scale":value.scale,"spiral":value.spiral,
        "motion":value.motion,"radial":value.radial})
}

pub fn material(ctx: &AtelierContext, req: &Value) -> Result<Vec<u8>> {
    let (art, action) = art_and_action(ctx, req)?;
    let material = foil::foil_preview_material(ctx, art, &action)?;
    let mut layers = vec![];
    for layer in material.layers {
        let mut row = motion(&layer.motion);
        row["image"] = json!(thumbnail(&layer.image)?);
        row["kind"] = json!(layer.kind);
        row["flash"] = json!(layer.flash);
        row["speed"] = json!(layer.speed);
        row["minimum"] = json!(layer.minimum);
        row["maximum"] = json!(layer.maximum);
        row["warp"] = json!(layer.warp);
        row["blend"] = json!(layer.blend);
        row["alpha"] = json!(layer.alpha);
        layers.push(row);
    }
    let distortion = material
        .distortion
        .iter()
        .map(|entry| -> Result<Value> {
            let Some(entry) = entry else {
                return Ok(Value::Null);
            };
            let mut row = motion(&entry.motion);
            row["image"] = json!(thumbnail(&entry.image)?);
            row["intensity"] = json!(entry.intensity);
            Ok(row)
        })
        .collect::<Result<Vec<_>>>()?;
    let url = |image: Option<&RgbaImage>| image.map(thumbnail).transpose();
    Ok(to_vec(&json!({"layers":layers,"distortion":distortion,
        "mask":url(material.mask.as_ref())?, "secondary":url(material.secondary.as_ref())?}))?)
}

pub fn native(ctx: &AtelierContext, req: &Value) -> Result<Vec<u8>> {
    let (art, action) = art_and_action(ctx, req)?;
    let slots = cards::slot_index(ctx, &ctx.cards[req["i"].as_u64().unwrap() as usize])?;
    let slot = slots
        .get(req["slot"].as_u64().context("无效卡面槽")? as usize)
        .context("卡面槽已变化")?;
    ensure!(
        slot.kind == cards::SlotKind::Face && slot.art == art,
        "卡面槽已变化"
    );
    let input = if let Some(raw) = req["image"].as_str() {
        image::load_from_memory(&B64.decode(raw)?)?.to_rgba8()
    } else {
        texture_io::current_rgba(ctx, &slot.asset)?
    };
    let rendered = foil::render_foil_preview(ctx, art, &action, &input)?;
    ensure!(
        rendered.backend == FoilPreviewBackend::Direct3D,
        "原版着色器不可用"
    );
    animated_webp(rendered)
}

fn chunk(output: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) -> Result<()> {
    output.extend(tag);
    output.extend(u32::try_from(data.len())?.to_le_bytes());
    output.extend(data);
    if data.len() % 2 == 1 {
        output.push(0);
    }
    Ok(())
}

fn animated_webp(sequence: FoilPreviewSequence) -> Result<Vec<u8>> {
    let FoilPreviewSequence {
        width,
        height,
        fps,
        frames,
        ..
    } = sequence;
    ensure!((1..=2048).contains(&width) && (1..=2048).contains(&height) && fps > 0);
    ensure!(!frames.is_empty());
    let dimensions = |header: &mut Vec<u8>| {
        header.extend(&(width - 1).to_le_bytes()[..3]);
        header.extend(&(height - 1).to_le_bytes()[..3]);
    };
    let mut output = b"RIFF\0\0\0\0WEBP".to_vec();
    let mut canvas = vec![0x12, 0, 0, 0]; // Animation and alpha.
    dimensions(&mut canvas);
    chunk(&mut output, b"VP8X", &canvas)?;
    chunk(&mut output, b"ANIM", &[0; 6])?;
    for (index, frame) in frames.iter().enumerate() {
        ensure!(frame.dimensions() == (width, height));
        let mut webp = Vec::new();
        WebPEncoder::new_lossless(&mut webp).write_image(
            frame.as_raw(),
            width,
            height,
            ExtendedColorType::Rgba8,
        )?;
        ensure!(webp.get(12..16) == Some(b"VP8L".as_slice()));
        let mut header = vec![0; 6]; // Full-canvas frame at the origin.
        dimensions(&mut header);
        let index = u32::try_from(index)?;
        let millis = ((index + 1) * 1000 / fps) - (index * 1000 / fps);
        header.extend(&millis.to_le_bytes()[..3]);
        header.push(2); // Replace the previous full frame.
        header.extend(&webp[12..]);
        chunk(&mut output, b"ANMF", &header)?;
    }
    let length = u32::try_from(output.len() - 8)?;
    output[4..8].copy_from_slice(&length.to_le_bytes());
    Ok(output)
}

#[test]
fn animated_webp_preserves_timing_and_alpha() {
    use image::AnimationDecoder;
    let first = RgbaImage::from_pixel(2, 2, image::Rgba([255, 128, 30, 100]));
    let last = RgbaImage::from_pixel(2, 2, image::Rgba([30, 128, 255, 255]));
    let result = animated_webp(FoilPreviewSequence {
        width: 2,
        height: 2,
        fps: 24,
        frames: vec![first.clone(), last.clone()],
        backend: FoilPreviewBackend::Direct3D,
    })
    .unwrap();
    let decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(result)).unwrap();
    let frames = decoder.into_frames().collect_frames().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].buffer(), &first);
    assert_eq!(frames[1].buffer(), &last);
    assert_eq!(frames[0].delay().numer_denom_ms(), (41, 1));
}
