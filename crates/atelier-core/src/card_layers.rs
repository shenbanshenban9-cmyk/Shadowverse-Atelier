//! Both layers must exist. Only high materials that actually depend on a layer own low copies.
use crate::{
    texture_io::{self, leaf, MATERIALS, TEXTURES},
    AtelierContext, Result,
};
use atelier_master::index::Asset;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

type Assets = BTreeMap<String, Asset>;
type Deps = BTreeMap<String, Vec<String>>;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LayerRole {
    Back,
    Front,
}

pub fn layers(assets: &Assets, art: &str) -> Vec<(LayerRole, String)> {
    let pair = vec![
        (LayerRole::Back, format!("{TEXTURES}{art}_back")),
        (LayerRole::Front, format!("{TEXTURES}{art}_front")),
    ];
    if pair.iter().all(|(_, n)| assets.contains_key(n)) {
        pair
    } else {
        vec![]
    }
}
pub fn low_materials(assets: &Assets, deps: &Deps, layer: &str) -> Vec<String> {
    if !layer.starts_with(TEXTURES) || !(layer.ends_with("_front") || layer.ends_with("_back")) {
        return vec![];
    }
    deps.iter()
        .filter(|(material, inputs)| {
            material.starts_with(MATERIALS) && inputs.iter().any(|s| s == layer)
        })
        .map(|(m, _)| format!("Card/MaterialsLow/{}", leaf(m)))
        .filter(|n| assets.contains_key(n))
        .collect()
}
pub fn allowed_layer_resources(assets: &Assets, deps: &Deps, art: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for (_, name) in layers(assets, art) {
        names.extend(low_materials(assets, deps, &name));
        names.insert(name);
    }
    names
}
pub fn encode_low_layer(
    ctx: &AtelierContext,
    low_name: &str,
    original_encrypted: &[u8],
    png_bytes: &[u8],
    texture_name: &str,
) -> Result<Vec<u8>> {
    texture_io::encode_low(ctx, low_name, original_encrypted, png_bytes, texture_name)
}

#[test]
fn paired_layers_follow_actual_material_edges() {
    let mut assets = Assets::new();
    let asset = || Asset {
        path: "stub".into(),
        seed: 1,
    };
    let back = format!("{TEXTURES}100_back");
    let front = format!("{TEXTURES}100_front");
    let low = "Card/MaterialsLow/991_M".to_string();
    assets.insert(front.clone(), asset());
    assert!(layers(&assets, "100").is_empty());
    assets.insert(back.clone(), asset());
    assets.insert(low.clone(), asset());
    let deps = Deps::from([("Card/Materials/991_M".into(), vec![back.clone()])]);
    assert!(low_materials(&assets, &deps, &front).is_empty());
    assert_eq!(
        allowed_layer_resources(&assets, &deps, "100"),
        HashSet::from([front, back, low])
    );
}
