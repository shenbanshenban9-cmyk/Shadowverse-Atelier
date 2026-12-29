use super::*;
use atelier_core::foil::FoilAction;
use cards::{CardApplyRequest, ImageEdit, Rename};

fn card_request(ctx: &AtelierContext, i: usize, req: &Value) -> Result<CardApplyRequest> {
    let card = ctx.cards.get(i).context("无效卡牌")?;
    let mut slots = cards::slot_index(ctx, card)?;
    cards::append_style_voices(ctx, card, &mut slots);
    let mut changes = CardApplyRequest::default();
    if let Some(map) = req["changes"].as_object() {
        for (key, value) in map {
            let slot = slots.get(key.parse::<usize>()?).context("编辑槽已变化")?;
            let bytes = B64.decode(value.as_str().context("无效资源")?)?;
            if let Some(media) = slot.media_key {
                pck::validate_wem(&bytes)?;
                if slot.variant == 0 {
                    changes.voices.insert(media, bytes);
                } else {
                    changes
                        .style_voices
                        .entry(slot.variant)
                        .or_default()
                        .insert(media, bytes);
                }
            } else {
                let donor_asset = if let Some(source) = req["sources"].get(key) {
                    let id: usize = if let Some(n) = source.as_str() {
                        n.parse()?
                    } else {
                        source.as_u64().context("无效源卡面")?.try_into()?
                    };
                    let from = slots.get(id).context("异画已变化")?;
                    ensure!(from.media_key.is_none());
                    Some(from.asset.clone())
                } else {
                    None
                };
                changes.images.insert(
                    slot.asset.clone(),
                    ImageEdit {
                        png: bytes,
                        donor_asset,
                    },
                );
            }
        }
    }
    if let Some(map) = req["foils"].as_object() {
        let valid = cards::variant_faces(ctx, card);
        for (art, value) in map {
            let action = value
                .as_str()
                .context("无效闪卡")?
                .parse::<FoilAction>()
                .map_err(anyhow::Error::msg)?;
            if let FoilAction::DonorArt(id) = &action {
                ensure!(valid.iter().any(|f| &f.art == id));
            }
            changes.foils.insert(art.clone(), action);
        }
    }
    if let Some(art) = req["variantNameArt"].as_str().filter(|a| !a.is_empty()) {
        let list: Value = serde_json::from_slice(&catalog::catalog(ctx)?)?;
        let title = list[i]["variantNames"][art]
            .as_str()
            .context("异画名称已变化")?;
        changes.rename = Some(Rename::Set(title.into()));
    }
    if let Some(mut field) = req["field"].as_object().cloned() {
        if let Some(n) = field.remove("sourceVariant").and_then(|v| v.as_u64()) {
            changes.source_variant = Some(n.try_into()?);
        }
        changes.field = Some(serde_json::from_value(Value::Object(field))?);
    }
    if let Some(map) = req["variantFields"].as_object() {
        for (key, v) in map {
            changes
                .variant_fields
                .insert(key.parse()?, serde_json::from_value(v.clone())?);
        }
    }
    Ok(changes)
}

// One recoverable edit per profile and card. Only confirmed, game-size assets
// reach this endpoint. The UI cannot supply a directory or a file name.
fn card_recovery(ctx: &AtelierContext, req: &Value) -> Result<Vec<u8>> {
    const LIMIT: u64 = 12 << 20;
    ensure!(req["server"] == json!(ctx.server), "区服已切换");
    let id = req["card"].as_i64().context("卡牌编号无效")?;
    ensure!(id > 0 && ctx.cards.iter().any(|c| c.id == id), "卡牌已变化");
    let dir = ctx.data_dir.join("card-recovery");
    let path = dir.join(format!("{id}.json"));
    for entry in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(entry) {
            Ok(meta) => {
                ensure!(!meta.is_symlink(), "恢复目录不可为链接");
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    ensure!(meta.file_attributes() & 0x400 == 0, "恢复目录不可为链接");
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    match req["action"].as_str() {
        Some("read") => {
            if path.try_exists()? {
                ensure!(fs::metadata(&path)?.len() <= LIMIT, "恢复副本超出大小限制");
                return Ok(fs::read(path)?);
            }
        }
        Some("save") => {
            let draft = &req["draft"];
            ensure!(
                draft["card"] == id && draft["server"] == req["server"],
                "恢复副本与卡牌不符"
            );
            let bytes = to_vec(draft)?;
            ensure!(
                bytes.len() as u64 <= LIMIT,
                "单张卡的恢复副本不能超过 12 MiB"
            );
            fs::create_dir_all(&dir)?;
            let mut total = bytes.len() as u64;
            for item in fs::read_dir(&dir)? {
                let item = item?;
                if item.path() != path && item.file_type()?.is_file() {
                    total += item.metadata()?.len();
                }
            }
            ensure!(
                total <= 48 << 20,
                "恢复副本已达 48 MiB，请先处理其他卡牌的草稿"
            );
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist(path)?;
        }
        Some("clear") => {
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
        }
        _ => bail!("未知的卡牌恢复操作"),
    }
    Ok(b"{}".to_vec())
}

fn commit_inner(ctx: &mut AtelierContext, request: &Value) -> Result<Vec<u8>> {
    let op = request["op"].as_str().context("缺少操作")?;
    let req = &request["params"];
    ensure!(json!(ctx.server) == request["server"], "客户端已切换");
    ensure!(
        ctx.settings.path
            == std::path::Path::new(request["backup"].as_str().context("备份未配置")?),
        "备份目录已变化"
    );
    let number =
        |key: &str| -> Result<u32> { Ok(req[key].as_u64().context("缺少编号")?.try_into()?) };
    if op == "mod-library" && !matches!(req["action"].as_str(), Some("enable" | "disable")) {
        return Ok(to_vec(&atelier_core::packs::library::request(ctx, req)?)?);
    }
    if op == "mod-toggle" || op == "mod-library" {
        let key = req["key"].as_str().context("缺少模组编号")?;
        let action = req["action"].as_str().context("缺少操作")?;
        let data: Value = serde_json::from_slice(&super::catalog::shelf(ctx, Some(key))?)?;
        let active = data["items"]
            .as_array()
            .context("读取模组失败")?
            .iter()
            .find(|row| row["key"] == key && row["enabled"] != false);
        atelier_core::packs::suspended::change(ctx, key, action, active)?;
        return Ok(to_vec(&json!({"ok":true}))?);
    }
    if op == "card-recovery" {
        return card_recovery(ctx, req);
    }
    if op == "foil-presets" {
        return atelier_core::foil::custom::presets(ctx, req);
    }
    if op == "inbox-apply" {
        let token = req["id"].as_str().context("无效文件编号")?;
        let keys = serde_json::from_value(req["keys"].clone())?;
        return Ok(to_vec(&atelier_core::packs::apply_android_inbox(
            ctx, token, &keys,
        )?)?);
    }
    if op == "android-export" {
        let keys = serde_json::from_value(req["keys"].clone())?;
        let path = PathBuf::from(req["path"].as_str().context("缺少输出路径")?);
        return Ok(to_vec(&atelier_core::packs::export_android(
            ctx, &keys, &path,
        )?)?);
    }
    if op == "mod-favorites" {
        let keys: Vec<String> = serde_json::from_value(req["keys"].clone())?;
        atelier_core::packs::save_favorites(ctx, &keys)?;
        return Ok(to_vec(&true)?);
    }
    if op == "mod-transfer" {
        use atelier_core::packs::{self, PackAction, PackScope};
        let groups: Vec<String> = serde_json::from_value(req["groups"].clone())?;
        let scope = PackScope {
            cards: groups.iter().any(|s| s == "cards"),
            stages: groups.iter().any(|s| s == "stages"),
            homes: groups.iter().any(|s| s == "homes"),
        };
        let action = match req["action"].as_str() {
            Some("export") => PackAction::Export,
            Some("import") => PackAction::Import,
            Some("restore") => PackAction::Restore,
            _ => bail!("未知模组操作"),
        };
        let archive = req["path"].as_str().map(std::path::Path::new);
        const LEADERS: &str = "atelier-leaders-v1.json";
        if let Some(path) = archive {
            use atelier_core::leaders;
            use std::collections::BTreeMap;
            use std::io::{Read, Write};
            if action == PackAction::Export
                && req["single"].as_array().is_some_and(|a| {
                    a.iter()
                        .any(|v| v.as_str().is_some_and(|k| k.starts_with("主战者-")))
                })
            {
                let mut pairs = BTreeMap::<u32, Value>::new();
                for k in req["single"].as_array().unwrap() {
                    let id = k
                        .as_str()
                        .and_then(|s| s.strip_prefix("主战者-"))
                        .context("请单独选择主战者模组导出")?
                        .parse()?;
                    let (source, legacy) =
                        leaders::installed(ctx, id)?.context("主战者修改已变化，请刷新")?;
                    pairs.insert(
                        id,
                        if legacy {
                            json!({"classic":source})
                        } else {
                            json!(source)
                        },
                    );
                }
                let tmp = tempfile::NamedTempFile::new_in(path.parent().context("导出路径无效")?)?;
                let mut zip = zip::ZipWriter::new(tmp);
                zip.start_file(LEADERS, zip::write::SimpleFileOptions::default())?;
                zip.write_all(&to_vec(&pairs)?)?;
                zip.finish()?.persist(path)?;
                return Ok(to_vec(&format!("已导出 {} 项主战者配置", pairs.len()))?);
            }
            if action == PackAction::Import
                && path
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("zip"))
            {
                let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
                if zip.len() == 1 && zip.index_for_name(LEADERS).is_some() {
                    let mut raw = Vec::new();
                    zip.by_name(LEADERS)?.take(65537).read_to_end(&mut raw)?;
                    ensure!(raw.len() <= 65536, "主战者配置过大");
                    let pairs: BTreeMap<u32, Value> = serde_json::from_slice(&raw)?;
                    let list = leaders::list(ctx)?;
                    ensure!(!pairs.is_empty(), "主战者配置为空");
                    let mut plan = vec![];
                    for (&id, v) in &pairs {
                        ensure!(list.contains_key(&id), "客户端缺少主战者 {id}");
                        if let Some(d) = v.as_u64() {
                            let d = u32::try_from(d)?;
                            ensure!(id != d && list.contains_key(&d), "客户端缺少对应主战者 {d}");
                            plan.push((id, Some(d), None));
                        } else {
                            let d = u32::try_from(v["classic"].as_u64().context("一代编号无效")?)?;
                            let dir = leaders::classic::library(ctx)?;
                            ensure!(
                                leaders::classic::installed(&dir)
                                    && leaders::classic::ready(
                                        &dir.join("Extras").join(d.to_string())
                                    ),
                                "请先导入包含一代主战者 {d} 的资源库"
                            );
                            plan.push((id, None, Some(d)));
                        }
                    }
                    leaders::apply_many(ctx, &plan)?;
                    return Ok(to_vec(&format!("已导入 {} 项主战者配置", pairs.len()))?);
                }
            }
        }
        let count = if req["single"].is_array() {
            ensure!(action != PackAction::Import);
            ensure!(archive.is_some() == (action == PackAction::Export));
            let keys = serde_json::from_value(req["single"].clone())?;
            packs::transfer_selection(ctx, scope, &keys, archive)?
        } else {
            let id = req["single"].as_i64();
            packs::execute_pack_transfer(ctx, action, scope, id, archive, |_, _| {})?
        };
        return Ok(to_vec(&format!("已处理 {count} 项模组资源"))?);
    }
    if op == "master-replay" {
        use atelier_core::master_edits;
        let recovered = if req["migrate"] == true
            && !master_edits::directory(ctx)?.join("state.json").is_file()
        {
            super::legacy::migrate(ctx)?
        } else {
            0
        };
        let mut report = master_edits::recover_edits(ctx, req["force"] == true)?;
        report.restored += recovered;
        ctx.master_recovery = report.clone();
        ctx.master_recovery.restored = 0;
        ctx.refresh_master_cache()?;
        return Ok(to_vec(&report)?);
    }
    if op == "cross-import" {
        use atelier_core::cross_server::{self, CrossServerKind};
        let id = number("id")?;
        let count = match req["kind"].as_str() {
            Some("card") => {
                let index = ctx
                    .cards
                    .iter()
                    .position(|c| c.id == i64::from(id))
                    .context("来源服没有该卡牌")?;
                let changes = card_request(ctx, index, req)?;
                if changes.foils.is_empty()
                    && changes.images.is_empty()
                    && changes.voices.is_empty()
                    && changes.style_voices.is_empty()
                    && changes.field.is_none()
                    && changes.variant_fields.is_empty()
                    && changes.rename.is_none()
                {
                    cross_server::cross_server_transfer(ctx, CrossServerKind::Card(i64::from(id)))?
                } else {
                    cross_server::transfer_card_edits(ctx, i64::from(id), changes)?
                }
            }
            Some("leader") => {
                return Ok(atelier_core::leaders::cross(
                    ctx,
                    id,
                    req["donor"].as_u64().map(u32::try_from).transpose()?,
                    req["classic"] == true,
                )?
                .into_bytes())
            }
            Some("stage") => cross_server::cross_server_transfer(ctx, CrossServerKind::Stage(id))?,
            Some("home") => cross_server::cross_server_transfer(ctx, CrossServerKind::Home(id))?,
            _ => bail!("未知资源类型"),
        };
        return Ok(format!("已导入 {count} 项资源，请重启游戏查看。").into_bytes());
    }
    let owner = match op {
        "card-rename" | "apply" => {
            let i = number("i")? as usize;
            let id = ctx.cards.get(i).context("卡牌已变化")?.id;
            ensure!(Some(id) == request["id"].as_i64(), "卡牌已变化");
            if op == "card-rename" {
                let restore = req["restore"] == true;
                let name = if restore {
                    ""
                } else {
                    req["name"].as_str().context("卡名无效")?
                };
                let title = cards::rename_card_and_commit(ctx, id, name, restore)?;
                atelier_core::resource_watch::touch(ctx, [id.to_string()]);
                return Ok(to_vec(&title)?);
            }
            let changes = card_request(ctx, i, req)?;
            cards::apply_card_edits(ctx, id, changes)?;
            atelier_core::resource_watch::touch(ctx, [id.to_string()]);
            id.to_string()
        }
        "stage-apply" | "stage-restore" => {
            let stage = number("stage")?;
            if op == "stage-apply" {
                ensure!(number("layer")? == 0);
                let recipe = serde_json::from_value(req["recipe"].clone())?;
                let png = B64.decode(req["image"].as_str().context("缺少背景图")?)?;
                stages::apply_stage_backdrop(ctx, stage, &png, &recipe)?;
            } else {
                stages::restore_stage(ctx, stage)?;
            }
            format!("战场-{stage}")
        }
        "leader-apply" | "leader-restore" => {
            let donor = if op == "leader-apply" {
                Some(number("donor")?)
            } else {
                None
            };
            let classic = req["classic"] == true;
            return Ok(atelier_core::leaders::apply(
                ctx,
                number("target")?,
                if classic { None } else { donor },
                if classic { donor } else { None },
            )?
            .into_bytes());
        }
        "home-apply" | "home-restore" => {
            let target = number("target")?;
            if op == "home-apply" {
                let report = home::commit_home_replacement_report(ctx, target, number("donor")?)?;
                let message = if report.voice_clips == 0 {
                    "画面已更新；当前目标或来源没有可映射的语音槽位，未同步语音。".to_owned()
                } else {
                    format!("画面已更新，已同步 {} 条点击语音。", report.voice_clips)
                };
                let subtitles = if report.subtitles_updated {
                    "对应文字已更新。"
                } else {
                    "对应文字未发生更改；无台词槽位的目标仅能替换画面。"
                };
                return Ok(format!("{message}\n{subtitles}\n请重启游戏查看。").into_bytes());
            } else {
                home::restore_home(ctx, target)?;
            }
            return Ok("主界面资源已更新，请重启游戏查看。".as_bytes().to_vec());
        }
        _ => bail!("未知写入操作"),
    };
    Ok(ctx
        .settings
        .path
        .join(owner)
        .to_string_lossy()
        .as_bytes()
        .to_vec())
}

pub fn commit(ctx: &mut AtelierContext, request: &Value) -> Result<Vec<u8>> {
    let result = commit_inner(ctx, request)?;
    // Local recipes don't change game resources. Avoid re-indexing every card on autosave.
    if matches!(
        request["op"].as_str(),
        Some("foil-presets" | "card-recovery")
    ) || (request["op"] == "mod-library"
        && (!matches!(
            request["params"]["action"].as_str(),
            Some("switch" | "enable" | "disable")
        ) || serde_json::from_slice::<Value>(&result)?["unchanged"] == true))
    {
        return Ok(result);
    }
    if request["op"] != "master-replay"
        && (ctx.master_recovery.update_detected || !ctx.master_recovery.home_ids.is_empty())
    {
        let mut report = atelier_core::master_edits::inspect_update(ctx)?.unwrap_or_default();
        report.home_ids = atelier_core::home::recovery::pending(ctx)?;
        report.pending = atelier_core::master_edits::read_state(ctx)?.pending;
        ctx.master_recovery = report;
    }
    super::catalog::order_links(ctx)?;
    Ok(result)
}
