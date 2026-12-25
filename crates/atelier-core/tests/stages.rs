use atelier_core::stages::{crop_stage_source, discover_stage_ids, StageRecipe};
use atelier_master::index::Asset;
use atelier_tex::{read_png, write_png, RgbaImage};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};

#[test]
fn fractional_lanczos_crop_matches_pillow() {
    let mut src = RgbaImage::new(19, 13);
    for (x, y, p) in src.enumerate_pixels_mut() {
        p.0 = [(x * 13) as u8, (y * 17) as u8, (x * y) as u8, (x + y) as u8];
    }
    let recipe: StageRecipe = serde_json::from_value(serde_json::json!({
        "src":format!("data:image/png;base64,{}",STANDARD.encode(write_png(&src).unwrap())),
        "zoom":1.45,"x":0.13,"y":0.73,"white":23,"neutralPost":true,"compatibilitySize":2048
    }))
    .unwrap();
    let out = read_png(&crop_stage_source(&recipe, 16. / 9.).unwrap()).unwrap();
    assert_eq!(out.dimensions(), (13, 7));
    // desktop_app/battle_stages.py source_crop converted back to RGBA.
    assert_eq!(
        hex::encode(Sha256::digest(out.as_raw())),
        "945b9d9bb1be5bb4d5372fc2730875ca19bb0822a2aad950edf5f5ceec4458fd"
    );
    assert!(recipe.neutral_post);
    assert_eq!(recipe.compatibility_size, 2048);
    for (field, value) in [
        ("zoom", 0.),
        ("zoom", 5.01),
        ("x", -0.01),
        ("y", 1.01),
        ("white", 101.),
        ("white", -1.),
    ] {
        let mut bad = serde_json::to_value(&recipe).unwrap();
        bad[field] = value.into();
        assert!(crop_stage_source(&serde_json::from_value(bad).unwrap(), 1.).is_err());
    }
}

#[test]
fn stage_catalog_is_numeric_and_unique() {
    let assets = ["101", "04", "4", "xxx_1", "108", "05", "5_mask", "+3"]
        .map(|s| {
            (
                format!("UI/BattleStage/utx_pict_stage_{s}"),
                Asset {
                    path: "stub".into(),
                    seed: 0,
                },
            )
        })
        .into();
    assert_eq!(discover_stage_ids(&assets), [4, 5, 101, 108]);
}
