use super::*;
use crate::context::MASTER;
use crate::{bundles::put_asset, texture_io, transaction::fingerprint};
use atelier_master::battle_field::{self, FieldEdit, Target};
use atelier_tex::{write_png, RgbaImage, TextureFormat};

pub(super) type Encode<'a> = dyn Fn(TextureFormat, &RgbaImage) -> Result<Vec<u8>> + 'a;
type Patches = Vec<(String, Vec<u8>)>;

fn donor_match(
    ctx: &AtelierContext,
    dst: &str,
    src: &str,
    encode: &Encode<'_>,
) -> Result<Option<RgbaImage>> {
    let current = texture_io::load_bundle(ctx, dst)?;
    let original = texture_io::load_original_bundle(ctx, src)?;
    let target = texture_io::texture(ctx, dst, &current, false)?;
    let donor = texture_io::texture(ctx, src, &original, true)?;
    let a = target.meta;
    let b = donor.meta;
    if !matches!(
        a.format,
        TextureFormat::Dxt1 | TextureFormat::Dxt5 | TextureFormat::Bc7
    ) || (a.width, a.height) != (b.width, b.height)
    {
        return Ok(None);
    }
    let limit = a.format.level_size(a.width, a.height)?;
    let actual = &target.tree.get("image data")?.bytes()?[..limit];
    let image = donor.rgba()?;
    let native =
        a.format == b.format && donor.tree.get("image data")?.bytes()?.get(..limit) == Some(actual);
    if native || encode(a.format, &image)? == actual {
        Ok(Some(image))
    } else {
        Ok(None)
    }
}

fn previous_fields(
    ctx: &AtelierContext,
    owner: &str,
    id: i64,
) -> Option<battle_field::Coordinates> {
    for root in ctx.backup_roots() {
        let directory = root.join(owner);
        if crate::backup::reject_links(&directory).is_err() {
            continue;
        }
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let path = entry.path();
            let Ok(file) = fs::File::open(&path) else {
                continue;
            };
            use std::io::Read;
            let mut head = [0];
            if (&file).read_exact(&mut head).is_err() || !matches!(head[0], 0xde | 0xdf) {
                continue;
            }
            let Ok(data) = fs::read(path) else {
                continue;
            };
            if let Ok(fields) = battle_field::fields(&data, Target::Card(id)) {
                return Some(fields);
            }
        }
    }
    None
}

fn recover_card(
    ctx: &AtelierContext,
    owner: &str,
    raw: &[u8],
    encode: &Encode<'_>,
) -> Result<Option<(Vec<u8>, u32, Patches)>> {
    let Some(card) = ctx
        .cards
        .iter()
        .find(|c| c.typ == 1 && c.id.to_string() == owner)
    else {
        return Ok(None);
    };
    let Some(previous) = previous_fields(ctx, owner, card.id) else {
        return Ok(None);
    };
    let target = Target::Card(card.id);
    let current = battle_field::fields(raw, target)?;
    let faces = crate::cards::variant_faces(ctx, card);
    let asset = |art: &str| format!("{}{}", texture_io::TEXTURES, art);
    let dst = asset(&card.art);
    let Some(file) = ctx.assets.get(&dst).filter(|a| a.path.is_file()) else {
        return Ok(None);
    };
    let old = texture_io::original_path(ctx, &dst)?;
    if old == file.path || fingerprint(&old)? == fingerprint(&file.path)? {
        return Ok(None);
    }
    let mut selected = None;
    for face in faces.iter().filter(|f| f.variant > 0 && f.state == 0) {
        let src = asset(&face.art);
        if !ctx.assets.get(&src).is_some_and(|a| a.path.is_file()) {
            continue;
        }
        if donor_match(ctx, &dst, &src, encode)?.is_some()
            && selected.replace(face.variant).is_some()
        {
            return Ok(None);
        }
    }
    let Some(group) = selected else {
        return Ok(None);
    };
    let resource = crate::cards::variant_resource(ctx, card, group)?;
    let desired = battle_field::fields(raw, Target::Resource(resource))?;
    if current != previous && current != desired {
        return Ok(None);
    }
    let mut replacements = vec![];
    for face in faces.iter().filter(|f| f.variant == group) {
        let Some(destination) = faces
            .iter()
            .find(|f| f.variant == 0 && f.state == face.state)
        else {
            continue;
        };
        let dst = asset(&destination.art);
        let src = asset(&face.art);
        if ![&dst, &src]
            .iter()
            .all(|n| ctx.assets.get(*n).is_some_and(|a| a.path.is_file()))
        {
            return Ok(None);
        }
        let Some(image) = donor_match(ctx, &dst, &src, encode)? else {
            return Ok(None);
        };
        let path = &ctx.assets[&dst].path;
        if texture_io::original_path(ctx, &dst)? != *path {
            let changed = texture_io::encode_texture_asset(
                ctx,
                &dst,
                &fs::read(path)?,
                &[(destination.art.clone(), write_png(&image)?)],
                Some(&src),
            )?;
            replacements.push((dst, changed));
        }
    }
    Ok(Some((
        battle_field::patch_fields(raw, target, &FieldEdit::new(current, desired))?,
        group,
        replacements,
    )))
}

pub(super) fn migrate(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    owners: &BTreeSet<String>,
    encode: &Encode<'_>,
) -> Result<usize> {
    let master = ctx.master_path()?;
    let original_path = texture_io::original_path(ctx, MASTER)?;
    let original = fs::read(&original_path)?;
    let mut raw = fs::read(master)?;
    let mut restored = 0;
    let mut sources = BTreeMap::new();
    for owner in owners.iter().filter(|owner| owner.starts_with("主界面-")) {
        let Some(id) = owner
            .strip_prefix("主界面-")
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let result = (|| -> Result<Option<Vec<u8>>> {
            let name = crate::home::resource(id);
            let path = &texture_io::asset(ctx, &name)?.path;
            let old = texture_io::original_path(ctx, &name)?;
            if old == *path || fingerprint(&old)? == fingerprint(path)? {
                return Ok(None);
            }
            let Some(source) = crate::home::installed_home_donor(ctx, id)? else {
                return Ok(None);
            };
            let current = crate::home::home_text_values(&raw, id)?;
            if original_path != *master && current != crate::home::home_text_values(&original, id)?
            {
                return Ok(None);
            }
            let donor = crate::home::home_text_values(&raw, source)?;
            let changes = current
                .into_keys()
                .map(|key| {
                    let value = donor.get(&key).cloned().unwrap_or_default();
                    (key, value)
                })
                .collect();
            Ok(Some(crate::home::apply_home_text(&raw, id, &changes)?))
        })();
        if let Ok(Some(updated)) = result {
            raw = updated;
            put_asset(ctx, tx, owner, MASTER, raw.clone())?;
            restored += 1;
        }
    }
    for owner in owners {
        if let Some((updated, group, replacements)) = recover_card(ctx, owner, &raw, encode)? {
            raw = updated;
            put_asset(ctx, tx, owner, MASTER, raw.clone())?;
            for (name, bytes) in replacements {
                put_asset(ctx, tx, owner, &name, bytes)?;
            }
            sources.insert(owner.clone(), group);
            restored += 1;
        }
    }
    stage_edits_with_sources(ctx, tx, owners, &sources)?;
    Ok(restored)
}
