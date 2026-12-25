use super::*;
use atelier_core::{home, texture_io};
use atelier_unity::{ClassId, SerializedFile};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub fn get(ctx: &AtelierContext, req: &Value) -> Result<Vec<u8>> {
    let id = u32::try_from(req["id"].as_u64().context("无效主界面编号")?)?;
    let original = req["original"] == true;
    let name = format!("Prefabs/UI/HomeIllustration/hi_{id}");
    let mut bundle = if original {
        texture_io::load_original_bundle(ctx, &name)?
    } else {
        texture_io::load_bundle(ctx, &name)?
    };
    let source = if original {
        id
    } else {
        home::installed_home_donor(ctx, id)?.unwrap_or(id)
    };
    let mut files = BTreeMap::new();
    let mut video = false;
    for entry in bundle.files.iter().filter(|e| e.is_serialized()) {
        let f = SerializedFile::parse(&entry.data)?;
        for (&pid, obj) in f.objects() {
            if obj.class_id != ClassId::TEXT_ASSET {
                continue;
            }
            let t = f.read_tree(pid)?;
            if t.get("m_Name")?.as_str()? == "craft_video.json" {
                video = true;
            }
        }
    }
    let mut info = if !video {
        let full =
            format!("UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_{source}");
        let pixels = if ctx.assets.get(&full).is_some_and(|a| a.path.is_file()) {
            texture_io::original_rgba(ctx, &full)?
        } else {
            image::load_from_memory(&home::home_preview_png(ctx, id, original)?)?.to_rgba8()
        };
        files.insert("scene.png".to_owned(), write_png(&pixels)?);
        json!({"static":true,"skeleton":"","atlas":"","background":"scene.png","pages":[],"source":source})
    } else {
        home::embed_home_dependencies(ctx, &mut bundle, id)?;
        let mut skeleton = None;
        let mut atlas = None;
        let mut pages = BTreeSet::new();
        for entry in bundle.files.iter().filter(|e| e.is_serialized()) {
            let f = SerializedFile::parse(&entry.data)?;
            for (&pid, obj) in f.objects() {
                if obj.class_id != ClassId::TEXT_ASSET {
                    continue;
                }
                let t = f.read_tree(pid)?;
                let name = t.get("m_Name")?.as_str()?;
                let bytes = t.get("m_Script")?.bytes()?;
                if name.ends_with(".atlas") {
                    let text = std::str::from_utf8(bytes)?;
                    let lines = text.lines().collect::<Vec<_>>();
                    for pair in lines.windows(2) {
                        if pair[0].trim().ends_with(".png") && pair[1].starts_with("size:") {
                            let page = pair[0].trim();
                            ensure!(
                                !page.contains('/') && !page.contains(char::from(92)),
                                "预览文件名无效"
                            );
                            pages.insert(page.to_owned());
                        }
                    }
                    atlas = Some("home.atlas".to_owned());
                    files.insert("home.atlas".to_owned(), bytes.to_vec());
                } else if name.ends_with(".skel")
                    || (name.ends_with(".json")
                        && name != "craft_video.json"
                        && name != "craft_home_preview.json")
                {
                    let filename = name.rsplit('/').next().unwrap().to_owned();
                    skeleton.get_or_insert(filename.clone());
                    files.insert(filename, bytes.to_vec());
                }
            }
        }
        let skeleton = skeleton.context("主界面骨骼缺失")?;
        let atlas = atlas.context("主界面图集缺失")?;
        for page in &pages {
            let stem = page.strip_suffix(".png").unwrap();
            files.insert(
                page.to_owned(),
                write_png(&texture_io::read_texture_rgba(&bundle, stem)?.0)?,
            );
        }
        json!({"static":false,"skeleton":skeleton,"atlas":atlas,"background":null,"pages":pages,"source":source})
    };
    let mut hash = Sha256::new();
    for (name, bytes) in &files {
        hash.update(name.as_bytes());
        hash.update(bytes);
    }
    info["revision"] = json!(hex::encode(hash.finalize()));
    if req["op"] == "home-preview" {
        return Ok(to_vec(&info)?);
    }
    let file = req["name"].as_str().context("缺少预览文件名")?;
    files.remove(file).context("预览文件不存在")
}
