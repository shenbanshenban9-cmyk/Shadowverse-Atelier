//! Optional lossless upload transport. The standard, self-contained ZIP stays intact until
//! a verified, smaller request has been prepared; nothing is retried after a POST.
use super::*;
use image::{codecs::webp::WebPEncoder, ExtendedColorType, ImageEncoder, ImageFormat};
use zip::{write::SimpleFileOptions, CompressionMethod};

const MAX_SOURCE: u64 = 17 << 20;
const MAX_PIXELS: u64 = 48 << 20;

// Only simple 8-bit PNGs. Palette transparency, profiles, APNG, and other
// metadata would not survive an RGBA round trip, so send them unchanged.
fn plain_png(data: &[u8]) -> Option<(u32, u32)> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        || *data.get(24)? != 8
        || !matches!(*data.get(25)?, 2 | 6)
    {
        return None;
    }
    let width = u32::from_be_bytes(data[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(data[20..24].try_into().ok()?);
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) || width * height > 4_194_304 {
        return None;
    }
    let mut chunks = data.get(33..)?;
    while chunks.get(4..8)? == b"IDAT" {
        let len = u32::from_be_bytes(chunks[..4].try_into().ok()?) as usize;
        chunks = chunks.get(len.checked_add(12)?..)?;
    }
    (chunks == b"\0\0\0\0IEND\xaeB\x60\x82").then_some((width, height))
}

fn lossless(
    name: &str,
    raw: Vec<u8>,
    original_size: u64,
    pixels_left: &mut u64,
) -> Option<(Vec<u8>, Value)> {
    let (width, height) = plain_png(&raw)?;
    let count = u64::from(width) * u64::from(height);
    *pixels_left = pixels_left.checked_sub(count)?;
    let rgba = image::load_from_memory_with_format(&raw, ImageFormat::Png)
        .ok()?
        .into_rgba8();
    drop(raw);
    if rgba.dimensions() != (width, height) {
        return None;
    }
    let mut encoded = Vec::new();
    WebPEncoder::new_lossless(&mut encoded)
        .write_image(rgba.as_raw(), width, height, ExtendedColorType::Rgba8)
        .ok()?;
    // Account for the extra filename and index. Never send a lossy frame.
    if encoded.len() as u64 + 384 >= original_size || encoded.get(8..16)? != b"WEBPVP8L" {
        return None;
    }
    let roundtrip = image::load_from_memory_with_format(&encoded, ImageFormat::WebP)
        .ok()?
        .into_rgba8();
    if roundtrip != rgba {
        return None; // Includes non-zero hidden RGB under zero alpha.
    }
    let entry = json!({"path":name,"width":width,"height":height,
                       "rgba":hex::encode(Sha256::digest(rgba.as_raw()))});
    Some((encoded, entry))
}

fn mirror(row: &Value) -> bool {
    row["image"].is_string()
        && (row["kind"] == "resource"
            || (row["kind"] == "portable-bundle" && row["mode"].is_string()))
}

fn compact(source: &Path, target: &Path) -> Result<bool> {
    let mut src = ZipArchive::new(File::open(source)?)?;
    let mut rows: Vec<Value> = serde_json::from_reader(src.by_name("manifest")?.take(4 << 20))?;
    ensure!((1..=500).contains(&rows.len()), "投稿资源条目过多");
    let mirrors = rows.iter().filter(|row| mirror(row)).count();
    let entries = 1 + rows.len() + rows.iter().filter(|r| r["image"].is_string()).count();
    // Only apply to the application-generated PC format. Unknown members
    // must never be removed as a side effect of storage optimization.
    ensure!(
        entries == src.len() && entries - mirrors <= 512,
        "投稿文件数量异常"
    );
    let mut dst = ZipWriter::new(File::create(target)?);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut images = Vec::new();
    let mut budget = MAX_PIXELS;
    for (i, row) in rows.iter_mut().enumerate() {
        let entry = src.by_name(&i.to_string())?;
        // Same rule as the server's selected_archive. A native-only foil
        // material or bundle still needs its original numbered payload.
        if mirror(row) {
            drop(entry);
            row["portableOnly"] = json!(true);
        } else {
            dst.raw_copy_file(entry)?;
        }
        let Some(name) = row["image"].as_str() else {
            continue;
        };
        ensure!(name == format!("images/{i}.png"), "投稿图片路径无效");
        let mut file = src.by_name(name)?;
        let size = file.size();
        let packed = file.compressed_size();
        if entries - mirrors < 512 && budget > 0 && packed > 384 && size <= MAX_SOURCE {
            let mut raw = Vec::with_capacity(size as usize);
            (&mut file).take(size + 1).read_to_end(&mut raw)?;
            ensure!(raw.len() as u64 == size, "投稿图片长度无效");
            drop(file);
            if let Some((blob, entry)) = lossless(name, raw, packed, &mut budget) {
                dst.start_file(format!("{name}.webp"), stored)?;
                dst.write_all(&blob)?;
                images.push(entry);
                continue;
            }
            dst.raw_copy_file(src.by_name(name)?)?;
        } else {
            dst.raw_copy_file(file)?;
        }
    }
    if !images.is_empty() {
        let index = serde_json::to_vec(&json!({"v":1,"images":images}))?;
        ensure!(index.len() <= 128 << 10, "投稿图片索引过大");
        dst.start_file("atelier-webp.json", deflate)?;
        dst.write_all(&index)?;
    }
    let manifest = serde_json::to_vec(&rows)?;
    ensure!(manifest.len() <= 4 << 20, "模组清单过大");
    dst.start_file("manifest", deflate)?;
    dst.write_all(&manifest)?;
    let size = dst.finish()?.metadata()?.len();
    Ok((mirrors != 0 || !images.is_empty())
        && size <= MAX_ZIP
        && size + 64 < source.metadata()?.len())
}

pub(super) fn request(
    dir: &Path,
    mut metadata: Value,
    source: &Path,
    supported: bool,
) -> Result<PathBuf> {
    if supported {
        let target = dir.join("upload.zip");
        // A failed optimization is safe to discard: the POST hasn't started.
        if compact(source, &target).unwrap_or(false) {
            metadata["uploadCodec"] = json!(webp::CODEC);
            let encoded = serde_json::to_vec(&metadata)?;
            if encoded.len() as u64 <= MAX_JSON {
                return envelope(dir, &encoded, &target);
            }
            metadata.as_object_mut().unwrap().remove("uploadCodec");
        }
        let _ = fs::remove_file(target);
    }
    envelope(dir, &serde_json::to_vec(&metadata)?, source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};

    fn fixture(dir: &Path) -> Result<(PathBuf, Vec<u8>)> {
        let path = dir.join("card.zip");
        let mut zip = ZipWriter::new(File::create(&path)?);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let mut raw = Vec::new();
        // Include colored, fully transparent pixels to catch alpha premultiplication.
        for y in 0..128 {
            for x in 0..128 {
                raw.extend([7, 13, x, if y < 64 { 0 } else { 255 }]);
            }
        }
        let mut png = Vec::new();
        PngEncoder::new_with_quality(
            &mut png,
            CompressionType::Uncompressed,
            FilterType::NoFilter,
        )
        .write_image(&raw, 128, 128, ExtendedColorType::Rgba8)?;
        zip.start_file("manifest", stored)?;
        zip.write_all(&serde_json::to_vec(&json!([
            {"owner":"10101010","kind":"resource","image":"images/0.png"},
            {"owner":"10101010","kind":"portable-bundle","mode":"common","image":"images/1.png"},
            {"owner":"10101010","kind":"portable-bundle","image":"images/2.png"},
            {"owner":"10101010","kind":"voice"}
        ]))?)?;
        for index in 0..3 {
            zip.start_file(index.to_string(), stored)?;
            zip.write_all(&[43; 5000])?;
            zip.start_file(format!("images/{index}.png"), stored)?;
            zip.write_all(&png)?;
        }
        zip.start_file("3", stored)?;
        zip.write_all(b"voice")?;
        zip.finish()?;
        Ok((path, raw))
    }

    fn body(dir: &Path, source: &Path, supported: bool) -> Result<(Value, Vec<u8>)> {
        let result = request(
            dir,
            json!({"platform":"pc","updateId":"123","revision":9}),
            source,
            supported,
        )?;
        let bytes = fs::read(result)?;
        let len = u32::from_be_bytes(bytes[..4].try_into()?) as usize;
        Ok((
            serde_json::from_slice(&bytes[4..4 + len])?,
            bytes[4 + len..].to_vec(),
        ))
    }

    #[test]
    fn legacy_and_no_savings_keep_original_request() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (source, _) = fixture(root.path())?;
        let (meta, legacy) = body(root.path(), &source, false)?;
        assert_eq!(legacy, fs::read(&source)?);
        assert!(meta.get("uploadCodec").is_none());
        let path = root.path().join("opaque.zip");
        let mut zip = ZipWriter::new(File::create(&path)?);
        zip.start_file("manifest", SimpleFileOptions::default())?;
        zip.write_all(br#"[{"kind":"voice"}]"#)?;
        zip.start_file("0", SimpleFileOptions::default())?;
        zip.write_all(b"voice")?;
        zip.finish()?;
        let (meta, unchanged) = body(root.path(), &path, true)?;
        assert_eq!(unchanged, fs::read(&path)?);
        assert!(meta.get("uploadCodec").is_none());
        Ok(())
    }

    #[test]
    fn only_rebuildable_mirrors_are_removed_and_hidden_colors_survive() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (source, raw) = fixture(root.path())?;
        let (meta, wire) = body(root.path(), &source, true)?;
        assert_eq!(meta["uploadCodec"], webp::CODEC);
        assert_eq!(meta["updateId"], "123");
        assert_eq!(meta["revision"], 9);
        assert!(wire.len() < fs::metadata(source)?.len() as usize);
        let mut zip = ZipArchive::new(io::Cursor::new(wire))?;
        assert!(zip.by_name("0").is_err());
        assert!(zip.by_name("1").is_err());
        assert_eq!(zip.by_name("2")?.size(), 5000);
        assert_eq!(zip.by_name("3")?.size(), 5);
        let doc: Value = serde_json::from_reader(zip.by_name("manifest")?)?;
        assert_eq!(doc[0]["portableOnly"], true);
        assert_eq!(doc[1]["portableOnly"], true);
        assert!(doc[2].get("portableOnly").is_none());
        let index: Value = serde_json::from_reader(zip.by_name("atelier-webp.json")?)?;
        assert_eq!(index["images"].as_array().unwrap().len(), 3);
        for item in index["images"].as_array().unwrap() {
            let mut data = Vec::new();
            zip.by_name(&format!("{}.webp", item["path"].as_str().unwrap()))?
                .read_to_end(&mut data)?;
            assert_eq!(&data[8..16], b"WEBPVP8L");
            assert_eq!(image::load_from_memory(&data)?.into_rgba8().into_raw(), raw);
            assert_eq!(item["rgba"], hex::encode(Sha256::digest(&raw)));
        }
        Ok(())
    }

    #[test]
    fn skip_png_with_metadata_or_over_budget() -> Result<()> {
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(
            &[19; 64 * 64 * 4],
            64,
            64,
            ExtendedColorType::Rgba8,
        )?;
        assert_eq!(plain_png(&png), Some((64, 64)));
        let mut budget = 4095;
        assert!(lossless("images/0.png", png.clone(), 99999, &mut budget).is_none());
        assert_eq!(budget, 4095);
        png.splice(33..33, *b"\0\0\0\0tEXt\0\0\0\0");
        assert!(plain_png(&png).is_none());
        Ok(())
    }

    #[test]
    #[ignore = "requires ATELIER_UPLOAD_ZIP and a fresh ATELIER_UPLOAD_DIR; local files only"]
    fn sample_upload() -> Result<()> {
        let source = PathBuf::from(std::env::var_os("ATELIER_UPLOAD_ZIP").context("source")?);
        let root = PathBuf::from(std::env::var_os("ATELIER_UPLOAD_DIR").context("target")?);
        fs::create_dir(&root)?;
        let meta = match std::env::var_os("ATELIER_UPLOAD_METADATA") {
            Some(path) => serde_json::from_slice(&fs::read(path)?)?,
            None => json!({"platform":"pc"}),
        };
        let body = request(&root, meta, &source, true)?;
        let target = root.join("upload.zip");
        let mut zip = ZipArchive::new(File::open(&target)?)?;
        let images = zip.file_names().filter(|n| n.ends_with(".webp")).count();
        let rows: Vec<Value> = serde_json::from_reader(zip.by_name("manifest")?)?;
        println!(
            "original={} upload={} request={} webp={} omitted={}",
            source.metadata()?.len(),
            target.metadata()?.len(),
            body.metadata()?.len(),
            images,
            rows.iter().filter(|r| r["portableOnly"] == true).count()
        );
        Ok(())
    }
}
