//! The in-game selector and the gallery use separate textures, independent
//! of the animated home prefab. Keep the three resources in one transaction.
use super::bundle;
use crate::{
    backup::owner_backup,
    bundles::put_asset,
    texture_io::{encode_home_preview, load_original_bundle, original_path, texture, unpack},
    transaction::{fingerprint, Transaction},
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_unity::BundleArchive;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs};

pub(crate) fn names(id: u32) -> [String; 2] {
    [
        format!("UI/Home/utx_pict_Illustration_{id}"),
        format!("UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_{id}"),
    ]
}

#[derive(Serialize, Deserialize)]
pub(super) struct Stamp {
    original: String,
    applied: String,
}
pub(super) type Stamps = BTreeMap<String, Stamp>;

pub(super) fn stage(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    id: u32,
    source: Option<u32>,
    plain: &[u8],
    supplied: impl Fn(&str) -> bool,
) -> Result<(Option<u32>, Stamps)> {
    let (source, embedded) = match source {
        Some(donor) => (Some(donor), None),
        None => bundle::preview_source(&BundleArchive::parse(plain)?, id)?,
    };
    let mut stamps = Stamps::new();
    let mut poster = None;
    for (slot, target) in names(id).into_iter().enumerate() {
        let Some(asset) = ctx.assets.get(&target).filter(|a| a.path.is_file()) else {
            continue;
        };
        let base = fs::read(original_path(ctx, &target)?)?;
        let next = if supplied(&target) {
            let bytes = tx.current(&asset.path)?;
            texture(ctx, &target, &unpack(ctx, &target, &bytes)?, false)?.rgba()?;
            bytes
        } else {
            let matching = source
                .map(|n| names(n)[slot].clone())
                .filter(|name| ctx.assets.get(name).is_some_and(|a| a.path.is_file()));
            // A transferred full illustration can differ between regions.
            // Prefer the exact portable image over a local gallery counterpart.
            if let Some(name) = matching.filter(|_| slot == 0 || embedded.is_none()) {
                let donor = texture(ctx, &name, &load_original_bundle(ctx, &name)?, true)?;
                encode_home_preview(ctx, &target, &base, &donor.rgba()?, Some(&donor))?
            } else {
                if poster.is_none() {
                    poster = Some(if let Some(encoded) = &embedded {
                        ensure!(encoded.len() <= 12 << 20, "主界面预览数据过大");
                        let image = STANDARD.decode(encoded)?;
                        ensure!(image.len() <= 8 << 20, "主界面预览数据过大");
                        image::load_from_memory(&image)?.to_rgba8()
                    } else if let Some(n) = source.filter(|n| {
                        ctx.assets
                            .get(&super::resource(*n))
                            .is_some_and(|a| a.path.is_file())
                    }) {
                        atelier_tex::read_png(&bundle::home_preview_png(ctx, n, true)?)?
                    } else {
                        // An older custom prefab may have neither a donor nor a poster.
                        continue;
                    });
                }
                encode_home_preview(ctx, &target, &base, poster.as_ref().unwrap(), None)?
            }
        };
        let stamp = Stamp {
            original: super::recovery::sha(&base),
            applied: super::recovery::sha(&next),
        };
        if !supplied(&target) {
            put_asset(ctx, tx, &format!("主界面-{id}"), &target, next)?;
        }
        stamps.insert(target, stamp);
    }
    Ok((source, stamps))
}

fn official(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| super::recovery::matches_file(path, s).unwrap_or(false))
}

pub(super) fn pending(
    ctx: &AtelierContext,
    id: u32,
    source: Option<u32>,
    stamps: Option<&Stamps>,
) -> bool {
    let Some(stamps) = stamps else {
        // Only offer to migrate a recorded replacement with a known source.
        // An original home or a leftover backup by itself is not an edit.
        let Some(donor) = source else { return false };
        return names(id)
            .into_iter()
            .zip(names(donor))
            .any(|(target, source)| {
                ctx.assets.get(&source).is_some_and(|a| a.path.is_file())
                    && ctx.assets.get(&target).is_some_and(|a| official(&a.path))
            });
    };
    stamps.iter().any(|(name, stamp)| {
        ctx.assets.get(name).is_none_or(|a| {
            fingerprint(&a.path).map(hex::encode).as_ref().ok() != Some(&stamp.applied)
        })
    })
}

/// Validate before a restore or repair. Never overwrite an unrelated newer
/// modification, or copy a previous generation's backup into a new file.
pub(super) fn check(
    ctx: &AtelierContext,
    id: u32,
    stamps: Option<&Stamps>,
    mut restore: Option<&mut Transaction>,
) -> Result<()> {
    for name in names(id) {
        let Some(asset) = ctx.assets.get(&name).filter(|a| a.path.is_file()) else {
            continue;
        };
        let stamp = stamps.and_then(|s| s.get(&name));
        let backup = owner_backup(ctx, &format!("主界面-{id}"), &asset.path);
        if stamp.is_none() && backup.is_none() {
            if restore.is_none() && stamps.is_none() {
                ensure!(
                    official(&asset.path),
                    "主界面 {id} 预览图已有其他修改，未覆盖"
                );
            }
            continue;
        }
        let current = hex::encode(fingerprint(&asset.path)?);
        if let Some(stamp) = stamp {
            if current == stamp.original || (current != stamp.applied && official(&asset.path)) {
                continue;
            }
            ensure!(
                current == stamp.applied,
                "主界面 {id} 预览图已有其他修改，未覆盖"
            );
        }
        let original = backup.context("缺少主界面预览图原件，请先在游戏中修复资源")?;
        let hash = hex::encode(fingerprint(&original)?);
        if current == hash {
            continue;
        }
        if let Some(stamp) = stamp {
            ensure!(hash == stamp.original, "主界面 {id} 预览图原件校验失败");
        }
        if let Some(tx) = restore.as_deref_mut() {
            tx.put(asset.path.clone(), fs::read(original)?)?;
        }
    }
    Ok(())
}
