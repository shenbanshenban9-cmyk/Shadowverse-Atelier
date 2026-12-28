//! Restore only the negotiated transport images, after verifying the intact SV1 download.
//! Neither the original download nor the identity used by the inbox is modified.
use super::*;
use image::{
    codecs::png::PngEncoder, codecs::webp::WebPDecoder, DynamicImage, ImageDecoder, ImageEncoder,
};
use std::{
    collections::BTreeMap,
    io::{Cursor, Seek, SeekFrom},
};
use zip::{write::SimpleFileOptions, CompressionMethod};

pub(super) const CODEC: &str = "webp-lossless-v1";
const INDEX: &str = "atelier-webp.json";
const MAX_MANIFEST: u64 = 4 << 20;
const MAX_RESOURCES: usize = 500;
const MAX_UNPACKED: u64 = 256 << 20;

fn read(zip: &mut ZipArchive<File>, path: &str, limit: u64) -> Result<Vec<u8>> {
    let entry = zip
        .by_name(path)
        .with_context(|| format!("缺少选装文件 {path}"))?;
    let size = entry.size();
    ensure!((1..=limit).contains(&size), "选装文件大小无效 {path}");
    let mut data = Vec::with_capacity(size as usize);
    entry.take(size + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 == size, "选装文件长度不符 {path}");
    Ok(data)
}

fn check_archive(src: &mut ZipArchive<File>, mut file: File) -> Result<()> {
    // ZipArchive indexes entries by name, so compare with the server's ZIP32
    // directory count to also reject duplicate names hidden by that index.
    file.seek(SeekFrom::End(-22 - src.comment().len() as i64))?;
    let mut footer = [0u8; 22];
    file.read_exact(&mut footer)?;
    ensure!(
        footer.starts_with(b"PK\x05\x06")
            && u16::from_le_bytes([footer[10], footer[11]]) as usize == src.len()
            && src.len() <= 513,
        "选装文件重复或过多"
    );
    let mut packed = 0u64;
    let mut unpacked = 0u64;
    for i in 0..src.len() {
        let entry = src.by_index_raw(i)?;
        ensure!(
            entry.is_file()
                && !entry.encrypted()
                && matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
                && entry.size() <= 128 << 20
                && entry.compressed_size() <= MAX_ZIP,
            "选装压缩包条目无效"
        );
        packed += entry.compressed_size();
        unpacked += entry.size();
        ensure!(
            packed <= MAX_ZIP && unpacked <= MAX_UNPACKED + (128 << 10),
            "选装压缩包过大"
        );
    }
    ensure!(!src.has_overlapping_files()?, "选装文件重叠");
    Ok(())
}

fn png(data: &[u8], item: &Value, pixels_left: &mut u64) -> Result<Vec<u8>> {
    // Accept a single static VP8L chunk only, with its optional RIFF padding byte.
    ensure!(
        data.len() >= 25 && data.starts_with(b"RIFF") && &data[8..16] == b"WEBPVP8L",
        "选装图片不是静态无损 WebP"
    );
    let riff = u32::from_le_bytes(data[4..8].try_into()?) as u64;
    let chunk = u32::from_le_bytes(data[16..20].try_into()?) as u64;
    ensure!(
        riff + 8 == data.len() as u64 && 20 + chunk + (chunk & 1) == riff + 8,
        "选装 WebP 图片长度不符"
    );
    let decoder = WebPDecoder::new(Cursor::new(data))?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    ensure!(
        !decoder.has_animation()
            && (1..=4096).contains(&w)
            && (1..=4096).contains(&h)
            && pixels <= 4_194_304
            && pixels <= *pixels_left
            && item["width"].as_u64() == Some(w.into())
            && item["height"].as_u64() == Some(h.into()),
        "选装图片尺寸不符或超过限制"
    );
    *pixels_left -= pixels;
    let digest = item["rgba"]
        .as_str()
        .filter(|s| valid_hex(s, 64))
        .context("选装图片摘要格式无效")?;
    let rgba = DynamicImage::from_decoder(decoder)?.into_rgba8();
    ensure!(
        hex::encode(Sha256::digest(rgba.as_raw())) == digest,
        "选装图片像素校验失败，请重新下载"
    );
    let mut output = Vec::new();
    PngEncoder::new(&mut output).write_image(
        rgba.as_raw(),
        w,
        h,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(output)
}

pub(super) fn restore(
    path: &Path,
    platform: &str,
    job: &progress::Transfer<'_>,
) -> Result<Option<NamedTempFile>> {
    ensure!(!job.cancelled(), "已取消下载");
    let file = File::open(path)?;
    let mut src = ZipArchive::new(file.try_clone()?)?;
    if src.index_for_name(INDEX).is_none() {
        return Ok(None);
    }
    check_archive(&mut src, file)?;
    let index: Value = serde_json::from_slice(&read(&mut src, INDEX, 128 << 10)?)?;
    let images = index["images"].as_array().context("缺少选装图片索引")?;
    ensure!(
        index["v"].as_u64() == Some(1) && (1..=MAX_RESOURCES).contains(&images.len()),
        "选装图片索引版本或数量无效"
    );
    let mut pending = BTreeMap::new();
    for item in images {
        let name = item["path"].as_str().context("选装图片路径无效")?;
        ensure!(
            pending.insert(name, item).is_none() && src.index_for_name(name).is_none(),
            "选装图片路径重复"
        );
    }

    let pc = platform == "pc";
    let manifest = if pc {
        "manifest"
    } else {
        "atelier-android.json"
    };
    let mut raw = read(&mut src, manifest, MAX_MANIFEST)?;
    let mut doc: Value = serde_json::from_slice(&raw)?;
    let rows = if pc {
        &mut doc
    } else {
        doc.get_mut("resources").context("缺少安卓选装清单")?
    };
    let rows = rows.as_array_mut().context("选装资源清单无效")?;
    ensure!(rows.len() <= MAX_RESOURCES, "选装资源条目过多");

    let mut tmp = NamedTempFile::new_in(path.parent().context("缺少临时目录")?)?;
    let mut dst = ZipWriter::new(tmp.as_file_mut());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut unpacked = 0u64;
    let mut pixels_left = 256 << 20;
    let mut expected = 2; // Transport index and the unmodified source manifest.
    for (i, row) in rows.iter_mut().enumerate() {
        ensure!(!job.cancelled(), "已取消下载");
        // Only copy names derived from the selected manifest. Android keeps the
        // original file numbers, while PC rows are renumbered during selection.
        let name = if pc {
            if row["portableOnly"] != true {
                let file = src.by_name(&i.to_string())?;
                unpacked += file.size();
                dst.raw_copy_file(file)?;
                expected += 1;
            }
            let Some(image) = row.get("image") else {
                continue;
            };
            let name = format!("images/{i}.png");
            ensure!(
                image == &name
                    && matches!(row["kind"].as_str(), Some("resource" | "portable-bundle")),
                "电脑选装图片路径或类型无效"
            );
            name
        } else {
            let name = row["file"].as_str().context("安卓选装路径无效")?;
            ensure!(
                name.strip_prefix("payload/").is_some_and(
                    |s| (1..=3).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit())
                ),
                "安卓选装路径无效"
            );
            name.to_owned()
        };
        expected += 1;
        if let Some(item) = pending.remove(name.as_str()) {
            if !pc {
                let n: usize = name["payload/".len()..].parse()?;
                ensure!(
                    row["kind"] == "image"
                        && n < MAX_RESOURCES
                        && name == format!("payload/{n}")
                        && row["sha256"].as_str().is_some_and(|s| valid_hex(s, 64)),
                    "安卓选装图片路径、类型或原始摘要无效"
                );
            }
            let data = read(&mut src, &format!("{name}.webp"), 24 << 20)?;
            let bytes = png(&data, item, &mut pixels_left)
                .with_context(|| format!("无法还原图片 {name}"))?;
            unpacked += bytes.len() as u64;
            ensure!(unpacked <= MAX_UNPACKED, "还原后的模组过大，请分批下载");
            if !pc {
                row["sha256"] = json!(hex::encode(Sha256::digest(&bytes)));
            }
            dst.start_file(name, stored)?;
            dst.write_all(&bytes)?;
        } else {
            let file = src.by_name(&name)?;
            unpacked += file.size();
            dst.raw_copy_file(file)?;
        }
    }
    ensure!(
        pending.is_empty() && expected == src.len(),
        "选装图片与资源清单不匹配"
    );
    ensure!(!job.cancelled(), "已取消下载");
    if !pc {
        raw = serde_json::to_vec(&doc)?;
    }
    ensure!(
        raw.len() as u64 <= MAX_MANIFEST && unpacked + raw.len() as u64 <= MAX_UNPACKED,
        "还原后的模组过大，请分批下载"
    );
    dst.start_file(manifest, stored)?;
    dst.write_all(&raw)?;
    dst.finish()?;
    Ok(Some(tmp))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Pillow lossless=True, exact=True. The first pixel is fully transparent
    // and its nonzero hidden RGB must survive conversion byte for byte.
    const WEBP: &str = "524946463a000000574542505650384c2d0000002f020000101720904d04ef0fd28221c8b60d6dbbe20502094a56530dad206d03860adf551e8fd4fba01211fd0f00";
    const RGBA: &[u8] = &[89, 50, 1, 0, 3, 244, 31, 125, 5, 64, 117, 255];

    fn index(name: &str) -> Value {
        json!({"v":1, "images":[{"path":name,"width":3,"height":1,
            "rgba":hex::encode(Sha256::digest(RGBA))}]})
    }

    fn archive(entries: &[(&str, &[u8])]) -> Result<NamedTempFile> {
        let mut tmp = NamedTempFile::new()?;
        let mut zip = ZipWriter::new(tmp.as_file_mut());
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default())?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
        Ok(tmp)
    }

    fn convert(tmp: &NamedTempFile, platform: &str) -> Result<Option<NamedTempFile>> {
        let downloads = Downloads::default();
        let params = json!({"progressId":"webp"});
        let job = downloads.begin(&params, 0)?.unwrap();
        restore(tmp.path(), platform, &job)
    }

    #[test]
    fn mixed_pc_entries_preserve_manifest_and_raw_files() -> Result<()> {
        let raw = serde_json::to_vec_pretty(&json!([
            {"kind":"field"},
            {"kind":"resource","portableOnly":true,"image":"images/1.png"},
            {"kind":"portable-bundle","image":"images/2.png"}
        ]))?;
        let src = archive(&[
            ("manifest", &raw),
            ("0", b"field"),
            ("2", b"bundle"),
            ("images/1.png", b"unchanged"),
            ("images/2.png.webp", &hex::decode(WEBP)?),
            (INDEX, &serde_json::to_vec(&index("images/2.png"))?),
        ])?;
        let original = fs::read(src.path())?;
        let restored = convert(&src, "pc")?.unwrap();
        let mut zip = ZipArchive::new(restored.reopen()?)?;
        assert_eq!(zip.len(), 5);
        assert_eq!(read(&mut zip, "manifest", MAX_MANIFEST)?, raw);
        assert_eq!(read(&mut zip, "0", 1024)?, b"field");
        assert_eq!(read(&mut zip, "2", 1024)?, b"bundle");
        assert_eq!(read(&mut zip, "images/1.png", 1024)?, b"unchanged");
        let data = read(&mut zip, "images/2.png", 1024)?;
        assert_eq!(image::load_from_memory(&data)?.into_rgba8().as_raw(), RGBA);
        assert_eq!(fs::read(src.path())?, original);
        assert!(convert(&restored, "pc")?.is_none());
        Ok(())
    }

    #[test]
    fn android_repairs_only_the_converted_png_digest() -> Result<()> {
        let mut doc = json!({"resources":[
            {"file":"payload/499","kind":"image","sha256":"0".repeat(64)},
            {"file":"payload/3","kind":"voice","sha256":"f".repeat(64)}
        ]});
        let src = archive(&[
            ("atelier-android.json", &serde_json::to_vec(&doc)?),
            ("payload/3", b"voice"),
            ("payload/499.webp", &hex::decode(WEBP)?),
            (INDEX, &serde_json::to_vec(&index("payload/499"))?),
        ])?;
        let restored = convert(&src, "android")?.unwrap();
        let mut zip = ZipArchive::new(restored.reopen()?)?;
        assert_eq!(zip.len(), 3);
        let bytes = read(&mut zip, "payload/499", 1024)?;
        assert_eq!(image::load_from_memory(&bytes)?.into_rgba8().as_raw(), RGBA);
        doc["resources"][0]["sha256"] = json!(hex::encode(Sha256::digest(&bytes)));
        let rebuilt: Value = serde_json::from_reader(zip.by_name("atelier-android.json")?)?;
        assert_eq!(rebuilt, doc);
        assert_eq!(read(&mut zip, "payload/3", 1024)?, b"voice");
        assert!(convert(&src, "pc").is_err());
        Ok(())
    }

    #[cfg(all(windows, not(workshop_cloud_test)))]
    #[test]
    fn negotiation_verifies_wire_then_pixels_before_the_inbox_and_receipt() -> Result<()> {
        use atelier_core::context::MASTER;
        use atelier_master::{catalog::load_catalog, index::Asset};
        use std::time::Duration;
        const SAMPLE: &[u8] =
            include_bytes!("../../../shared/fixtures/generated/master_memory.bytes");
        let dir = tempfile::tempdir()?;
        let mut ctx = AtelierContext::open(dir.path().join("data"), vec![])?;
        ctx.settings.path = dir.path().join("backup");
        ctx.persistent = Some(dir.path().join("game"));
        fs::create_dir_all(ctx.persistent.as_ref().unwrap())?;
        let master = dir.path().join("master");
        fs::write(&master, SAMPLE)?;
        ctx.assets.insert(
            MASTER.into(),
            Asset {
                path: master.clone(),
                seed: 0,
            },
        );
        ctx.cards = load_catalog(SAMPLE)?;
        let target = json!(ctx.server);
        let game = ctx.persistent.clone();
        let inbox = ctx.data_dir.join("待导入");
        let ctx = Mutex::new(ctx);
        let id = "1".repeat(32);
        let params = json!({"platform":"pc", "server":"cn", "targetPlatform":"pc", "targetServer":target,
            "status":"approved","cardId":"10734120","size":1234,"sha256":"a".repeat(64),
            "selection":{"10734120":["卡名"]},"progressId":"test"});
        // The source also includes an unselected portable image. It must be
        // verified, then excluded during the ordinary selection/import step.
        let manifest = json!([
            {"owner":"10734120","kind":"card-name","name":MASTER},
            {"owner":"10734120","kind":"resource","name":"Card/Header/log_10734120",
             "portableOnly":true,"image":"images/1.png"}
        ]);
        let job_book = Downloads::default();
        for (wire_ok, pixels_ok) in [(false, false), (true, false), (true, true)] {
            let mut marker = index("images/1.png");
            if !pixels_ok {
                marker["images"][0]["rgba"] = json!("0".repeat(64));
            }
            let source = archive(&[
                ("manifest", &serde_json::to_vec(&manifest)?),
                ("0", br#""WebP test""#),
                (INDEX, &serde_json::to_vec(&marker)?),
                ("images/1.png.webp", &hex::decode(WEBP)?),
            ])?;
            let bytes = fs::read(source.path())?;
            let digest = if wire_ok {
                hex::encode(Sha256::digest(&bytes))
            } else {
                "0".repeat(64)
            };
            let mut response =
                format!("SV1 {:010}{digest}{}", bytes.len(), "b".repeat(32)).into_bytes();
            response.extend_from_slice(&bytes);
            let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow!("{e}"))?;
            let url = format!("http://{}", server.server_addr());
            let client = Client {
                url: &url,
                token: "c".repeat(64),
                profile: None,
            };
            let peer = std::thread::spawn(move || -> Result<()> {
                let mut req = server
                    .recv_timeout(Duration::from_secs(5))?
                    .context("missing request")?;
                assert_eq!(req.method(), &tiny_http::Method::Post);
                let body: Value = serde_json::from_reader(req.as_reader())?;
                assert_eq!(
                    body,
                    json!({"sha256":"a".repeat(64),"selection":{"10734120":["卡名"]},
                    "imageCodec":"webp-lossless-v1"})
                );
                req.respond(tiny_http::Response::from_data(response))?;
                if wire_ok && pixels_ok {
                    let mut ack = server
                        .recv_timeout(Duration::from_secs(5))?
                        .context("missing receipt")?;
                    let body: Value = serde_json::from_reader(ack.as_reader())?;
                    assert_eq!(body, json!({"complete":"b".repeat(32)}));
                    ack.respond(tiny_http::Response::from_string("{}"))?;
                } else {
                    assert!(server.recv_timeout(Duration::from_millis(200))?.is_none());
                }
                Ok(())
            });
            let task = job_book.begin(&params, 0)?.unwrap();
            let result = download(
                &client,
                &params,
                &id,
                &dir.path().join("reply"),
                (&target, game.clone()),
                &ctx,
                Some(&task),
            );
            peer.join().unwrap()?;
            if wire_ok && pixels_ok {
                let reply = result?;
                assert_eq!(reply["counted"], true);
                assert_eq!(reply["inbox"], true);
                assert_eq!(fs::read_dir(&inbox)?.count(), 1);
            } else {
                let message = format!("{:#}", result.unwrap_err());
                assert!(
                    message.contains(if wire_ok {
                        "像素校验失败"
                    } else {
                        "模组校验失败"
                    }),
                    "{message}"
                );
                assert!(!inbox.exists() || fs::read_dir(&inbox)?.next().is_none());
            }
            assert_eq!(fs::read(&master)?, SAMPLE);
        }
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_or_invalid_transport_entries() -> Result<()> {
        let data = hex::decode(WEBP)?;
        for (path, kind) in [
            ("payload/01", "image"),
            ("payload/500", "image"),
            ("payload/../0", "image"),
            ("payload/0", "voice"),
            ("images/0.png", "image"),
        ] {
            let doc = json!({"resources":[{"file":path,"kind":kind,"sha256":"0".repeat(64)}]});
            let src = archive(&[
                ("atelier-android.json", &serde_json::to_vec(&doc)?),
                (&format!("{path}.webp"), &data),
                (INDEX, &serde_json::to_vec(&index(path))?),
            ])?;
            assert!(convert(&src, "android").is_err(), "{path}");
        }
        let doc = br#"[{"kind":"resource","portableOnly":true,"image":"images/0.png"}]"#;
        let mut invalid = index("images/0.png");
        let item = invalid["images"][0].clone();
        invalid["images"] = json!([item, item]);
        for marker in [
            invalid,
            json!({"v":2,"images":[item]}),
            index("images/00.png"),
            index("images/1.png"),
            json!({"v":1,"images":[]}),
        ] {
            let src = archive(&[
                ("manifest", doc),
                ("images/0.png.webp", &data),
                (INDEX, &serde_json::to_vec(&marker)?),
            ])?;
            assert!(convert(&src, "pc").is_err());
        }
        let marker = serde_json::to_vec(&index("images/0.png"))?;
        for extra in ["images/0.png", "images/1.png.webp", "extra"] {
            let src = archive(&[
                ("manifest", doc),
                ("images/0.png.webp", &data),
                (INDEX, &marker),
                (extra, b"undeclared"),
            ])?;
            assert!(convert(&src, "pc").is_err());
        }
        let src = archive(&[("manifest", doc), (INDEX, &marker)])?;
        assert!(convert(&src, "pc").is_err());
        Ok(())
    }

    #[test]
    fn rejects_wrong_pixels_bounds_lossy_animation_and_cancelled_tasks() -> Result<()> {
        let item = &index("images/0.png")["images"][0];
        let data = hex::decode(WEBP)?;
        let mut budget = 3;
        png(&data, item, &mut budget)?;
        assert_eq!(budget, 0);
        assert!(png(&data, item, &mut budget).is_err());
        for (key, value) in [
            ("width", json!(4)),
            ("height", json!(0)),
            ("rgba", json!("e".repeat(64))),
        ] {
            let mut bad = item.clone();
            bad[key] = value;
            assert!(png(&data, &bad, &mut 10).is_err());
        }
        for chunk in [b"VP8 ", b"VP8X", b"ANIM"] {
            let mut bad = data.clone();
            bad[12..16].copy_from_slice(chunk);
            assert!(png(&bad, item, &mut 10).is_err());
        }
        assert!(png(&data[..data.len() - 1], item, &mut 10).is_err());
        let src = archive(&[("manifest", b"[]")])?;
        let book = Downloads::default();
        let params = json!({"progressId":"cancel"});
        let job = book.begin(&params, 0)?.unwrap();
        assert_eq!(book.cancel(&params)["cancelled"], true);
        assert!(restore(src.path(), "pc", &job).is_err());
        Ok(())
    }
}
