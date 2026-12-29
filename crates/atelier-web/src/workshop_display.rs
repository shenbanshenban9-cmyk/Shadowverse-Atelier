//! Read-only card references for the local WebView. No bundle bytes or game
//! paths belong in the catalogue sent to other workshop users.
use anyhow::{ensure, Context, Result};
use atelier_audio::pck::{self, MediaKey};
use atelier_core::{
    cards::{self, SlotKind},
    foil,
    master_edits::{self, EditKind},
    texture_io, AtelierContext,
};
use atelier_master::{
    battle_field, catalog::CardEntry, master_memory::MasterMemory, schema::CardMaster,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

fn downloaded(ctx: &AtelierContext, key: &str) -> bool {
    ctx.assets.get(key).is_some_and(|a| a.path.is_file())
}

fn numeric_art(art: &str) -> bool {
    !art.is_empty() && art.bytes().all(|b| b.is_ascii_digit())
}

fn faith_key(art: &str) -> String {
    format!("UI/Emblem/utx_tex_em_{art}")
}

// A client can request the image separately from display. Recheck that the
// indexed card actually references it before looking up the fixed asset key.
pub(crate) fn faith_asset(ctx: &AtelierContext, i: usize, art: &str) -> Option<String> {
    let card = ctx.cards.get(i)?;
    if !numeric_art(art)
        || !(card.art == art
            || card.links.iter().any(|(_, a)| a == art)
            || cards::variant_faces(ctx, card)
                .iter()
                .any(|f| f.state == 0 && f.art == art))
    {
        return None;
    }
    let key = faith_key(art);
    downloaded(ctx, &key).then_some(key)
}

fn frame(ctx: &AtelierContext, card: &CardEntry, index: usize) -> Option<String> {
    let kind = match card.typ {
        1 => "follower",
        2 | 3 => "amulet",
        4 => "spell",
        _ => return None,
    };
    let style = match card.rar {
        1 => "bronze",
        2 => "silver",
        3 => "gold",
        4 => "legend",
        _ => return None,
    };
    downloaded(ctx, &format!("UI/Card2D/frame2d_{kind}_{style}"))
        .then(|| format!("card-frame?i={index}&style={style}"))
}

fn tracked_name(ctx: &AtelierContext, card: &CardEntry, id: &str) -> Option<String> {
    // Avoid parsing either full master here. Older installs may lack an edit
    // record, in which case the caller may have originalName in its catalogue.
    let state = master_edits::read_state(ctx).ok()?;
    if state.server != ctx.server
        || state.master != ctx.master_path().ok()?.file_name()?.to_str()?
    {
        return None;
    }
    let record = state.entries.values().find(|e| {
        e.kind == EditKind::CardName
            && e.owner == id
            && e.after.as_str() == Some(card.name.as_str())
    })?;
    record
        .before
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn find_card<'a>(ctx: &'a AtelierContext, params: &Value) -> Result<(usize, &'a CardEntry)> {
    let id = params["cardId"].as_str().context("缺少卡牌编号")?;
    ensure!(
        id.len() == 8 && !id.starts_with('0') && numeric_art(id),
        "卡牌编号无效"
    );
    let number = id.parse::<i64>()?;
    ctx.cards
        .iter()
        .enumerate()
        .find(|(_, card)| card.id == number)
        .context("当前游戏未找到这张卡牌")
}

// The same two PCK files and stable MediaKey order as the actual exporter.
fn changed_voices(
    ctx: &AtelierContext,
    card: &CardEntry,
) -> Result<BTreeMap<(u32, MediaKey), Vec<u8>>> {
    let mut seen = BTreeSet::new();
    let mut result = BTreeMap::new();
    for (group, name) in cards::voice_banks(ctx, card) {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(asset) = ctx.assets.get(&name) else {
            continue;
        };
        let original = texture_io::original_path(ctx, &name)?;
        if asset.path == original {
            continue;
        }
        let old = pck::media_slots(&fs::read(original)?)?;
        for (key, clip) in pck::media_slots(&fs::read(&asset.path)?)? {
            if old.get(&key).is_some_and(|before| before != &clip) {
                result.insert((group, key), clip);
            }
        }
    }
    Ok(result)
}

pub(super) fn local_voice(ctx: &AtelierContext, params: &Value, index: usize) -> Result<Vec<u8>> {
    let (_, card) = find_card(ctx, params)?;
    changed_voices(ctx, card)?
        .into_values()
        .nth(index)
        .context("语音已变化，请重新打开投稿预览")
}

fn modified(ctx: &AtelierContext, name: &str) -> bool {
    let Some(asset) = ctx.assets.get(name) else {
        return false;
    };
    let Ok(original) = texture_io::original_path(ctx, name) else {
        return false;
    };
    if original == asset.path {
        return false;
    }
    matches!((fs::read(original),fs::read(&asset.path)),(Ok(a),Ok(b)) if a!=b)
}

pub(super) fn local_foil(ctx: &AtelierContext, params: &Value) -> Result<Value> {
    let (_, card) = find_card(ctx, params)?;
    let arts: Vec<_> = cards::variant_faces(ctx, card)
        .into_iter()
        .map(|f| f.art)
        .collect();
    let mut seen = BTreeSet::new();
    let mut effects = Vec::new();
    for art in &arts {
        let Some(name) = cards::foil_name(ctx, art) else {
            continue;
        };
        // An unmodified material can match itself as a numeric donor. Check
        // the backup first, then use the exact same resolver as publication.
        if !seen.insert(name.clone()) || !modified(ctx, &name) {
            continue;
        }
        if let Ok(Some(mode)) = foil::installed_portable_mode(ctx, art, &arts) {
            effects.push(json!({"art":art, "mode":mode}));
        }
    }
    Ok(json!({"cardId":card.id.to_string(), "effects":effects}))
}

// Decode each master only once for all the art groups. Card IDs and resource
// IDs are not interchangeable, especially for styles with their own resource.
fn read_fields(
    path: &Path,
    id: i64,
    faces: &[cards::VariantFace],
) -> Result<BTreeMap<u32, battle_field::Coordinates>> {
    let raw = fs::read(path)?;
    let master = MasterMemory::parse(&raw)?;
    let base = CardMaster::read(&master)?
        .into_iter()
        .find(|c| c.id == id)
        .map(|c| c.resource);
    let fields = battle_field::resource_fields(&master)?;
    Ok(faces
        .iter()
        .filter(|f| f.state == 0)
        .filter_map(|f| {
            let rid = if f.variant == 0 {
                base
            } else {
                f.resource.or_else(|| f.art.parse().ok())
            }?;
            Some((f.variant, *fields.get(&rid)?))
        })
        .collect())
}

fn add_fields(
    ctx: &AtelierContext,
    card: &CardEntry,
    faces: &[cards::VariantFace],
    local: bool,
    result: &mut Value,
) {
    let rarity = match card.rar {
        1 => "bronze",
        2 => "silver",
        3 => "gold",
        4 => "legend",
        _ => return,
    };
    result["fieldFrames"] = json!(["", "evol_", "super_evol_"].map(|s| {
        let name = format!("frame2d_field_follower_{s}{rarity}.png");
        json!({"frame":format!("fieldpic?file={name}"),"mask":format!("fieldpic?file=mask_{name}")})
    }));
    let original = texture_io::original_path(ctx, atelier_core::context::MASTER).ok();
    let defaults = original
        .as_deref()
        .and_then(|p| read_fields(p, card.id, faces).ok())
        .unwrap_or_default();
    let current = ctx.master_path().ok();
    let active = if local && current != original.as_deref() {
        current
            .and_then(|p| read_fields(p, card.id, faces).ok())
            .unwrap_or_default()
    } else {
        defaults.clone()
    };
    let views = faces
        .iter()
        .filter(|f| f.state == 0)
        .map(|f| {
            let after = faces
                .iter()
                .find(|a| a.state == 1 && a.variant == f.variant)
                .map(|a| a.art.as_str());
            json!({"group":f.variant,"art":f.art,"before":f.art,"after":after,
               "defaults":defaults.get(&f.variant),"values":active.get(&f.variant)})
        })
        .collect::<Vec<_>>();
    result["fieldViews"] = json!(views);
}

pub(super) fn card_display(ctx: &AtelierContext, params: &Value) -> Result<Value> {
    let (index, card) = find_card(ctx, params)?;
    let id = params["cardId"].as_str().unwrap();
    let light = params["light"] == true;
    let local = !light && params["local"] == true;
    let mut visuals = Vec::new();
    // Keep original indices even when the list contains extra layers or styles.
    for (j, slot) in cards::visual_slots(ctx, card)?.iter().enumerate() {
        let kind = match (slot.kind, slot.variant, slot.state) {
            (SlotKind::Face, _, 0) => "before",
            (SlotKind::Face, _, 1) if card.typ == 1 => "after",
            _ if light => continue,
            (SlotKind::Header, _, 0) => "header",
            (SlotKind::Header, _, 1) if card.typ == 1 => "headerAfter",
            (SlotKind::Crest, _, _) => "emblem",
            _ => continue,
        };
        let art = &slot.art;
        let (original, current) = if slot.kind == SlotKind::Face && numeric_art(art) {
            let size = if light { "" } else { "&large=1" };
            let url = format!("card-hover-image?i={index}&art={art}{size}");
            (format!("{url}&original=1"), url)
        } else {
            (
                format!("image?i={index}&s={j}"),
                format!("current?i={index}&s={j}"),
            )
        };
        visuals.push(
            json!({"kind":kind, "art":art, "original":original, "current":current,
            "variant":slot.variant, "modified":local&&modified(ctx,&slot.asset),
            "hasBaseline":ctx.assets.get(&slot.asset).is_some_and(|a|
                texture_io::original_path(ctx,&slot.asset).is_ok_and(|path|path!=a.path))}),
        );
    }
    if light {
        return Ok(json!({"cardId":id,"index":index,"visuals":visuals}));
    }

    // A CRT_ icon and utx_tex_em_ with the same art are distinct textures.
    // The latter can also exist without the former, so use the links directly.
    let faces = cards::variant_faces(ctx, card);
    let links = card.links.iter().map(|(_, art)| art.as_str()).chain(
        faces
            .iter()
            .filter(|f| f.state == 0)
            .map(|f| f.art.as_str()),
    );
    let mut seen = BTreeSet::new();
    for art in links {
        if !numeric_art(art) || !seen.insert(art) || !downloaded(ctx, &faith_key(art)) {
            continue;
        }
        let url = format!("workshop-faith?i={index}&art={art}");
        visuals.push(json!({
            "kind":"faith","art":art,"current":url,"original":format!("{url}&original=1"),
            "modified":local&&modified(ctx,&faith_key(art))
        }));
    }
    let mut result = json!({
        "cardId":id,"index":index,"name":card.name,"typ":card.typ,"rar":card.rar,"cost":card.cost,
        "attack":card.catalog_stats[1],"health":card.catalog_stats[2],
        "frame":frame(ctx,card,index),"visuals":visuals
    });
    if let Some(name) = tracked_name(ctx, card, id) {
        result["originalName"] = json!(name);
    }
    if card.typ == 1 {
        add_fields(ctx, card, &faces, local, &mut result)
    }
    if local {
        if let Ok(clips) = changed_voices(ctx, card) {
            result["voices"]=json!(clips.keys().enumerate().map(|(index,(group,key))|json!({
                "variant":group,
                "index":index, "media":key.media.unwrap_or(key.bank).to_string(),"bank":key.bank.to_string()
            })).collect::<Vec<_>>());
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atelier_master::index::Asset;
    use std::fs;

    #[test]
    #[ignore = "needs ATELIER_FOIL_GAME and ATELIER_FOIL_KEY, reads game resources only"]
    fn local_foil_compares_the_actual_material_with_its_backup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let game = std::path::PathBuf::from(std::env::var("ATELIER_FOIL_GAME")?);
        let key = fs::read(std::env::var("ATELIER_FOIL_KEY")?)?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), key)?.reader(&game)?;
        let art = "110641200";
        let params = json!({"cardId":"11064120"});
        let name = cards::foil_name(&ctx, art).unwrap();
        let original = &ctx.assets[&name].path;
        let backup = ctx.backup_roots()[0].join("11064120");
        fs::create_dir_all(&backup)?;
        let filename = original.file_name().unwrap();
        fs::copy(original, backup.join(filename))?;
        let private = tmp.path().join(filename);
        fs::copy(original, &private)?;
        ctx.assets.get_mut(&name).unwrap().path = private.clone();
        assert_eq!(local_foil(&ctx, &params)?["effects"], json!([]));
        let tex = foil::custom::library(&ctx)
            .into_iter()
            .find(|s| !s.contains("distortion"))
            .context("缺少闪卡素材")?;
        let mask = json!({"kind":1,"x":0.5,"y":0.5,"w":0.8,"h":0.6,"feather":0.5});
        let mode = format!(
            "custom:{}",
            json!({"v":2,"masks":[mask,mask],"layers":[{
                "tex":tex,"tint":"#ffaa00","alpha":1,"blend":1,"motion":1,"scale":[1,1],
                "offset":[0,0],"u":0,"v":0,"angle":0,"fixed":0,"rotation":0,"spiral":0,
                "flash":false,"speed":1,"min":0,"max":1,"maskSet":3
            }]})
        );
        let action = mode
            .parse::<foil::FoilAction>()
            .map_err(anyhow::Error::msg)?;
        fs::write(&private, foil::build_foil_replacement(&ctx, art, &action)?)?;
        assert_eq!(
            local_foil(&ctx, &params)?,
            json!({"cardId":"11064120","effects":[{"art":art,"mode":mode}]})
        );
        fs::write(
            &private,
            foil::build_foil_replacement(&ctx, art, &foil::FoilAction::Common)?,
        )?;
        assert_eq!(
            local_foil(&ctx, &params)?["effects"],
            json!([{"art":art,"mode":"common"}])
        );
        Ok(())
    }

    #[test]
    fn local_display_respects_layers_evolution_and_linked_icons() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut ctx = AtelierContext::open(root.join("app"), vec![])?;
        ctx.persistent = Some(root.to_owned());
        ctx.cards.push(CardEntry {
            id: 10244110,
            printing_id: None,
            pack: String::new(),
            pack_id: 1,
            name: "新卡名".into(),
            typ: 1,
            job: 4,
            cost: 2,
            rar: 4,
            art: "102441100".into(),
            evo: "102441101".into(),
            voice: "test".into(),
            links: vec![
                (99999999, "999999990".into()),
                (99999998, "999999980".into()),
            ],
            actions: Default::default(),
            catalog_stats: [Value::Null, json!(3), json!(5), Value::Null],
            catalog_rules: String::new(),
            catalog_ids: vec![],
            catalog_packs: vec![],
            catalog_names: vec![],
            catalog_hidden: false,
        });
        let sample = root.join("sample");
        fs::write(&sample, b"no game or audio decoding during display")?;
        for asset in [
            atelier_core::context::MASTER,
            "Assets/_Wizard2Resources/Card/Textures/102441100",
            "Assets/_Wizard2Resources/Card/Textures/102441100_back",
            "Assets/_Wizard2Resources/Card/Textures/102441100_front",
            "Assets/_Wizard2Resources/Card/Textures/102441101",
            "Card/Header/log_102441100",
            "Card/Header/log_102441101",
            "Card/IconCrest/CRT_999999990",
            "UI/Emblem/utx_tex_em_999999990",
            "UI/Emblem/utx_tex_em_999999980",
            "UI/Emblem/utx_tex_em_000000000",
            "UI/Card2D/frame2d_follower_legend",
            "sound/Windows/d/Japanese(JP)/test.pck",
        ] {
            ctx.assets.insert(
                asset.into(),
                Asset {
                    path: sample.clone(),
                    seed: 0,
                },
            );
        }
        let edits = master_edits::directory(&ctx)?;
        fs::create_dir_all(&edits)?;
        fs::write(
            edits.join("state.json"),
            serde_json::to_vec(&json!({
                "schema":1,"server":ctx.server,"master":"sample","entries":{"name":{
                    "kind":"card-name","owner":"10244110","before":"原名","after":"新卡名"
                }}
            }))?,
        )?;
        let params = json!({"cardId":"10244110"});
        let data = card_display(&ctx, &params)?;
        assert_eq!(data["index"], 0);
        assert_eq!(
            card_display(&ctx, &json!({"cardId":"10244110","light":true}))?["index"],
            0
        );
        assert_eq!(
            local_foil(&ctx, &params)?,
            json!({"cardId":"10244110", "effects":[]})
        );
        assert!(local_foil(&ctx, &json!({"cardId":"10244110&x=1"})).is_err());
        assert_eq!(data["originalName"], "原名");
        assert_eq!(data["name"], "新卡名");
        assert_eq!(data["attack"], 3);
        assert_eq!(data["health"], 5);
        assert_eq!(data["frame"], "card-frame?i=0&style=legend");
        let pics = data["visuals"].as_array().unwrap();
        assert_eq!(
            pics.iter()
                .map(|v| v["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "before",
                "header",
                "after",
                "headerAfter",
                "emblem",
                "faith",
                "faith"
            ]
        );
        assert_eq!(pics[1]["original"], "image?i=0&s=3");
        assert_eq!(
            pics[2]["current"],
            "card-hover-image?i=0&art=102441101&large=1"
        );
        assert_eq!(pics[3]["current"], "current?i=0&s=5");
        assert_eq!(pics[4]["art"], pics[5]["art"]);
        assert!(faith_asset(&ctx, 0, "999999990").is_some());
        assert!(faith_asset(&ctx, 0, "000000000").is_none());
        assert!(faith_asset(&ctx, 0, "../999999990").is_none());
        assert!(faith_asset(&ctx, 1, "999999990").is_none());
        ctx.cards[0].name = "另一名称".into();
        ctx.assets.remove("UI/Card2D/frame2d_follower_legend");
        ctx.assets
            .remove("Assets/_Wizard2Resources/Card/Textures/102441100");
        let partial = card_display(&ctx, &params)?;
        assert!(partial.get("originalName").is_none());
        assert!(partial["frame"].is_null());
        assert!(partial["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["kind"] != "before"));
        assert!(card_display(&ctx, &json!({"cardId":"10244110&x=1"})).is_err());
        Ok(())
    }
}
