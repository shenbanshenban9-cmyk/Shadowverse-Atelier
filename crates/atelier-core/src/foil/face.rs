//! Portable bundles flatten the original face into the material. Resolve the
//! face again on the destination after staging every entry, in either ZIP order.
use super::*;
use crate::{cards, texture_io, transaction::Transaction};
use atelier_master::catalog::CardEntry;

pub(crate) fn sync_card_faces(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    card: &CardEntry,
) -> Result<Vec<String>> {
    let mut updated = Vec::new();
    for f in cards::variant_faces(ctx, card) {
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
        let baseline = original_path(ctx, &foil)?;
        if !foil_written && baseline == target.path {
            continue;
        }
        let raw = tx.current(&target.path)?;
        let base = fs::read(baseline)?;
        if raw == base {
            continue;
        }
        let mut material = Material::load(texture_io::unpack(ctx, &foil, &raw)?)?;
        let pointer = ptr(main_ptr(&mut material.tree)?)?;
        let shared = ctx.deps.get(&foil).is_some_and(|deps| deps.contains(&face));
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
