use super::*;
use crate::{
    cross_server::pack_material,
    texture_io::{crypt, texture, unpack},
    transaction::sibling,
};
use atelier_audio::pck;
use serde_json::json;
use std::io::Write;
use zip::{write::SimpleFileOptions, ZipWriter};
struct Archive {
    zip: ZipWriter<fs::File>,
    items: Vec<Value>,
}
impl Archive {
    fn start(&mut self, name: &str) -> Result<()> {
        self.zip.start_file(
            name,
            SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .compression_level(Some(3))
                .large_file(true),
        )?;
        Ok(())
    }
    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.start(name)?;
        self.zip.write_all(bytes)?;
        Ok(())
    }
    fn append(&mut self, row: &Record, mut meta: Value, bytes: &[u8]) -> Result<()> {
        self.write(&self.items.len().to_string(), bytes)?;
        meta["owner"] = json!(row.owner);
        meta["name"] = json!(row.name);
        self.items.push(meta);
        Ok(())
    }
    fn resource(
        &mut self,
        ctx: &AtelierContext,
        row: &Record,
        current: &[u8],
        base: String,
        cross: bool,
    ) -> Result<()> {
        let name = &row.name;
        let home_id = id(&row.owner, "主界面-");
        if home_id.is_some_and(|n| *name == home::resource(n)) {
            return self.append(
                row,
                json!({"kind":"home-bundle","base":base}),
                &crypt(ctx, name, current)?,
            );
        }
        // Reduced stages contain multiple CABs and large streaming data. Flattening
        // them as materials discards their scene layout and hits the material limit.
        if name.starts_with("Scenes/BGb") {
            let stage = id(&row.owner, "战场-").context("场景缺少场地编号")?;
            let scenes = stages::scenes(stage);
            ensure!(scenes.contains(name), "场景资源与场地不一致");
            ensure!(current.len() <= 256 << 20, "场景过大，无法导出");
            self.append(row, json!({"kind":"resource","base":base}), current)?;
            if name == &scenes[0] {
                if let Some(recipe) = stages::current_recipe(ctx, stage, current)? {
                    self.append(
                        row,
                        json!({"kind":"recipe","sceneHash":digest(current)}),
                        &serde_json::to_vec(&recipe)?,
                    )?;
                }
            }
            return Ok(());
        }
        let face = cross
            && ctx
                .cards
                .iter()
                .find(|c| c.id.to_string() == row.owner)
                .is_some_and(|c| {
                    cards::variant_faces(ctx, c)
                        .iter()
                        .any(|f| format!("{MATERIALS}{}_M", f.art) == *name)
                });
        if face
            || name.starts_with(stages::COVER)
            || home_id.is_some_and(|n| home::previews::names(n).contains(name))
            || [TEXTURES, "Card/Header/", "Card/IconCrest/", "UI/Emblem/"]
                .iter()
                .any(|s| name.starts_with(s))
        {
            let image = format!("images/{}.png", self.items.len());
            let rgba = texture(ctx, name, &unpack(ctx, name, current)?, false)?.rgba()?;
            self.write(&image, &atelier_tex::write_png(&rgba)?)?;
            self.append(
                row,
                json!({"kind":"resource","base":base,"image":image}),
                current,
            )?;
        } else {
            let (raw, shaders) = pack_material(ctx, name, current)?;
            let kind = if cross {
                "cross-material"
            } else {
                "portable-bundle"
            };
            self.append(
                row,
                json!({"kind":kind,"base":base,"shaders":shaders}),
                &raw,
            )?;
        }
        Ok(())
    }
}
pub(super) fn write(
    ctx: &AtelierContext,
    rows: Vec<Record>,
    path: &Path,
    source: Option<&Transaction>,
    progress: &mut Progress<'_>,
) -> Result<usize> {
    write_inner(ctx, rows, path, source, progress, None)
}

/// A paused mod keeps just the edited files and scoped table changes. Unlike a
/// distribution archive, it doesn't need manual-install duplicates or shaders.
pub(super) fn write_paused(
    ctx: &AtelierContext,
    rows: Vec<Record>,
    path: &Path,
    info: &Value,
    cover: &[u8],
) -> Result<usize> {
    write_inner(ctx, rows, path, None, &mut |_, _| {}, Some((info, cover)))
}
fn flush_titles(master: &mut Option<Vec<u8>>, titles: &mut Vec<(i64, String)>) -> Result<()> {
    if !titles.is_empty() {
        let bytes = master.as_mut().context("主表未生成")?;
        *bytes = rename::rename_cards(bytes, titles)?;
        titles.clear();
    }
    Ok(())
}

fn write_inner(
    ctx: &AtelierContext,
    rows: Vec<Record>,
    path: &Path,
    source: Option<&Transaction>,
    progress: &mut Progress<'_>,
    paused: Option<(&Value, &[u8])>,
) -> Result<usize> {
    let cross = source.is_some();
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("zip")),
        "请选择 .zip 文件"
    );
    let tmp = sibling(path)?;
    let mut archive = Archive {
        zip: ZipWriter::new(tmp.reopen()?),
        items: vec![],
    };
    let mut manual = BTreeSet::new();
    let mut master = None;
    let mut titles = Vec::new();
    // Read the shared master and the first backup once. Older installations
    // can have different per-owner backups. Compare those independently.
    let snapshot = rows
        .iter()
        .find(|r| r.name == MASTER)
        .map(|row| -> Result<_> {
            let target = ctx.master_path()?;
            let current = match source {
                Some(tx) => tx.current(target)?,
                None => fs::read(target)?,
            };
            Ok((&row.backup, fs::read(&row.backup)?, current))
        })
        .transpose()?;
    let mut diff = snapshot
        .as_ref()
        .map(|(_, old, current)| master_edits::Differences::new(old, current));
    for (i, row) in rows.iter().enumerate() {
        progress(0.8 * i as f32 / rows.len() as f32, &row.owner);
        let target = &asset(ctx, &row.name)?.path;
        if row.name == MASTER {
            let (baseline, old, current) = snapshot.as_ref().context("缺少主表")?;
            let separate;
            let (original, changes) = if *baseline == &row.backup {
                (
                    old,
                    diff.as_mut()
                        .context("缺少主表")?
                        .for_owner(ctx, &row.owner)?,
                )
            } else {
                separate = fs::read(&row.backup)?;
                (
                    &separate,
                    master_edits::differences(ctx, &row.owner, &separate, current)?,
                )
            };
            for change in changes {
                let mut meta = json!({"kind":change.kind,"before":change.before});
                if let Some(group) = change.group {
                    meta["group"] = json!(group);
                }
                master.get_or_insert_with(|| original.clone());
                if meta["kind"] == "card-name" {
                    titles.push((
                        row.owner.parse()?,
                        change.after.as_str().context("卡名无效")?.to_owned(),
                    ));
                } else {
                    flush_titles(&mut master, &mut titles)?;
                    let data = master.as_mut().context("主表未生成")?;
                    *data = patch(
                        ctx,
                        data,
                        &row.owner,
                        meta["kind"].as_str().context("无效主表项")?,
                        change.group,
                        &change.after,
                    )?;
                }
                archive.append(row, meta, &serde_json::to_vec(&change.after)?)?;
                manual.insert(target);
            }
            continue;
        }
        if !cross
            && paused.is_none()
            && row.name.ends_with(".pck")
            && row.owner.parse::<i64>().is_ok()
        {
            let clips = voice_inventory::changes(ctx, &row.owner, &row.name)?;
            if !clips.is_empty() {
                manual.insert(target);
            }
            for (key, (base, clip)) in clips {
                archive.append(
                    row,
                    json!({"kind":"voice","media":[key.bank,key.media],"base":base}),
                    &clip,
                )?;
            }
            continue;
        }
        let old = fs::read(&row.backup)?;
        let current = match source {
            Some(tx) => tx.current(target)?,
            None => fs::read(target)?,
        };
        if current == old {
            continue;
        }
        let count = archive.items.len();
        if row.name.ends_with(".pck") {
            let original = pck::media_slots(&old)?;
            for (key, clip) in pck::media_slots(&current)? {
                if let Some(before) = original.get(&key).filter(|b| **b != clip) {
                    archive.append(
                        row,
                        json!({"kind":"voice","media":[key.bank,key.media],"base":digest(before)}),
                        &clip,
                    )?;
                }
            }
        } else if paused.is_some() && !row.owner.starts_with("主界面-") {
            ensure!(current.len() <= 256 << 20, "单项资源过大，无法安全停用");
            archive.append(
                row,
                json!({"kind":"resource","base":digest(&old)}),
                &current,
            )?;
            if let Some(n) = id(&row.owner, "战场-") {
                if row.name == stages::scenes(n)[0] {
                    if let Some(recipe) = stages::current_recipe(ctx, n, &current)? {
                        archive.append(
                            row,
                            json!({"kind":"recipe"}),
                            &serde_json::to_vec(&recipe)?,
                        )?;
                    }
                }
            }
        } else {
            archive
                .resource(ctx, row, &current, digest(&old), cross)
                .with_context(|| format!("导出失败 · {} · {}", row.owner, row.name))?;
        }
        if archive.items.len() != count {
            manual.insert(target);
        }
    }
    flush_titles(&mut master, &mut titles)?;
    let count = archive.items.len();
    ensure!(
        count != 0 || paused.is_some_and(|(info, _)| info["group"] == "leaders"),
        "所选范围没有已写入的更改"
    );
    if let Some((row, cover)) = paused {
        archive.write("item.json", &serde_json::to_vec(row)?)?;
        if !cover.is_empty() {
            archive.write("cover.png", cover)?;
        }
    } else if !cross {
        for target in manual {
            let relative = target
                .strip_prefix(ctx.persistent.as_ref().context("未连接游戏")?)?
                .to_string_lossy()
                .replace('\\', "/");
            archive.start(&relative)?;
            if target == ctx.master_path()? {
                archive
                    .zip
                    .write_all(master.as_deref().context("主表未生成")?)?;
            } else {
                std::io::copy(&mut fs::File::open(target)?, &mut archive.zip)?;
            }
        }
    }
    archive.write("manifest", &serde_json::to_vec(&archive.items)?)?;
    archive.zip.finish()?.sync_all()?;
    if paused.is_some() {
        tmp.persist_noclobber(path)?;
    } else {
        tmp.persist(path)?;
    }
    Ok(count)
}
