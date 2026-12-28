//! Add Android-readable metadata to a PC workshop entry without changing the
//! numbered payload, shader references or the native PC import path.
use crate::{
    cards::{self, VariantFace},
    foil,
    texture_io::{self, MATERIALS},
    AtelierContext,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};

pub fn workshop_payload(
    ctx: &AtelierContext,
    item: &mut Value,
    index: usize,
) -> Result<Option<Vec<u8>>> {
    match item["kind"].as_str() {
        Some("field") => {}
        Some("portable-bundle")
            if item["name"]
                .as_str()
                .is_some_and(|n| n.starts_with(MATERIALS)) => {}
        _ => return Ok(None),
    }
    let owner = item["owner"]
        .as_str()
        .context("卡牌编号缺失")?
        .parse::<i64>()?;
    let card = ctx
        .cards
        .iter()
        .find(|c| c.id == owner)
        .context("卡牌已变化")?;
    let faces = cards::variant_faces(ctx, card);
    append(ctx, item, index, &faces)
}

fn append(
    ctx: &AtelierContext,
    item: &mut Value,
    index: usize,
    faces: &[VariantFace],
) -> Result<Option<Vec<u8>>> {
    if item["kind"] == "field" {
        let group = match item.get("group") {
            None | Some(Value::Null) => 0,
            Some(v) => u32::try_from(v.as_u64().context("取景分组无效")?)?,
        };
        let face = faces
            .iter()
            .find(|f| f.state == 0 && f.variant == group)
            .context("缺少对应的卡面取景资源")?;
        item["art"] = json!(face.art);
        return Ok(None);
    }

    let name = item["name"].as_str().context("卡牌材质名称缺失")?;
    // Premium IDs may come from CardStyleResource rather than the usual +10.
    if let Some(face) = faces
        .iter()
        .find(|f| cards::foil_name(ctx, &f.art).as_deref() == Some(name))
    {
        let donors = faces.iter().map(|f| f.art.clone()).collect::<Vec<_>>();
        // An unrecognised effect remains PC-only. Never publish its embedded
        // texture as a replacement for the actual face.
        if let Ok(Some(mode)) = foil::installed_portable_mode(ctx, &face.art, &donors) {
            item["art"] = json!(face.art);
            item["mode"] = Value::String(mode);
        }
        return Ok(None);
    }
    let art = name
        .strip_prefix(MATERIALS)
        .and_then(|s| s.strip_suffix("_M"));
    if item["image"].as_str().is_some_and(|path| !path.is_empty())
        || !faces.iter().any(|f| Some(f.art.as_str()) == art)
    {
        return Ok(None);
    }
    let png = atelier_tex::write_png(&texture_io::current_rgba(ctx, name)?)?;
    item["image"] = json!(format!("images/{index}.png"));
    Ok(Some(png))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(art: &str, variant: u32, state: u8) -> VariantFace {
        VariantFace {
            label: String::new(),
            art: art.to_owned(),
            variant,
            state,
            resource: None,
        }
    }

    #[test]
    fn fields_follow_pre_evolution_art_not_slot_order() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ctx = AtelierContext::open(temp.path().into(), vec![])?;
        let faces = [
            face("101", 0, 1),
            face("100", 0, 0),
            face("103", 1, 1),
            face("102", 1, 0),
        ];
        let mut base = json!({"kind":"field"});
        let mut variant = json!({"kind":"field","group":1});
        assert!(append(&ctx, &mut base, 0, &faces)?.is_none());
        assert!(append(&ctx, &mut variant, 1, &faces)?.is_none());
        assert_eq!(base["art"], "100");
        assert_eq!(variant["art"], "102");
        variant["group"] = json!(4294967296u64);
        assert!(append(&ctx, &mut variant, 1, &faces).is_err());
        Ok(())
    }

    #[test]
    fn foil_without_recipe_and_unrelated_material_never_become_images() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut ctx = AtelierContext::open(temp.path().into(), vec![])?;
        ctx.premium_art.insert("100".into(), "987".into());
        let faces = [face("100", 0, 0), face("102", 1, 0)];
        for id in ["987", "112", "405"] {
            let mut item = json!({"kind":"portable-bundle","name":format!("{MATERIALS}{id}_M")});
            let before = item.clone();
            assert!(append(&ctx, &mut item, 2, &faces)?.is_none());
            assert_eq!(item, before);
        }
        for id in ["100", "102"] {
            let mut item = json!({"kind":"portable-bundle","name":format!("{MATERIALS}{id}_M")});
            // The two face materials are the only ones that attempt a texture read.
            assert!(append(&ctx, &mut item, 2, &faces).is_err());
            assert!(item.get("image").is_none());
            item["image"] = json!("images/2.png");
            assert!(append(&ctx, &mut item, 2, &faces)?.is_none());
        }
        Ok(())
    }
}
