use super::*;
use atelier_core::{context::MASTER, leaders};
use atelier_unity::{ClassId, SerializedFile};

#[cfg(test)]
use atelier_core::leaders::picture_colour;

pub fn read(ctx: &AtelierContext, tools: &ExternalTools, r: &Value) -> Result<Vec<u8>> {
    let op = r["op"].as_str().context("无效请求")?;
    if op == "leader-list" {
        return Ok(to_vec(
            &leaders::list(ctx)?.into_values().collect::<Vec<_>>(),
        )?);
    }
    let num = |k: &str| -> Result<u32> { Ok(r[k].as_u64().context("缺少编号")?.try_into()?) };
    let id = num("id")?;
    let original = r["original"] == true;
    match op {
        "leader-picture" => leaders::picture_png(ctx, id, num("slot")?, original),
        "leader-wav" => {
            let clips = leaders::events(&leaders::voice(ctx, id, original)?, id)?;
            Ok(tools.decode_wem_to_wav(&clips.get(&num("slot")?).context("缺少语音")?.1)?)
        }
        "leader-detail" => {
            let raw = fs::read(if original {
                tex::original_path(ctx, MASTER)?
            } else {
                ctx.master_path()?.into()
            })?;
            let events = leaders::voice(ctx, id, original)
                .and_then(|v| leaders::events(&v, id))
                .unwrap_or_default();
            Ok(to_vec(
                &json!({"lines":leaders::lines(&raw,id)?,"events":events.keys().collect::<Vec<_>>()}),
            )?)
        }
        _ => {
            let prefix = if r["variant"] == 1 { "vs_" } else { "class_" };
            let background = r["variant"] == 2;
            let n = format!("Prefabs/LeaderSkin/{prefix}{id}");
            let b = if original {
                tex::load_original_bundle(ctx, &n)?
            } else {
                tex::load_bundle(ctx, &n)?
            };
            let has_text = b.files.iter().filter(|e| e.is_serialized()).any(|e| {
                SerializedFile::parse(&e.data).is_ok_and(|f| {
                    f.objects()
                        .values()
                        .any(|o| o.class_id == ClassId::TEXT_ASSET)
                })
            });
            let b = if !has_text && prefix == "class_" {
                let timeline = format!("Battle/Timeline/Evolve_{id}");
                if original {
                    tex::load_original_bundle(ctx, &timeline)?
                } else {
                    tex::load_bundle(ctx, &timeline)?
                }
            } else {
                b
            };
            let mut files = std::collections::BTreeMap::new();
            for e in b.files.iter().filter(|e| e.is_serialized()) {
                let f = SerializedFile::parse(&e.data)?;
                for (&pid, o) in f.objects() {
                    if o.class_id != ClassId::TEXT_ASSET {
                        continue;
                    }
                    let v = f.read_tree(pid)?;
                    let name = v.get("m_Name")?.as_str()?;
                    let is_bg = name.contains("_bg") || name.contains("_beijing");
                    if !name.starts_with(prefix) || is_bg != background {
                        continue;
                    }
                    files.insert(name.to_owned(), v.get("m_Script")?.bytes()?.to_vec());
                }
            }
            if background && files.is_empty() {
                return Ok(to_vec(&json!({"stem":null}))?);
            }
            let stem = files
                .keys()
                .find_map(|k| k.strip_suffix(".skel").or_else(|| k.strip_suffix(".json")))
                .context("无骨骼文件")?;
            let mut urls = serde_json::Map::new();
            for (name, data) in &files {
                urls.insert(
                    name.clone(),
                    json!(format!(
                        "data:application/octet-stream;base64,{}",
                        B64.encode(data)
                    )),
                );
            }
            let atlas =
                std::str::from_utf8(files.get(&format!("{stem}.atlas")).context("缺少图集")?)?;
            #[cfg(target_os = "android")]
            {
                let preview = leaders::preview::encode(
                    atlas,
                    |key| tex::leader_atlas_page(&b, key),
                    |page, png| {
                        urls.insert(
                            page.to_owned(),
                            Value::String(format!("data:image/png;base64,{}", B64.encode(png))),
                        );
                    },
                )?;
                urls.insert(
                    format!("{stem}.atlas"),
                    Value::String(format!(
                        "data:application/octet-stream;base64,{}",
                        B64.encode(preview.as_bytes())
                    )),
                );
            }
            #[cfg(not(target_os = "android"))]
            for page in atlas.lines().map(str::trim).filter(|v| v.ends_with(".png")) {
                let png = write_png(&tex::leader_atlas_page(&b, page.trim_end_matches(".png"))?)?;
                urls.insert(
                    page.to_owned(),
                    json!(format!("data:image/png;base64,{}", B64.encode(png))),
                );
            }
            let mut data_scale = 0.01f64;
            let mut spine_scale = 0.15f64;
            let mut offset_x = 0.0f64;
            let mut offset_y = 0.0f64;
            let mut offset_scale = 1.0f64;
            if prefix == "class_" {
                for e in b.files.iter().filter(|e| e.is_serialized()) {
                    if let Ok(f) = SerializedFile::parse(&e.data) {
                        for (&pid, o) in f.objects() {
                            if o.class_id == ClassId::MONO_BEHAVIOUR {
                                if let Ok(v) = f.read_tree(pid) {
                                    let n = v
                                        .optional("m_Name")
                                        .and_then(|x| x.as_str().ok())
                                        .unwrap_or("");
                                    if n == format!("{stem}_SkeletonData") {
                                        if let Some(s) = v
                                            .optional("scale")
                                            .and_then(|x| x.as_f32().ok())
                                            .filter(|s| s.is_finite() && *s > 0.0)
                                        {
                                            data_scale = s as f64;
                                        }
                                    }
                                }
                            } else if o.class_id == 4 {
                                if let Ok(v) = f.read_tree(pid) {
                                    let go_id = v
                                        .optional("m_GameObject")
                                        .and_then(|g| g.get("m_PathID").ok())
                                        .and_then(|x| x.as_i64().ok())
                                        .unwrap_or(0);
                                    let go_name = f
                                        .read_tree(go_id)
                                        .ok()
                                        .and_then(|g| {
                                            g.optional("m_Name")
                                                .and_then(|x| x.as_str().ok())
                                                .map(str::to_owned)
                                        })
                                        .unwrap_or_default();
                                    let sx = v
                                        .optional("m_LocalScale")
                                        .and_then(|s| s.get("x").ok())
                                        .and_then(|x| x.as_f32().ok())
                                        .unwrap_or(1.0)
                                        as f64;
                                    if go_name == "Offset" {
                                        offset_x = v
                                            .optional("m_LocalPosition")
                                            .and_then(|p| p.get("x").ok())
                                            .and_then(|x| x.as_f32().ok())
                                            .unwrap_or(0.0)
                                            as f64;
                                        offset_y = v
                                            .optional("m_LocalPosition")
                                            .and_then(|p| p.get("y").ok())
                                            .and_then(|x| x.as_f32().ok())
                                            .unwrap_or(0.0)
                                            as f64;
                                        if sx.is_finite() && sx > 0.0 {
                                            offset_scale = sx;
                                        }
                                    } else if go_name.starts_with("Spine")
                                        && !go_name.contains("_bg")
                                        && sx.is_finite()
                                        && sx > 0.0
                                    {
                                        spine_scale = sx;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let net = data_scale * spine_scale * offset_scale;
            let ring = json!({
                "x": (-0.2535 - offset_x) / net,
                "y": (-0.0090 - offset_y) / net,
                "width": 0.5070 / net,
                "height": 0.5070 / net,
            });
            Ok(to_vec(&json!({"stem":stem,"urls":urls,"ring":ring}))?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_uses_colour_even_if_a_normal_map_sorts_first() {
        for (target, donor) in [(1407, 1227), (1205, 1215)] {
            for slot in 0..=7 {
                let path = leaders::picture(target, slot).unwrap();
                let source = leaders::picture(donor, slot).unwrap();
                let colour = source.rsplit('/').next().unwrap().to_owned();
                let mut pair = vec![format!("{colour}_nm"), colour.clone()];
                assert_eq!(picture_colour(&path, target, &pair).unwrap(), colour);
                pair.reverse();
                assert_eq!(picture_colour(&path, target, &pair).unwrap(), colour);
                assert!(picture_colour(&path, target, &pair[1..]).is_err());
            }
        }
    }

    #[test]
    fn evolution_point_slots_are_distinct_and_ambiguous_donors_are_rejected() {
        let path = leaders::picture(1407, 6).unwrap();
        let names = [
            "1227_super_active",
            "1227_active_nm",
            "1227_active",
            "1215_active",
            "1407_active",
        ]
        .map(|suffix| format!("utx_base_btl_evo_frame_{suffix}"));
        assert!(picture_colour(&path, 1407, &names[..2]).is_err());
        assert_eq!(picture_colour(&path, 1407, &names[..3]).unwrap(), names[2]);
        assert!(picture_colour(&path, 1407, &names[..4]).is_err());
        assert_eq!(picture_colour(&path, 1407, &names).unwrap(), names[4]);
    }
}
