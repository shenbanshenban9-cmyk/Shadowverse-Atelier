use super::{id, records, PackScope};
use crate::{
    cards, context::MASTER, foil, home, master_edits, stages, texture_io, AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::pck;
use atelier_tex::{read_png, resize_lanczos3, write_png};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Write,
    path::Path,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

struct Package {
    zip: ZipWriter<File>,
    manifest: Value,
    count: usize,
    done: BTreeSet<String>,
    warnings: BTreeSet<String>,
}

impl Package {
    fn file(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.zip.start_file(
            name,
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(Some(2)),
        )?;
        self.zip.write_all(data)?;
        Ok(())
    }
    fn resource(
        &mut self,
        owner: &str,
        id: i64,
        kind: &str,
        name: &str,
        data: &[u8],
        extra: Value,
    ) -> Result<()> {
        let file = format!("payload/{}", self.count);
        self.file(&file, data)?;
        self.count += 1;
        let mut row = json!({"kind":kind,"name":name,"owner":id.to_string(),"file":file,"sha256":hex::encode(Sha256::digest(data))});
        if let Some(extra) = extra.as_object() {
            row.as_object_mut().unwrap().extend(extra.clone());
        }
        self.manifest["resources"].as_array_mut().unwrap().push(row);
        self.done.insert(owner.to_owned());
        Ok(())
    }
    fn stage(&mut self, ctx: &AtelierContext, owner: &str, stage: u32) -> Result<()> {
        let scene = stages::scenes(stage);
        let current = fs::read(&texture_io::asset(ctx, &scene[0])?.path)?;
        let recipe = stages::current_recipe(ctx, stage, &current)?;
        let image = if let Some(recipe) = &recipe {
            read_png(&stages::crop_stage_source(recipe, 16. / 9.)?)?
        } else {
            self.warnings
                .insert(format!("{owner} 已从场景重建，未保留曝光参数"));
            stages::installed_backdrop(ctx, stage, 1920)?
        };
        let scale = (2560. / f64::from(image.width())).min(1440. / f64::from(image.height()));
        let image = if scale < 1. {
            resize_lanczos3(
                &image,
                (f64::from(image.width()) * scale).round() as u32,
                (f64::from(image.height()) * scale).round() as u32,
            )?
        } else {
            image
        };
        self.file(&format!("stages/{stage}.png"), &write_png(&image)?)?;
        if let Some(recipe) = &recipe {
            let preview = stages::preview::render(recipe)?;
            self.file(
                &format!("stages/{stage}-preview.png"),
                &write_png(&preview)?,
            )?;
        }
        self.manifest["edits"]["stages"][stage.to_string()] = json!({
            "size":1024, "compatible":recipe.as_ref().is_some_and(|r|r.compatibility), "white":0,
            "exposure":recipe.as_ref().map(|r|r.post_exposure).unwrap_or(0.),
            "neutral":recipe.as_ref().is_some_and(|r|r.neutral_post),
        });
        for name in scene {
            self.resource(
                owner,
                -1000000000 - i64::from(stage),
                "scene",
                &name,
                b"",
                Value::Null,
            )?;
        }
        Ok(())
    }
}

pub fn export_android(
    ctx: &AtelierContext,
    keys: &BTreeSet<String>,
    target: &Path,
) -> Result<Vec<String>> {
    ensure!(!keys.is_empty(), "请选择模组");
    if keys.iter().any(|key| id(key, "主界面-").is_some()) {
        home::recovery::ensure_exportable(ctx, Some(keys))?;
    }
    let leader_ids: Vec<_> = keys
        .iter()
        .filter_map(|k| id(k, "主战者-").map(|n| (k, n)))
        .collect();
    ensure!(
        leader_ids.is_empty() || leader_ids.len() == keys.len(),
        "主战者配置请单独发送"
    );
    let rows: Vec<_> = if leader_ids.is_empty() {
        records(
            ctx,
            PackScope {
                cards: true,
                homes: true,
                stages: true,
            },
            None,
            false,
        )?
        .into_iter()
        .filter(|r| keys.contains(&r.owner))
        .collect()
    } else {
        vec![]
    };
    ensure!(
        !leader_ids.is_empty()
            || rows
                .iter()
                .map(|r| r.owner.clone())
                .collect::<BTreeSet<_>>()
                == *keys,
        "模组列表已变化，请刷新"
    );
    let temp = crate::transaction::sibling(target)?;
    let mut package = Package {
        zip: ZipWriter::new(temp.reopen()?),
        count: 0,
        done: BTreeSet::new(),
        warnings: BTreeSet::new(),
        manifest: json!({"format":"atelier-android","schema":1,"usb":1,"sourceServer":ctx.server,
            "edits":{"names":{},"fields":{},"homes":{},"stages":{}},"count":keys.len(),"resources":[]}),
    };
    for (owner, target) in leader_ids {
        let (donor, classic) =
            crate::leaders::installed(ctx, target)?.context("缺少主战者替换记录，请刷新后再试")?;
        package.resource(
            owner,
            -2_000_000_000 - i64::from(target),
            "leader",
            "leader",
            b"",
            json!({"donor":donor,"classic":classic}),
        )?;
    }
    let mut images = BTreeSet::new();
    for row in rows {
        let owner = row.owner.as_str();
        if let Some(stage) = id(owner, "战场-") {
            if !package.done.contains(owner) {
                package.stage(ctx, owner, stage)?;
            }
            continue;
        }
        if let Some(home_id) = id(owner, "主界面-") {
            if !package.done.contains(owner) {
                let source = home::installed_home_donor(ctx, home_id)?
                    .with_context(|| format!("{owner} 无法识别替换来源，请重新选择主界面"))?;
                package.manifest["edits"]["homes"][home_id.to_string()] = json!(source.to_string());
                package.resource(
                    owner,
                    -i64::from(home_id),
                    "home",
                    &home::resource(home_id),
                    b"",
                    Value::Null,
                )?;
            }
            continue;
        }
        let id = owner.parse::<i64>()?;
        let card = ctx
            .cards
            .iter()
            .find(|c| c.id == id)
            .context("卡牌已变化")?;
        let current = fs::read(&texture_io::asset(ctx, &row.name)?.path)?;
        let original = fs::read(&row.backup)?;
        if current == original {
            continue;
        }
        let faces = cards::variant_faces(ctx, card);
        if row.name == MASTER {
            use master_edits::EditKind;
            let changes = master_edits::differences(ctx, owner, &original, &current)?;
            let has_name = changes
                .iter()
                .any(|edit| matches!(edit.kind, EditKind::CardName));
            for edit in changes {
                match edit.kind {
                    EditKind::CardName => package.manifest["edits"]["names"][owner] = edit.after,
                    EditKind::Field => {
                        let group = edit.group.unwrap_or(0);
                        let art = &faces
                            .iter()
                            .find(|f| f.state == 0 && f.variant == group)
                            .context("缺少对应的卡面取景资源")?
                            .art;
                        if package.manifest.get("artFields").is_none() {
                            package.manifest["artFields"] = json!({});
                            package.manifest["fieldOwners"] = json!({});
                        }
                        package.manifest["artFields"][art] = edit.after;
                        package.manifest["fieldOwners"][art] = json!(owner);
                    }
                    EditKind::SummonName => {
                        if !has_name {
                            package.warnings.insert(format!("{owner} 独立召唤名"));
                        }
                        continue;
                    }
                    EditKind::LeaderText | EditKind::HomeText => continue,
                }
                package.done.insert(owner.to_owned());
            }
            continue;
        }
        if row.name.ends_with(".pck") {
            let before = pck::media_slots(&original)?;
            for (key, clip) in pck::media_slots(&current)? {
                if before.get(&key).is_none_or(|old| *old == clip) {
                    continue;
                }
                if key.media.is_some() {
                    package.warnings.insert(format!("{owner} 嵌入式语音"));
                    continue;
                }
                let dest = row.name.replacen("sound/Windows/", "sound/Android/", 1);
                package.resource(
                    owner,
                    id,
                    "voice",
                    &dest,
                    &clip,
                    json!({"media":key.bank.to_string()}),
                )?;
            }
            continue;
        }
        if let Some(face) = faces
            .iter()
            .find(|f| cards::foil_name(ctx, &f.art).as_ref() == Some(&row.name))
        {
            let donors = faces
                .iter()
                .map(|face| face.art.clone())
                .collect::<Vec<_>>();
            if let Some(mode) = foil::installed_portable_mode(ctx, &face.art, &donors)? {
                package.resource(
                    owner,
                    id,
                    "foil",
                    &row.name,
                    b"",
                    json!({"art":face.art,"mode":mode}),
                )?;
            } else {
                anyhow::bail!("{owner} 的闪卡材质来源无法识别，已取消转换，避免导入后退回原效果。请重新选择闪卡效果后重试");
            }
            continue;
        }
        let name = if row.name.starts_with("Card/Materials/") {
            let art = texture_io::leaf(&row.name).split('_').next().unwrap();
            format!("Assets/_Wizard2Resources/Card/Textures/{art}")
        } else if [
            "Assets/_Wizard2Resources/Card/Textures/",
            "Card/Header/",
            "Card/IconCrest/",
            "UI/Emblem/",
        ]
        .iter()
        .any(|prefix| row.name.starts_with(prefix))
        {
            row.name.clone()
        } else {
            package
                .warnings
                .insert(format!("{owner} 关联材质 {}", texture_io::leaf(&row.name)));
            continue;
        };
        if images.insert(name.clone()) {
            let bytes = write_png(&texture_io::current_rgba(ctx, &row.name)?)?;
            package.resource(owner, id, "image", &name, &bytes, Value::Null)?;
        }
    }
    let missing = keys.difference(&package.done).cloned().collect::<Vec<_>>();
    ensure!(
        missing.is_empty(),
        "没有可转换的改动：{}",
        missing.join("、")
    );
    let warnings = std::mem::take(&mut package.warnings)
        .into_iter()
        .collect::<Vec<_>>();
    package.manifest["warnings"] = json!(warnings);
    // Apply card images before the foil material so the material keeps the
    // newly imported main texture, including low-quality embedded copies.
    package.manifest["resources"]
        .as_array_mut()
        .unwrap()
        .sort_by_key(|row| row["kind"] == "foil");
    let manifest = serde_json::to_vec(&package.manifest)?;
    package.file("atelier-android.json", &manifest)?;
    package.zip.finish()?.sync_all()?;
    temp.persist(target)?;
    Ok(warnings)
}
