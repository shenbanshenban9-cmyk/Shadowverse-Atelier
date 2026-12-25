use super::{foil_name, variant_faces, CREST, EMBLEM, HEADER};
use crate::{
    backup::reject_links,
    context::MASTER,
    master_edits,
    texture_io::{self, MATERIALS, TEXTURES},
    AtelierContext, Result,
};
use atelier_audio::pck;
use atelier_master::catalog::CardEntry;
use atelier_tex::{decode, encode_mip_chain, DecodeOptions, EncodeOptions};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    time::SystemTime,
};

fn changed(
    ctx: &AtelierContext,
    card: &CardEntry,
    name: &str,
    old: &[u8],
    new: &[u8],
) -> Result<bool> {
    if old == new {
        return Ok(false);
    }
    if name == MASTER {
        return Ok(!master_edits::differences(ctx, &card.id.to_string(), old, new)?.is_empty());
    }
    if name.ends_with(".pck") {
        return Ok(pck::media_slots(old)? != pck::media_slots(new)?);
    }
    if name.starts_with(MATERIALS)
        && variant_faces(ctx, card)
            .iter()
            .any(|f| foil_name(ctx, &f.art).as_deref() == Some(name))
    {
        return Ok(true);
    }
    if ![MATERIALS, TEXTURES, HEADER, CREST, EMBLEM]
        .iter()
        .any(|p| name.starts_with(p))
    {
        return Ok(false);
    }
    let original = texture_io::texture(ctx, name, &texture_io::unpack(ctx, name, old)?, true)?;
    let before = original.rgba()?;
    let after =
        texture_io::texture(ctx, name, &texture_io::unpack(ctx, name, new)?, false)?.rgba()?;
    if before.dimensions() != after.dimensions() {
        return Ok(true);
    }
    if before == after {
        return Ok(false);
    }
    // Older restores recompressed the original PNG. Compare one more round trip.
    let format = texture_io::writable(original.meta.format);
    let level = encode_mip_chain(
        &before,
        format,
        EncodeOptions {
            flip_vertical: true,
            mipmaps: false,
        },
    )?;
    Ok(decode(
        &level.bytes,
        before.width(),
        before.height(),
        format,
        DecodeOptions {
            flip_vertical: true,
        },
    )? != after)
}

fn backups(
    ctx: &AtelierContext,
    only: Option<i64>,
) -> Result<BTreeMap<(i64, String), (SystemTime, PathBuf)>> {
    let mut result = BTreeMap::new();
    for root in ctx.backup_roots() {
        if !root.is_dir() || reject_links(&root).is_err() {
            continue;
        }
        for owner in fs::read_dir(root)? {
            let owner = owner?;
            let Ok(id) = owner.file_name().to_string_lossy().parse::<i64>() else {
                continue;
            };
            if only.is_some_and(|wanted| wanted != id) {
                continue;
            }
            if !owner.file_type()?.is_dir() || reject_links(&owner.path()).is_err() {
                continue;
            }
            for file in fs::read_dir(owner.path())? {
                let file = file?;
                let name = file.file_name().to_string_lossy().into_owned();
                if !file.file_type()?.is_file() || name.ends_with(".tmp") {
                    continue;
                }
                let candidate = (file.metadata()?.modified()?, file.path());
                let first = result
                    .entry((id, name))
                    .or_insert_with(|| candidate.clone());
                if candidate < *first {
                    *first = candidate;
                }
            }
        }
    }
    Ok(result)
}
pub fn modified_card_ids(ctx: &AtelierContext) -> Result<Vec<i64>> {
    modified_card_ids_for(ctx, None)
}

pub fn modified_card_ids_for(ctx: &AtelierContext, only: Option<i64>) -> Result<Vec<i64>> {
    let cards: BTreeMap<_, _> = ctx.cards.iter().map(|c| (c.id, c)).collect();
    let paths: BTreeMap<_, _> = ctx
        .assets
        .iter()
        .filter_map(|(n, a)| Some((a.path.file_name()?.to_str()?, (n, &a.path))))
        .collect();
    let mut result = BTreeSet::new();
    let baseline = master_edits::baseline_path(ctx)?;
    // Compare ordinary resources first. The shared master may occur in dozens
    // of owner directories, and semantic checks are only needed as a last resort.
    let mut entries: Vec<_> = backups(ctx, only)?.into_iter().collect();
    let master = ctx
        .assets
        .get(MASTER)
        .and_then(|a| a.path.file_name())
        .and_then(|s| s.to_str());
    entries.sort_by_key(|((_, name), _)| Some(name.as_str()) == master);
    let mut shared = None;
    for ((id, file), (_, backup)) in entries {
        let (Some(card), Some(&(name, path))) = (cards.get(&id), paths.get(file.as_str())) else {
            continue;
        };
        if result.contains(&id) || !path.is_file() {
            continue;
        }
        let source = if name == MASTER {
            baseline.as_ref().unwrap_or(&backup)
        } else {
            &backup
        };
        let different = if name == MASTER && baseline.is_some() {
            if shared.is_none() {
                shared = Some((fs::read(source)?, fs::read(path)?));
            }
            let (old, new) = shared.as_ref().expect("master loaded above");
            changed(ctx, card, name, old, new)?
        } else {
            changed(ctx, card, name, &fs::read(source)?, &fs::read(path)?)?
        };
        if different {
            result.insert(id);
        }
    }
    Ok(result.into_iter().collect())
}
