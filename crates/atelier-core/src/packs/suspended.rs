//! One profile-local, self-contained snapshot per paused owner. Write and verify it
//! before restoring originals. Resume only the same target and only from its baseline.
use super::*;
use crate::leaders;
use serde_json::json;
use std::io::Read;
use zip::ZipArchive;

pub(super) fn location(ctx: &AtelierContext, key: &str) -> Result<PathBuf> {
    ensure!(
        ["", "战场-", "主界面-", "主战者-"]
            .iter()
            .any(|prefix| id(key, prefix).is_some_and(|n| n > 0)),
        "无效的模组编号"
    );
    let path = ctx
        .data_dir
        .join("disabled-mods")
        .join(format!("{key}.zip"));
    reject_links(&path)?;
    Ok(path)
}
fn read_row(ctx: &AtelierContext, key: &str) -> Result<Value> {
    let path = location(ctx, key)?;
    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    let mut row: Value = serde_json::from_reader(zip.by_name("item.json")?.take(65536))?;
    let group = if key.starts_with("主战者-") {
        "leaders"
    } else if key.starts_with("主界面-") {
        "homes"
    } else if key.starts_with("战场-") {
        "stages"
    } else {
        "cards"
    };
    let n = key.rsplit('-').next().unwrap().parse::<u32>()?;
    ensure!(
        row["key"] == key
            && row["group"] == group
            && row["id"] == n
            && row["server"] == json!(ctx.server),
        "停用记录与当前区服不符"
    );
    if group == "cards" {
        row["index"] = json!(ctx.cards.iter().position(|card| card.id == i64::from(n)));
    }
    row["enabled"] = json!(false);
    row["storedKey"] = json!(key);
    row["cover"] = if zip.index_for_name("cover.png").is_some() {
        json!(format!("mod-disabled?key={key}"))
    } else {
        Value::Null
    };
    Ok(row)
}
pub(super) fn cover(ctx: &AtelierContext, row: &Value) -> Result<Vec<u8>> {
    let id = u32::try_from(row["id"].as_u64().context("缺少编号")?)?;
    let image = match row["group"].as_str() {
        Some("cards") => cards::card_comparison_png(
            ctx,
            i64::from(id),
            row["art"].as_str().context("缺少卡面")?,
            false,
            false,
        )?,
        Some("homes") => home::home_preview_png(ctx, id, false)?,
        Some("stages") => {
            if let Some(recipe) = stages::installed_recipe(ctx, id)? {
                stages::crop_stage_source(&recipe, 16. / 9.)?
            } else {
                atelier_tex::write_png(&stages::installed_backdrop(ctx, id, 480)?)?
            }
        }
        Some("leaders") => leaders::picture_png(ctx, id, 0, false)?,
        _ => bail!("未知模组类型"),
    };
    let thumb = image::load_from_memory(&image)?
        .thumbnail(560, 560)
        .into_rgba8();
    Ok(atelier_tex::write_png(&thumb)?)
}
pub fn preview(ctx: &AtelierContext, key: &str) -> Result<Vec<u8>> {
    preview_file(&location(ctx, key)?)
}
pub(super) fn preview_file(path: &Path) -> Result<Vec<u8>> {
    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    let mut buf = Vec::new();
    zip.by_name("cover.png")?
        .take(2 << 20)
        .read_to_end(&mut buf)?;
    ensure!(
        buf.len() < 2 << 20 && buf.starts_with(b"\x89PNG"),
        "预览图无效"
    );
    Ok(buf)
}
pub fn append(ctx: &AtelierContext, items: &mut Vec<Value>, only: Option<&str>) -> Result<()> {
    for row in items.iter_mut() {
        row["enabled"] = json!(true);
    }
    if let Some(key) = only {
        if location(ctx, key)?.is_file() {
            append_one(ctx, items, key)?;
        }
        return Ok(());
    }
    let folder = ctx.data_dir.join("disabled-mods");
    reject_links(&folder)?;
    if !folder.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some(key) = entry
            .file_name()
            .to_str()
            .and_then(|v| v.strip_suffix(".zip"))
            .map(str::to_owned)
        else {
            continue;
        };
        if location(ctx, &key).is_err() {
            continue;
        }
        append_one(ctx, items, &key)?;
    }
    Ok(())
}

fn append_one(ctx: &AtelierContext, items: &mut Vec<Value>, key: &str) -> Result<()> {
    let Ok(mut row) = read_row(ctx, key) else {
        // One damaged snapshot must not hide all the user's other mods.
        let n = key.rsplit('-').next().unwrap().parse::<u32>()?;
        let group = if key.starts_with("主战者-") {
            "leaders"
        } else if key.starts_with("主界面-") {
            "homes"
        } else if key.starts_with("战场-") {
            "stages"
        } else {
            "cards"
        };
        items.push(json!({"id":n,"key":format!("paused-{key}"),"storedKey":key,"name":format!("停用记录异常 · {key}"),"group":group,"tags":[],"damaged":true,"enabled":false,"modified":0}));
        return Ok(());
    };
    if items.iter().any(|item| item["key"] == key) {
        row["key"] = json!(format!("paused-{key}"));
        row["conflict"] = json!(true);
    }
    items.push(row);
    Ok(())
}

pub(super) fn verify(path: &Path) -> Result<()> {
    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        ensure!(file.size() <= 256 << 20, "单项过大");
        let size = std::io::copy(&mut file, &mut std::io::sink())?;
        ensure!(size == file.size(), "停用存档验证失败");
    }
    Ok(())
}

pub fn change(
    ctx: &mut AtelierContext,
    key: &str,
    action: &str,
    active: Option<&Value>,
) -> Result<()> {
    let path = location(ctx, key)?;
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let leader = id(key, "主战者-");
    match action {
        "disable" => {
            if id(key, "主界面-").is_some() {
                home::recovery::ensure_exportable(ctx, Some(&BTreeSet::from([key.to_owned()])))?;
            }
            ensure!(!path.exists(), "已有同一资源的停用版本，请先处理该记录");
            let mut row = active.context("当前模组已变化，请刷新")?.clone();
            ensure!(
                row["key"] == key && row["enabled"] != false,
                "当前模组未启用"
            );
            let scope = PackScope {
                cards: true,
                homes: true,
                stages: true,
            };
            let rows: Vec<_> = if leader.is_some() {
                vec![]
            } else {
                records(ctx, scope, None, false)?
                    .into_iter()
                    .filter(|r| r.owner == key)
                    .collect()
            };
            row["server"] = json!(ctx.server);
            if row["group"] == "cards" {
                row["installed"] = workshop_install::snapshot(ctx, key)?;
            }
            let thumbnail = cover(ctx, &row).unwrap_or_default();
            fs::create_dir_all(path.parent().unwrap())?;
            export::write_paused(ctx, rows.clone(), &path, &row, &thumbnail)?;
            let result = (|| -> Result<()> {
                verify(&path)?;
                read_row(ctx, key)?;
                if let Some(n) = leader {
                    leaders::apply_locked(ctx, &[(n, None, None)])?;
                } else {
                    restore(ctx, rows, BTreeSet::new(), false, &mut |_, _| {})?;
                }
                Ok(())
            })();
            if result.is_err() {
                let _ = fs::remove_file(&path);
            }
            result
        }
        "enable" => {
            ensure!(
                active.is_none(),
                "此资源已有新修改，已保留停用版本。请先处理当前模组"
            );
            let row = read_row(ctx, key)?;
            if let Some(n) = leader {
                let d = u32::try_from(row["donor"].as_u64().context("缺少主战者来源")?)?;
                let classic = row["classic"] == true;
                leaders::apply_locked(ctx, &[(n, (!classic).then_some(d), classic.then_some(d))])?;
            } else {
                import::resume(ctx, &path, key)?;
            }
            fs::remove_file(path).context("模组已启用，停用存档清理失败，请刷新")?;
            Ok(())
        }
        "forget" => {
            ensure!(path.is_file(), "未找到停用模组");
            if key.parse::<u32>().is_ok() && active.is_none() {
                let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
                let mut tx = Transaction::new(scratch.path());
                workshop_install::forget(ctx, &mut tx, &BTreeSet::from([key.to_owned()]))?;
                tx.commit(|_| {})?;
            }
            fs::remove_file(path)?;
            Ok(())
        }
        _ => bail!("无效的模组开关操作"),
    }
}
