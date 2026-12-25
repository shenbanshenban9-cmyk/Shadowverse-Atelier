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
        if row.owner.starts_with("主界面-") {
            return self.append(
                row,
                json!({"kind":"home-bundle","base":base}),
                &crypt(ctx, name, current)?,
            );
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
        if let Some(n) = id(&row.owner, "战场-") {
            if name == &stages::scenes(n)[0] {
                if let Some(recipe) = stages::current_recipe(ctx, n, current)? {
                    self.append(
                        row,
                        json!({"kind":"recipe","sceneHash":digest(current)}),
                        &serde_json::to_vec(&recipe)?,
                    )?;
                }
            }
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
    for (i, row) in rows.iter().enumerate() {
        progress(0.8 * i as f32 / rows.len() as f32, &row.owner);
        let target = &asset(ctx, &row.name)?.path;
        let old = fs::read(&row.backup)?;
        let current = match source {
            Some(tx) => tx.current(target)?,
            None => fs::read(target)?,
        };
        if current == old {
            continue;
        }
        let count = archive.items.len();
        if row.name == MASTER {
            for change in master_edits::differences(ctx, &row.owner, &old, &current)? {
                let mut meta = json!({"kind":change.kind,"before":change.before});
                if let Some(group) = change.group {
                    meta["group"] = json!(group);
                }
                let value = master.get_or_insert_with(|| old.clone());
                *value = patch(
                    ctx,
                    value,
                    &row.owner,
                    meta["kind"].as_str().unwrap(),
                    change.group,
                    &change.after,
                )?;
                archive.append(row, meta, &serde_json::to_vec(&change.after)?)?;
            }
        } else if row.name.ends_with(".pck") {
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
        } else {
            archive.resource(ctx, row, &current, digest(&old), cross)?;
        }
        if archive.items.len() != count {
            manual.insert(target);
        }
    }
    let count = archive.items.len();
    ensure!(count != 0, "所选范围没有已写入的更改");
    if !cross {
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
    tmp.persist(path)?;
    Ok(count)
}
