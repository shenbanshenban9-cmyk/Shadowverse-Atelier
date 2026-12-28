use super::*;
use crate::{bundles::put_asset, texture_io};
use atelier_audio::pck::{self, MediaKey};
use atelier_master::{master_memory::MasterMemory, schema::CardResourceMaster};
use atelier_tex::{read_png, resize_lanczos3, write_png};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const MANIFEST: &str = "atelier-pc.json";
const LIMIT: u64 = 64_000_000;

fn identifier(value: &Value) -> Result<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| *n > 0)
        .context("无效模组编号")
}
fn key(item: &Value) -> Result<String> {
    let id = identifier(&item["id"])?;
    Ok(format!(
        "{}-{id}",
        match item["kind"].as_str() {
            Some("home") => "homes",
            Some("leader") => "leaders",
            Some("stage") => "stages",
            Some("image" | "voice" | "name" | "field" | "foil") => "cards",
            _ => bail!("无效模组类型"),
        }
    ))
}
fn payload(zip: &mut ZipArchive<fs::File>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let file = zip.by_name(name)?;
    ensure!(file.size() <= limit, "模组资源过大");
    let mut bytes = vec![];
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "模组资源过大");
    Ok(bytes)
}

pub fn apply_android_inbox(
    ctx: &mut AtelierContext,
    token: &str,
    chosen: &BTreeSet<String>,
) -> Result<usize> {
    ensure!(
        token.len() == 32 && token.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')),
        "无效文件编号"
    );
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let path = ctx.data_dir.join("待导入").join(format!("{token}.zip"));
    crate::backup::reject_links(&path)?;
    let mut zip = ZipArchive::new(fs::File::open(&path)?)?;
    if zip.index_for_name(MANIFEST).is_none() {
        return super::workshop_inbox::apply(ctx, &path, zip, chosen);
    }
    let mut manifest: Value = serde_json::from_slice(&payload(&mut zip, MANIFEST, 4 << 20)?)?;
    ensure!(
        manifest["schema"] == 1
            && manifest["count"]
                .as_u64()
                .is_some_and(|n| (1..=10000).contains(&n)),
        "模组格式错误"
    );
    let items = manifest["items"].as_array().context("缺少模组清单")?;
    let all = items.iter().map(key).collect::<Result<BTreeSet<_>>>()?;
    ensure!(
        !chosen.is_empty() && chosen.is_subset(&all),
        "请选择有效的待导入模组"
    );
    let mut selected = vec![];
    let mut rest = vec![];
    for item in items {
        if chosen.contains(&key(item)?) {
            selected.push(item.clone());
        } else {
            rest.push(item.clone());
        }
    }
    let names = regex::Regex::new(r"^(?:(?:image|voice)/[0-9]+|stage/[0-9]+[.]png)$")?;
    let mut rest_zip = None;
    if !rest.is_empty() {
        let temp = crate::transaction::sibling(&path)?;
        let mut out = ZipWriter::new(temp.reopen()?);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1));
        for name in rest
            .iter()
            .filter_map(|x| x["file"].as_str())
            .collect::<BTreeSet<_>>()
        {
            ensure!(names.is_match(name), "模组文件名无效");
            let bytes = payload(&mut zip, name, LIMIT)?;
            out.start_file(name, options)?;
            out.write_all(&bytes)?;
        }
        // A stage thumbnail is an optional companion, not a separately selectable mod.
        for item in rest.iter().filter(|item| item["kind"] == "stage") {
            let name = format!("stage/{}-preview.png", identifier(&item["id"])?);
            if zip.index_for_name(&name).is_some() {
                let bytes = payload(&mut zip, &name, stages::preview::PNG_LIMIT)?;
                out.start_file(&name, options)?;
                out.write_all(&bytes)?;
            }
        }
        let remaining = all.difference(chosen).collect::<Vec<_>>();
        manifest["items"] = json!(rest);
        manifest["count"] = json!(remaining.len());
        manifest["labels"] = json!(remaining);
        out.start_file(MANIFEST, options)?;
        serde_json::to_writer(&mut out, &manifest)?;
        out.finish()?.sync_all()?;
        rest_zip = Some(temp);
    }
    if selected.iter().any(|item| item["kind"] == "leader") {
        let mut plan = Vec::new();
        for item in &selected {
            ensure!(item["kind"] == "leader", "主战者配置请单独导入");
            let target = u32::try_from(identifier(&item["id"])?)?;
            let donor = u32::try_from(identifier(&item["donor"])?)?;
            let classic = item["classic"].as_bool().context("主战者来源格式错误")?;
            plan.push((
                target,
                (!classic).then_some(donor),
                classic.then_some(donor),
            ));
        }
        drop(zip);
        crate::leaders::apply_locked(ctx, &plan)?;
        if let Some(temp) = rest_zip {
            temp.persist(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
        return Ok(plan.len());
    }
    let master = ctx.master_path()?.to_owned();
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(scratch.path());
    let mut owners = BTreeSet::new();
    let mut total = 0usize;
    let mut allow = BTreeMap::new();
    let mut visuals = BTreeSet::new();
    for item in selected {
        let id = identifier(&item["id"])?;
        let owner = id.to_string();
        let kind = item["kind"].as_str().unwrap();
        let card = ctx.cards.iter().find(|c| c.id == id);
        ensure!(
            matches!(kind, "home" | "stage") || card.is_some(),
            "当前区服缺少卡牌 {owner}"
        );
        if kind == "home" {
            let home_id = u32::try_from(id)?;
            let donor = u32::try_from(identifier(&item["donor"])?)?;
            let (_, subtitles) = home::prepare_replacement(ctx, &mut tx, home_id, Some(donor))?;
            if subtitles {
                owners.insert(format!("主界面-{home_id}"));
            }
            continue;
        }
        if kind == "foil" {
            let art = identifier(&item["art"])?.to_string();
            ensure!(
                crate::cards::variant_faces(ctx, card.context("卡牌不存在")?)
                    .iter()
                    .any(|f| f.art == art),
                "闪卡不属于当前卡牌"
            );
            let mode = item["mode"].as_str().context("缺少自定义闪卡配方")?;
            ensure!(mode.starts_with("custom:"), "无效的闪卡配方");
            let action = mode
                .parse::<crate::foil::FoilAction>()
                .map_err(anyhow::Error::msg)?;
            let name = crate::cards::foil_name(ctx, &art).context("闪卡不存在")?;
            let bytes = crate::foil::build_foil_replacement(ctx, &art, &action)?;
            put_asset(ctx, &mut tx, &owner, &name, bytes)?;
            visuals.insert(id);
            continue;
        }
        if kind == "name" {
            let name = item["title"].as_str().context("无效卡名")?;
            ensure!((1..=60).contains(&name.chars().count()), "卡名长度错误");
            let mut raw = patch(
                ctx,
                &tx.current(&master)?,
                &owner,
                "card-name",
                None,
                &item["title"],
            )?;
            if id == 10734120 {
                raw = patch(ctx, &raw, &owner, "summon-name", None, &item["title"])?;
            }
            put_asset(ctx, &mut tx, &owner, MASTER, raw)?;
            owners.insert(owner);
            continue;
        }
        if kind == "field" {
            let card = card.unwrap();
            let art = identifier(&item["art"])?;
            let art_string = art.to_string();
            let faces = cards::variant_faces(ctx, card);
            let group = faces
                .iter()
                .find(|face| face.art == art_string || face.resource == Some(art))
                .map(|face| face.variant)
                .or_else(|| (art_string == card.evo).then_some(0));
            let raw = tx.current(&master)?;
            let group = match group {
                Some(group) => group,
                None => {
                    let parsed = MasterMemory::parse(&raw)?;
                    let row = CardResourceMaster::read(&parsed)?
                        .into_iter()
                        .find(|row| row.id == art && row.art_name() == art_string)
                        .with_context(|| format!("卡牌 {owner} 找不到取景资源 {art}"))?;
                    let table = parsed.table("CardResourceMaster")?;
                    let alternative = table
                        .iter()
                        .find(|r| r[0].as_i64() == Some(row.id))
                        .and_then(|r| r[2].as_i64())
                        .map(|v| v.to_string())
                        .unwrap_or_default();
                    faces
                        .iter()
                        .find(|face| face.art == alternative)
                        .map(|face| face.variant)
                        .with_context(|| format!("卡牌 {owner} 找不到取景资源 {art}"))?
                }
            };
            let raw = patch(ctx, &raw, &owner, "field", Some(group), &item["values"])?;
            put_asset(ctx, &mut tx, &owner, MASTER, raw)?;
            owners.insert(owner);
            continue;
        }
        let file = item["file"].as_str().context("缺少模组文件")?;
        ensure!(names.is_match(file), "模组文件名无效");
        let data = payload(&mut zip, file, LIMIT)?;
        total = total.checked_add(data.len()).context("模组过大")?;
        ensure!(total <= 1usize << 31, "模组过大");
        if kind == "stage" {
            let name = format!("stage/{id}-preview.png");
            let preview = if zip.index_for_name(&name).is_some() {
                Some(stages::StagePreview::transferred(&payload(
                    &mut zip,
                    &name,
                    stages::preview::PNG_LIMIT,
                )?)?)
            } else {
                None
            };
            let recipe = stages::StageRecipe {
                preview,
                white: item["white"].as_f64().context("无效白化参数")?,
                post_exposure: item["exposure"].as_f64().context("无效曝光参数")? as f32,
                neutral_post: item["neutral"].as_bool().unwrap_or(false),
                ..Default::default()
            };
            stages::prepare_backdrop(ctx, &mut tx, u32::try_from(id)?, &data, &recipe)
                .with_context(|| format!("场地 {id} 重建失败"))?;
            continue;
        }
        let name = item["name"].as_str().context("缺少资源名")?.replacen(
            "sound/Android/",
            "sound/Windows/",
            1,
        );
        if !allow.contains_key(&owner) {
            allow.insert(owner.clone(), allowed(ctx, &owner)?);
        }
        ensure!(
            name != MASTER && allow[&owner].contains(&name),
            "资源与模组不匹配 {name}"
        );
        let path = &texture_io::asset(ctx, &name)?.path;
        let current = tx.current(path)?;
        let patched = match kind {
            "image"
                if [
                    TEXTURES,
                    "Card/Header/log_",
                    "Card/IconCrest/CRT_",
                    "UI/Emblem/utx_tex_em_",
                ]
                .iter()
                .any(|prefix| name.starts_with(prefix)) =>
            {
                let original = texture_io::unpack(ctx, &name, &current)?;
                let meta = texture_io::texture(ctx, &name, &original, false)?.meta;
                let image = read_png(&data)?;
                let image = resize_lanczos3(&image, meta.width, meta.height)?;
                texture_io::encode_texture_asset(
                    ctx,
                    &name,
                    &current,
                    &[(texture_io::leaf(&name).into(), write_png(&image)?)],
                    None,
                )?
            }
            "voice" if name.ends_with(".pck") => {
                let key = MediaKey {
                    bank: u32::try_from(identifier(&item["media"])?)?,
                    media: None,
                };
                let base = fs::read(original_path(ctx, &name)?)?;
                ensure!(pck::media_slots(&base)?.contains_key(&key), "语音槽不匹配");
                pck::validate_wem(&data)?;
                pck::replace_media(&current, &BTreeMap::from([(key, data)]))?
            }
            _ => bail!("无效模组类型"),
        };
        put_asset(ctx, &mut tx, &owner, &name, patched)?;
        if name.starts_with(TEXTURES) {
            visuals.insert(id);
        }
    }
    for card in ctx.cards.iter().filter(|c| visuals.contains(&c.id)) {
        crate::foil::sync_card_faces(ctx, &mut tx, card)?;
    }
    drop(zip);
    let mut history = 0;
    for key in chosen {
        if let Some(owner) = key.strip_prefix("cards-") {
            if library::capture_before(ctx, &mut tx, owner, false)? {
                history += 1;
            }
        }
    }
    let writes = commit(ctx, &mut tx, owners, &mut |_, _| {})?.saturating_sub(history);
    if let Some(temp) = rest_zip {
        temp.persist(&path)?;
    } else {
        fs::remove_file(&path)?;
    }
    Ok(writes)
}
