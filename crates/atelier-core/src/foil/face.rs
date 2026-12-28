//! Portable bundles flatten the original face into the material. Resolve the
//! face again on the destination after staging every entry, in either ZIP order.
use super::*;
use crate::{cards, texture_io, transaction::Transaction};
use atelier_master::catalog::CardEntry;

// FileIDs belong to one serialized file. Match the target CAB and object, not
// just the presence of an external link. A first backup can itself be a MOD.
fn follow_face(mut material: Material, face: &BundleArchive, art: &str) -> Result<Option<Vec<u8>>> {
    let (index, texture) = texture_io::named(face, art)?;
    let cab = leaf(&face.files[index].name);
    let old = ptr(main_ptr(&mut material.tree)?)?;
    if old.0 > 0
        && old.1 == texture.path_id
        && external(&material.file, old.0).is_ok_and(|p| leaf(p).eq_ignore_ascii_case(cab))
    {
        return Ok(None);
    }
    let link = (ensure_external(&mut material.file, cab)?, texture.path_id);
    set_ptr(main_ptr(&mut material.tree)?, link)?;
    material.file.save_tree(material.id, &material.tree)?;
    if old.1 != 0 {
        for id in ids(&material.file, ClassId::ASSET_BUNDLE) {
            let mut root = material.file.read_tree(id)?;
            for entry in root.get_mut("m_PreloadTable")?.array_elements_mut()? {
                if ptr(entry)? == old {
                    set_ptr(entry, link)?;
                }
            }
            material.file.save_tree(id, &root)?;
        }
    }
    material.bundle.files[material.cab].data = material.file.encode()?;
    Ok(Some(material.bundle.encode(BundleCompression::Lz4)?))
}

pub(crate) fn sync_card_faces(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    card: &CardEntry,
) -> Result<Vec<String>> {
    let mut updated = Vec::new();
    let variants = cards::variant_faces(ctx, card);
    for f in &variants {
        let art = &f.art;
        let (Some(face), Some(foil)) = (cards::face_asset(ctx, art), foil_name(ctx, art)) else {
            continue;
        };
        let Some(target) = ctx.assets.get(&foil).filter(|a| a.path.is_file()) else {
            continue;
        };
        let source = &asset(ctx, &face)?.path;
        let face_written = tx.contains(source);
        let foil_written = tx.contains(&target.path);
        if face == foil || !(face_written || foil_written) || !source.is_file() {
            continue;
        }
        // Two art IDs can share a material in a modified card master. A
        // one-sided relink would also change the other, unselected printing.
        if variants.iter().any(|peer| {
            peer.art != *art && foil_name(ctx, &peer.art).as_deref() == Some(foil.as_str())
        }) {
            continue;
        }
        let shared = ctx.deps.get(&foil).is_some_and(|deps| deps.contains(&face));
        let direct = shared
            && face.starts_with(texture_io::TEXTURES)
            && crate::card_layers::layers(&ctx.assets, art).is_empty();
        let baseline = original_path(ctx, &foil)?;
        if !direct && !foil_written && baseline == target.path {
            continue;
        }
        let raw = tx.current(&target.path)?;
        if direct {
            // Only the precise face being edited is eligible. Do not replace
            // an independent premium illustration or copy between variants.
            if !face_written && raw == fs::read(&baseline)? {
                continue;
            }
            let staged = texture_io::unpack(ctx, &face, &tx.current(source)?)?;
            let material = Material::load(texture_io::unpack(ctx, &foil, &raw)?)?;
            if let Some(repaired) = follow_face(material, &staged, art)? {
                let bytes = crypt(ctx, &foil, &repaired)?;
                put_asset(ctx, tx, &card.id.to_string(), &foil, bytes)?;
                updated.push(foil);
            }
            continue;
        }
        let base = fs::read(baseline)?;
        if raw == base {
            continue;
        }
        let mut material = Material::load(texture_io::unpack(ctx, &foil, &raw)?)?;
        let pointer = ptr(main_ptr(&mut material.tree)?)?;
        if shared && pointer.0 > 0 {
            // Native materials already follow the face, including subsequent edits.
            continue;
        }
        let mode = custom::material_mode(&material)?;
        let bytes = if shared {
            let mut native = Material::load(texture_io::unpack(ctx, &foil, &base)?)?;
            let (fid, pid) = ptr(main_ptr(&mut native.tree)?)?;
            if fid <= 0 || pid == 0 {
                continue;
            }
            let cab = external(&native.file, fid)?;
            let staged = texture_io::unpack(ctx, &face, &tx.current(source)?)?;
            let Some(i) = cab_id(&staged, cab) else {
                continue;
            };
            let file = SerializedFile::parse(&staged.files[i].data)?;
            ensure!(
                file.objects()
                    .get(&pid)
                    .is_some_and(|o| o.class_id == ClassId::TEXTURE_2D),
                "闪卡 {art} 找不到对应的卡面贴图"
            );
            if let Some(recipe) = mode {
                // The recipe is stored in the mask even in old archives without
                // manifest metadata. Rebuild with local CABs, dropping the stale copy.
                let action = recipe.parse::<FoilAction>().map_err(anyhow::Error::msg)?;
                build_workshop_foil(ctx, art, &action)?
            } else if face_written && foil_written {
                // A paired, non-recipe effect (e.g. a donor) keeps its shader and
                // parameters. FileIDs are local to each CAB, never copy one verbatim.
                let index = ensure_external(&mut material.file, leaf(cab))?;
                let link = (index, pid);
                set_ptr(main_ptr(&mut material.tree)?, link)?;
                material.file.save_tree(material.id, &material.tree)?;
                for id in ids(&material.file, ClassId::ASSET_BUNDLE) {
                    let mut root = material.file.read_tree(id)?;
                    for entry in root.get_mut("m_PreloadTable")?.array_elements_mut()? {
                        if ptr(entry)? == pointer {
                            set_ptr(entry, link)?;
                        }
                    }
                    material.file.save_tree(id, &root)?;
                }
                material.bundle.files[material.cab].data = material.file.encode()?;
                crypt(ctx, &foil, &material.bundle.encode(BundleCompression::Lz4)?)?
            } else {
                continue;
            }
        } else {
            // A few alternate arts use distinct ordinary and premium textures.
            // Never change the premium artwork until the ordinary face is edited.
            if mode.is_none() {
                continue;
            }
            let face_bytes = tx.current(source)?;
            if face_bytes == fs::read(original_path(ctx, &face)?)? {
                continue;
            }
            texture_io::copy_face_to_material(ctx, &foil, material.bundle, &face, &face_bytes)?
        };
        put_asset(ctx, tx, &card.id.to_string(), &foil, bytes)?;
        updated.push(foil);
    }
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, io::Read, path::PathBuf};

    // An optional single-card archive supplies the user's exported regular
    // evolved illustration. All staged files live under the test directory.
    #[test]
    #[ignore = "requires ATELIER_FOIL_GAME and ATELIER_FOIL_KEY, reads game assets only"]
    fn evolved_variant_repairs_embedded_and_wrong_external_main_textures() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let game = PathBuf::from(env::var("ATELIER_FOIL_GAME")?);
        let key = fs::read(env::var("ATELIER_FOIL_KEY")?)?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), key)?.reader(&game)?;
        for owner in [10474120_i64, 10874110] {
            let card = ctx.cards.iter().find(|c| c.id == owner).unwrap().clone();
            let faces = cards::variant_faces(&ctx, &card);
            let art = |group: u32, state| {
                faces
                    .iter()
                    .find(|f| f.variant == group && f.state == state)
                    .unwrap()
                    .art
                    .clone()
            };
            let before = cards::face_asset(&ctx, &art(1, 0)).unwrap();
            let normal = cards::face_asset(&ctx, &art(0, 1)).unwrap();
            let evolved = art(1, 1);
            assert_eq!(evolved, (owner * 10 + 3).to_string());
            let face = cards::face_asset(&ctx, &evolved).unwrap();
            let foil = foil_name(&ctx, &evolved).unwrap();
            let old = fs::read(&asset(&ctx, &foil)?.path)?;
            let dst = tmp.path().join(format!("{evolved}_M"));
            let source = tmp.path().join(&evolved);
            let mut bytes = fs::read(&asset(&ctx, &face)?.path)?;
            if let Some(path) = env::var_os(format!("ATELIER_FACE_{owner}")) {
                let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
                let rows: Vec<serde_json::Value> =
                    serde_json::from_reader(zip.by_name("manifest")?)?;
                let row = rows.iter().find(|r| r["name"] == normal).unwrap();
                let mut png = vec![];
                zip.by_name(row["image"].as_str().unwrap())?
                    .take(32 << 20)
                    .read_to_end(&mut png)?;
                let pic = atelier_tex::read_png(&png)?;
                let target = texture_io::current_rgba(&ctx, &face)?;
                let resized = resize_lanczos3(&pic, target.width(), target.height())?;
                bytes = texture_io::import_texture_image(
                    &ctx,
                    &face,
                    &bytes,
                    atelier_tex::write_png(&resized)?,
                )?;
            }
            fs::write(&source, &bytes)?;
            ctx.assets.get_mut(&face).unwrap().path = source.clone();
            ctx.assets.get_mut(&foil).unwrap().path = dst.clone();
            let embedded = texture_io::copy_face_to_material(
                &ctx,
                &foil,
                texture_io::unpack(&ctx, &foil, &old)?,
                &before,
                &fs::read(&asset(&ctx, &before)?.path)?,
            )?;
            let wrong = follow_face(
                Material::load(texture_io::unpack(&ctx, &foil, &old)?)?,
                &load_bundle(&ctx, &normal)?,
                &art(0, 1),
            )?
            .unwrap();
            let wrong = crypt(&ctx, &foil, &wrong)?;
            for (initial, broken) in [(&old, false), (&embedded, true), (&wrong, true)] {
                fs::write(&dst, initial)?;
                let mut tx = Transaction::new(tmp.path());
                tx.put(source.clone(), bytes.clone())?;
                let updated = sync_card_faces(&ctx, &mut tx, &card)?;
                assert_eq!(updated, if broken { vec![foil.clone()] } else { vec![] });
                let fixed = tx.current(&dst)?;
                let material = texture_io::unpack(&ctx, &foil, &fixed)?;
                let bound = texture_io::read_material_main_texture(&ctx, &foil, &material, false)?;
                assert!(bound.file_id > 0);
                assert!(bound.texture.rgba()? == texture_io::current_rgba(&ctx, &face)?);
                assert!(sync_card_faces(&ctx, &mut tx, &card)?.is_empty());
                assert_eq!(fs::read(&dst)?, *initial);
            }
        }
        Ok(())
    }
}
