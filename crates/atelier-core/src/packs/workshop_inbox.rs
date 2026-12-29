//! Store only the validated, target-native payload in the private inbox.
//! Game writes and backups still happen together, after the user picks cards.
use super::*;
use serde_json::json;
use std::{fs::File, io::Read};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

type Archive = ZipArchive<File>;

fn rows(ctx: &AtelierContext, zip: &mut Archive) -> Result<Vec<Value>> {
    let data = zip.by_name("manifest")?;
    ensure!(data.size() <= 4 << 20, "清单过大");
    let items: Vec<Value> = serde_json::from_reader(data.take((4 << 20) + 1))?;
    ensure!(
        !items.is_empty() && items.len() <= 4096,
        "待导入卡牌清单无效"
    );
    let mut expected = 1;
    let mut owners = BTreeSet::new();
    for (i, item) in items.iter().enumerate() {
        let owner = item["owner"].as_str().context("缺少卡牌编号")?;
        ensure!(
            owner.len() == 8
                && !owner.starts_with('0')
                && owner.bytes().all(|b| b.is_ascii_digit()),
            "卡牌编号无效"
        );
        owners.insert(owner);
        ensure!(
            item["sourcePlatform"] == "pc" && item["sourceServer"] == json!(ctx.server),
            "请切回下载时的区服再导入"
        );
        let name = item["name"].as_str().context("卡牌资源名称无效")?;
        let supported = match item["kind"].as_str() {
            Some("field" | "card-name" | "summon-name") => name == MASTER,
            Some("voice") => name.ends_with(".pck"),
            Some("portable-bundle" | "resource") => name != MASTER && !name.ends_with(".pck"),
            _ => false,
        };
        ensure!(
            supported && zip.index_for_name(&i.to_string()).is_some(),
            "卡牌资源无效或缺失"
        );
        expected += 1;
        if let Some(image) = item.get("image") {
            let png = format!("images/{i}.png");
            ensure!(
                image.as_str() == Some(png.as_str()) && zip.index_for_name(&png).is_some(),
                "卡牌预览图无效"
            );
            expected += 1;
        }
    }
    ensure!(
        owners.len() <= 100 && zip.len() == expected,
        "待导入卡牌数量或文件不匹配"
    );
    Ok(items)
}

pub fn workshop_inbox_view(ctx: &AtelierContext, zip: &mut Archive) -> Result<Value> {
    let source = rows(ctx, zip)?;
    let mut items = Vec::new();
    let mut owners = BTreeSet::new();
    for (i, row) in source.iter().enumerate() {
        let owner = row["owner"].as_str().unwrap();
        owners.insert(owner);
        let mut item = json!({"id":owner,"name":row["name"],"kind":row["kind"]});
        if let Some(part) = row.get("workshopPart") {
            item["workshopPart"] = part.clone();
        }
        match row["kind"].as_str() {
            Some("card-name") => {
                let data = zip.by_name(&i.to_string())?;
                ensure!(data.size() <= 8192, "卡名过长");
                item["title"] = json!(serde_json::from_reader::<_, String>(data.take(8193))?);
                item["kind"] = json!("name");
            }
            // This is a linked summon edit, not a replacement card title.
            Some("summon-name") => {}
            Some("portable-bundle" | "resource") if row["image"].is_string() => {
                item["kind"] = json!("image");
                item["file"] = row["image"].clone();
            }
            Some("portable-bundle") => item["kind"] = json!("foil"),
            _ => {}
        }
        items.push(item);
    }
    Ok(json!({"schema":1,"count":owners.len(),"workshop":true,
        "publishedPlatform":source[0]["publishedPlatform"],"publishedServer":source[0]["publishedServer"],
        "targetServer":source[0]["sourceServer"],"items":items,"labels":owners}))
}

pub fn queue_workshop(
    ctx: &AtelierContext,
    source: &Path,
    ordered: &[&str],
    platform: &str,
    server: &str,
    sha256: &str,
) -> Result<bool> {
    queue_workshop_selection(ctx, source, ordered, platform, server, sha256, None)
}

pub fn queue_workshop_selection(
    ctx: &AtelierContext,
    source: &Path,
    ordered: &[&str],
    platform: &str,
    server: &str,
    sha256: &str,
    selection: Option<&WorkshopSelection>,
) -> Result<bool> {
    ensure!(ctx.persistent.is_some(), "请先读取游戏资源");
    let token = if let Some(selection) = selection {
        digest(&serde_json::to_vec(&(
            "workshop:v2",
            ctx.server,
            sha256,
            selection,
        ))?)
    } else {
        digest(format!("workshop:v1:{}:{sha256}", ctx.server.label()).as_bytes())
    };
    let path = ctx
        .data_dir
        .join("待导入")
        .join(format!("{}.zip", &token[..32]));
    reject_links(&path)?;
    let partial = path.is_file();
    if partial {
        let current = rows(ctx, &mut ZipArchive::new(File::open(&path)?)?)?;
        if ordered
            .iter()
            .filter(|id| selection.is_none_or(|s| s.includes(id)))
            .all(|id| current.iter().any(|row| row["owner"] == *id))
        {
            return Ok(false);
        }
    }
    let mut temp = crate::transaction::sibling(&path)?;
    workshop_download::convert_selected(
        ctx,
        source,
        temp.as_file_mut(),
        ordered,
        platform,
        server,
        selection,
    )?;
    temp.as_file().sync_all()?;
    let mut archive = ZipArchive::new(temp.reopen()?)?;
    workshop_inbox_view(ctx, &mut archive)?;
    drop(archive);
    if partial {
        // This key was partly consumed. Recreate exactly the requested package.
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    Ok(true)
}

fn remaining(
    zip: &mut Archive,
    rows: &[Value],
    selected: &BTreeSet<String>,
    file: File,
) -> Result<()> {
    let mut out = ZipWriter::new(file);
    let mut rest = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if selected.contains(row["owner"].as_str().unwrap()) {
            continue;
        }
        let mut row = row.clone();
        let n = rest.len();
        out.raw_copy_file_rename(zip.by_name(&i.to_string())?, n.to_string())?;
        if let Some(old) = row["image"].as_str() {
            let image = format!("images/{n}.png");
            out.raw_copy_file_rename(zip.by_name(old)?, &image)?;
            row["image"] = json!(image);
        }
        rest.push(row);
    }
    out.start_file("manifest", SimpleFileOptions::default())?;
    serde_json::to_writer(&mut out, &rest)?;
    out.finish()?.sync_all()?;
    Ok(())
}

// The caller holds the existing game operation lock.
pub(super) fn apply(
    ctx: &mut AtelierContext,
    path: &Path,
    mut zip: Archive,
    chosen: &BTreeSet<String>,
) -> Result<usize> {
    let items = rows(ctx, &mut zip)?;
    let owners: BTreeSet<_> = items
        .iter()
        .map(|r| r["owner"].as_str().unwrap().to_owned())
        .collect();
    let selected: BTreeSet<_> = owners
        .iter()
        .filter(|id| chosen.contains(&format!("cards-{id}")))
        .cloned()
        .collect();
    ensure!(
        !selected.is_empty() && selected.len() == chosen.len(),
        "请选择有效的待导入卡牌"
    );
    let rest = if selected.len() < owners.len() {
        let temp = crate::transaction::sibling(path)?;
        remaining(&mut zip, &items, &selected, temp.reopen()?)?;
        Some(temp)
    } else {
        None
    };
    let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
    let count = import::read_selected(
        ctx,
        &mut zip,
        scratch.path(),
        &selected,
        false,
        Some(&items),
        &mut |_, _| {},
    )?;
    drop(zip);
    if let Some(tmp) = rest {
        tmp.persist(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(count)
}
