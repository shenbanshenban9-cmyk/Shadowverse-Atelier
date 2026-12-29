//! Read-only card references for the local WebView. No bundle bytes or game
//! paths belong in the catalogue sent to other workshop users.
use anyhow::{ensure, Context, Result};
use atelier_audio::pck::MediaKey;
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

pub(crate) fn faith_asset(ctx: &AtelierContext, i: usize, art: &str) -> Option<String> {
    if !numeric_art(art) {
        return None;
    }
    cards::visual_slots(ctx, ctx.cards.get(i)?)
        .ok()?
        .into_iter()
        .find(|slot| slot.kind == SlotKind::Faith && slot.art == art)
        .map(|slot| slot.asset)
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

// The first group is also the key used for the stable local playback order.
// A single PCK can belong to multiple styles without duplicating its clips.
fn bank_groups(banks: BTreeMap<u32, String>) -> BTreeMap<String, Vec<u32>> {
    let mut result = BTreeMap::<String, Vec<u32>>::new();
    for (group, name) in banks {
        result.entry(name).or_default().push(group);
    }
    result
}

// Older submissions carry only a media number (and a bank number on PC).
// Look up the card's actual bindings locally, never a path supplied by a post.
fn voice_index(ctx: &AtelierContext, card: &CardEntry) -> Vec<Value> {
    let mut result = Vec::new();
    let mut remaining = 8192;
    for (name, groups) in bank_groups(cards::voice_banks(ctx, card)) {
        let Some(asset) = ctx.assets.get(&name) else {
            return Vec::new();
        };
        if !fs::metadata(&asset.path).is_ok_and(|m| m.is_file() && m.len() <= 192 * 1024 * 1024) {
            return Vec::new();
        }
        let Ok(data) = fs::read(&asset.path) else {
            return Vec::new();
        };
        let Ok(keys) = atelier_audio::pck::media_keys(&data) else {
            return Vec::new();
        };
        if keys.len() > remaining {
            return Vec::new();
        }
        remaining -= keys.len();
        let keys = keys
            .into_iter()
            .map(|key| [key.bank, key.media.unwrap_or(key.bank)])
            .collect::<Vec<_>>();
        result.push(json!({"groups":groups, "keys":keys}));
    }
    result
}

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
        if !ctx.assets.contains_key(&name) {
            continue;
        }
        for (key, (_, clip)) in
            atelier_core::packs::voice_inventory::changes(ctx, &card.id.to_string(), &name)?
        {
            result.insert((group, key), clip);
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
            (SlotKind::Faith, _, _) => "faith",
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
            "hasBaseline":!light && texture_io::card_baseline(ctx,&slot.asset)}),
        );
    }
    if light {
        return Ok(json!({"cardId":id,"index":index,"visuals":visuals}));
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
        add_fields(
            ctx,
            card,
            &cards::variant_faces(ctx, card),
            local,
            &mut result,
        )
    }
    if local {
        if let Ok(clips) = changed_voices(ctx, card) {
            let groups = bank_groups(cards::voice_banks(ctx, card));
            result["voices"]=json!(clips.keys().enumerate().map(|(index,(group,key))|json!({
                "variant":group,
                "groups":groups.values().find(|ids|ids.first()==Some(group)),
                "index":index, "media":key.media.unwrap_or(key.bank).to_string(),"bank":key.bank.to_string()
            })).collect::<Vec<_>>());
        }
    } else if params["voiceIndex"] == true {
        result["voiceIndex"] = json!(voice_index(ctx, card));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atelier_master::index::Asset;
    use std::fs;

    #[test]
    fn voice_editions_keep_shared_banks_and_numbering_gaps() {
        let groups = bank_groups(BTreeMap::from([
            (0, "common".to_owned()),
            (2, "own".to_owned()),
            (3, "common".to_owned()),
        ]));
        assert_eq!(groups["own"], [2]);
        assert_eq!(groups["common"], [0, 3]);
    }

    #[test]
    #[ignore = "requires a local game reader and a silent test clip"]
    fn independent_voice_workshop_fixture() -> Result<()> {
        use atelier_core::packs;
        let key = fs::read(std::env::var("ATELIER_FOIL_KEY")?)?;
        let game = std::path::PathBuf::from(std::env::var("ATELIER_SNOW_GAME")?);
        let out = std::path::PathBuf::from(std::env::var("ATELIER_TEST_FIXTURES")?);
        let clip = fs::read(out.join("silence.wav"))?;
        let temp = tempfile::tempdir_in(&out)?;
        let root = temp.path();
        fs::create_dir_all(root.join("data"))?;
        let mut ctx = AtelierContext::open(root.join("data"), key)?.reader(&game)?;
        let mut found = Vec::new();
        for (i, card) in ctx.cards.iter().enumerate() {
            let banks = cards::voice_banks(&ctx, card);
            if banks.len() < 2 {
                continue;
            }
            let index = voice_index(&ctx, card);
            for (path, groups) in bank_groups(banks) {
                if groups.len() != 1 || groups[0] == 0 || !path.contains("/dx_") || index.len() < 2
                {
                    continue;
                }
                let Some(asset) = ctx.assets.get(&path) else {
                    continue;
                };
                let Some(key) = atelier_audio::pck::media_keys(&fs::read(&asset.path)?)?
                    .into_iter()
                    .find(|k| {
                        index
                            .iter()
                            .flat_map(|s| s["keys"].as_array().unwrap())
                            .filter(|p| p[1] == k.media.unwrap_or(k.bank))
                            .count()
                            == 1
                    })
                else {
                    continue;
                };
                found.push((i, groups[0], path, key));
                break;
            }
            if found.len() >= 8 {
                break;
            }
        }
        let (i, group, name, key) = found
            .into_iter()
            .next()
            .context("no downloaded independent voice bank")?;
        let id = ctx.cards[i].id;
        let owner = id.to_string();
        // All writes go to a private PCK and temporary save paths.
        ctx.settings.path = root.join("backups");
        ctx.persistent = Some(root.to_owned());
        let target = ctx.assets.get_mut(&name).unwrap();
        let private = root.join(target.path.file_name().unwrap());
        fs::copy(&target.path, &private)?;
        target.path = private;
        let remote = card_display(&ctx, &json!({"cardId":owner,"voiceIndex":true}))?;
        let mut req = cards::CardApplyRequest::default();
        req.style_voices
            .insert(group, BTreeMap::from([(key, clip.clone())]));
        let report = cards::apply_card_edits(&mut ctx, id, req)?;
        ensure!(report.assets == [name.clone()]);
        let local = card_display(&ctx, &json!({"cardId":owner,"local":true}))?;
        ensure!(
            local["voices"].as_array().unwrap().len() == 1
                && local["voices"][0]["variant"] == group
        );
        ensure!(local_voice(&ctx, &json!({"cardId":owner}), 0)? == clip);
        let keys = BTreeSet::from([owner.clone()]);
        let full = root.join("full.zip");
        packs::transfer_selection(
            &mut ctx,
            packs::PackScope {
                cards: true,
                ..Default::default()
            },
            &keys,
            Some(&full),
        )?;
        super::super::selected_zip(&full, &out.join("pc.zip"), &keys, Some(&ctx))?;
        fs::write(
            out.join("displays.json"),
            serde_json::to_vec(&json!({
                "local":local,"remote":remote,"group":group,"owner":owner
            }))?,
        )?;
        println!("PASS single alternate voice, card {id}, group {group}");
        Ok(())
    }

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
    fn voice_edit_export_preserves_all_slots_when_backups_disappear() -> Result<()> {
        use atelier_core::packs::{self, voice_inventory};
        use std::collections::BTreeSet;
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let mut ctx = AtelierContext::open(root.join("app"), vec![])?;
        ctx.persistent = Some(root.to_owned());
        ctx.settings.path = root.join("saved");
        fs::create_dir_all(&ctx.data_dir)?;
        fs::create_dir_all(&ctx.cache_dir)?;
        let master_path = root.join("master");
        fs::write(&master_path, b"unchanged")?;
        ctx.assets.insert(
            atelier_core::context::MASTER.into(),
            Asset {
                path: master_path,
                seed: 0,
            },
        );
        let mut keys = BTreeSet::new();
        for id in [90001120_i64, 90001130, 90001140] {
            let owner = id.to_string();
            keys.insert(owner.clone());
            ctx.cards.push(CardEntry {
                id,
                printing_id: None,
                pack: String::new(),
                pack_id: 1,
                name: "新卡名".into(),
                typ: 1,
                job: 4,
                cost: 2,
                rar: 4,
                art: format!("{id}0"),
                evo: format!("{id}1"),
                voice: format!("dx_{id}"),
                links: vec![],
                actions: Default::default(),
                catalog_stats: [Value::Null, json!(3), json!(5), Value::Null],
                catalog_rules: String::new(),
                catalog_ids: vec![],
                catalog_packs: vec![],
                catalog_names: vec![],
                catalog_hidden: false,
            });
            let path = root.join(format!("bank-{id}"));
            let name = format!("sound/Windows/d/Japanese(JP)/dx_{id}.pck");
            let mut bytes = vec![0u8; 28];
            bytes[..4].copy_from_slice(b"AKPK");
            bytes[16..20].copy_from_slice(&124u32.to_le_bytes());
            bytes.extend(6u32.to_le_bytes());
            for i in 0..6u32 {
                for x in [i + 1, 1, 13, 152 + i * 13, 0] {
                    bytes.extend(x.to_le_bytes());
                }
            }
            for i in 0..6u8 {
                bytes.extend(b"RIFF\x05\0\0\0WAVE");
                bytes.push(i);
            }
            fs::write(&path, &bytes)?;
            ctx.assets.insert(
                name.clone(),
                Asset {
                    path: path.clone(),
                    seed: 0,
                },
            );
            let mut request = cards::CardApplyRequest::default();
            for (key, mut data) in atelier_audio::pck::media_slots(&bytes)?.into_iter().take(5) {
                data[12] += 10;
                request.voices.insert(key, data);
            }
            cards::apply_card_edits(&mut ctx, id, request)?;
            assert_eq!(changed_voices(&ctx, ctx.cards.last().unwrap())?.len(), 5);
            let index = voice_index(&ctx, ctx.cards.last().unwrap());
            assert_eq!(index[0]["groups"], json!([0]));
            assert_eq!(index[0]["keys"][0], json!([1, 1]));
            assert_eq!(index[0]["keys"][5], json!([6, 6]));
            assert!(voice_inventory::changes(&ctx, "11111111", &name)?.is_empty());
            let backup = ctx
                .settings
                .path
                .join(&owner)
                .join(path.file_name().unwrap());
            assert!(backup.is_file());
            if id != 90001120 {
                fs::remove_file(backup)?;
            }
            assert_eq!(voice_inventory::expected(&ctx, &owner)?.len(), 5);
        }
        let scope = packs::PackScope {
            cards: true,
            ..Default::default()
        };
        let full = root.join("export.zip");
        packs::transfer_selection(&mut ctx, scope, &keys, Some(&full))?;
        let output = root.join("selected.zip");
        super::super::selected_zip(&full, &output, &keys, Some(&ctx))?;
        let mut archive = zip::ZipArchive::new(fs::File::open(&output)?)?;
        let rows: Vec<Value> = serde_json::from_reader(archive.by_name("manifest")?)?;
        assert_eq!(rows.len(), 15);
        if let Some(dest) = std::env::var_os("ATELIER_TEST_AUDIO_OUT") {
            fs::copy(&output, dest)?;
        }
        // A pre-receipt install still has the owner's actual backup. A stale watch
        // alone must block an upload rather than silently dropping the clips.
        for entry in fs::read_dir(&ctx.data_dir)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("voice-90001120-")
            {
                fs::remove_file(entry.path())?;
            }
        }
        assert_eq!(voice_inventory::expected(&ctx, "90001120")?.len(), 5);
        fs::remove_file(ctx.settings.path.join("90001120").join("bank-90001120"))?;
        assert!(voice_inventory::expected(&ctx, "90001120").is_err());
        fs::write(root.join("bank-90001140"), b"replaced")?;
        assert!(voice_inventory::expected(&ctx, "90001140").is_err());
        Ok(())
    }

    #[test]
    #[ignore = "read-only game tree and private three-card fixture required"]
    fn check_originals_and_roundtrip() -> Result<()> {
        use atelier_core::packs;
        use std::path::PathBuf;
        let dir = PathBuf::from(std::env::var_os("ATELIER_TEST_FIXTURES").context("fixture")?);
        let game = PathBuf::from(std::env::var_os("ATELIER_SNOW_GAME").context("game")?);
        let temp = tempfile::tempdir_in(&dir)?;
        let mut ctx = AtelierContext::open(
            temp.path().join("app"),
            fs::read(std::env::var("ATELIER_FOIL_KEY")?)?,
        )?
        .reader(&game)?;
        ctx.settings.path = temp.path().join("saved");
        let owners = ["90001120", "90001130", "90001140"];
        let mut zip = zip::ZipArchive::new(fs::File::open(dir.join("publish-0.zip"))?)?;
        let manifest: Vec<Value> = serde_json::from_reader(zip.by_name("manifest")?)?;
        for owner in owners {
            let data = card_display(&ctx, &json!({"cardId":owner}))?;
            let visuals = data["visuals"].as_array().context("no visuals")?;
            for (idx, row) in manifest
                .iter()
                .enumerate()
                .filter(|(_, r)| r["owner"] == owner && r["kind"] == "resource")
            {
                let name = row["name"].as_str().unwrap();
                let path = ctx.assets[name].path.clone();
                let file = path.file_name().unwrap();
                let base = texture_io::card_baseline(&ctx, name);
                ensure!(base, "original missing {name}");
                if name.contains("/Textures/") {
                    let art = name.split('/').next_back().unwrap();
                    ensure!(
                        visuals
                            .iter()
                            .any(|v| v["art"] == art && v["hasBaseline"] == true),
                        "art mismatch {art} {visuals:?}"
                    );
                    let id = owner.parse::<i64>()?;
                    let before = cards::card_comparison_png(&ctx, id, art, true, true)?;
                    let backup = ctx.settings.path.join(owner).join(file);
                    fs::create_dir_all(backup.parent().unwrap())?;
                    let private = temp.path().join(file);
                    std::io::copy(
                        &mut zip.by_name(&idx.to_string())?,
                        &mut fs::File::create(&private)?,
                    )?;
                    ctx.assets.get_mut(name).unwrap().path = private.clone();
                    assert!(!texture_io::card_baseline(&ctx, name));
                    fs::copy(&path, &backup)?;
                    assert!(texture_io::card_baseline(&ctx, name));
                    assert_eq!(
                        before,
                        cards::card_comparison_png(&ctx, id, art, true, true)?
                    );
                    assert_ne!(
                        before,
                        cards::card_comparison_png(&ctx, id, art, true, false)?
                    );
                    ctx.assets.get_mut(name).unwrap().path = path;
                }
            }
        }
        // The offline PC fixture banks use 1..5. Bind those ordinals to actual local
        // media IDs in a scratch copy, without exporting any original voice bytes.
        for n in [0, 5, 15] {
            let mut source =
                zip::ZipArchive::new(fs::File::open(dir.join(format!("android-{n}.zip")))?)?;
            let local = temp.path().join("mapped.zip");
            let mut mapped = zip::ZipWriter::new(fs::File::create(&local)?);
            for i in 0..source.len() {
                let mut entry = source.by_index(i)?;
                if entry.name() != "atelier-android.json" {
                    mapped.raw_copy_file(entry)?;
                    continue;
                }
                let mut config: Value = serde_json::from_reader(&mut entry)?;
                for row in config["resources"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .filter(|r| r["kind"] == "voice")
                {
                    let name = row["name"]
                        .as_str()
                        .unwrap()
                        .replace("sound/Android/", "sound/Windows/");
                    let bank = atelier_audio::pck::media_slots(&fs::read(
                        &ctx.assets.get(&name).context("missing target bank")?.path,
                    )?)?;
                    let ordinal = row["media"].as_str().unwrap().parse::<usize>()?;
                    let key = bank
                        .keys()
                        .nth(ordinal - 1)
                        .context("target has fewer than five slots")?;
                    row["media"] = json!(key.media.unwrap_or(key.bank).to_string());
                }
                mapped.start_file(entry.name(), zip::write::SimpleFileOptions::default())?;
                serde_json::to_writer(&mut mapped, &config)?;
            }
            drop(mapped.finish()?);
            let mut out = fs::File::create(temp.path().join("output.zip"))?;
            packs::convert_workshop_cards(&ctx, &local, &mut out, &owners, "android", "cn")
                .with_context(|| format!("convert {n}"))?;
        }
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
        for (id, typ, art) in [(99999999, 7, "999999990"), (99999998, 6, "999999980")] {
            let mut icon = ctx.cards[0].clone();
            icon.id = id;
            icon.typ = typ;
            icon.art = art.into();
            icon.links.clear();
            ctx.cards.push(icon);
        }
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
            "Card/IconCrest/CRT_999999980",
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
                "faith"
            ]
        );
        assert_eq!(pics[1]["original"], "image?i=0&s=3");
        assert_eq!(
            pics[2]["current"],
            "card-hover-image?i=0&art=102441101&large=1"
        );
        assert_eq!(pics[3]["current"], "current?i=0&s=5");
        assert_ne!(pics[4]["art"], pics[5]["art"]);
        assert!(faith_asset(&ctx, 0, "999999990").is_some());
        assert!(faith_asset(&ctx, 0, "000000000").is_none());
        assert!(faith_asset(&ctx, 0, "../999999990").is_none());
        assert!(faith_asset(&ctx, 0, "999999980").is_none());
        // Profile emblems must not create extra editing slots.
        for key in [
            "Card/IconCrest/CRT_102441100",
            "UI/Emblem/utx_tex_em_102441100",
            "Card/Header/log_102441102",
            "Card/Header/log_102441103",
            "Assets/_Wizard2Resources/Card/Textures/102441102",
            "Assets/_Wizard2Resources/Card/Textures/102441103",
            "Card/IconCrest/CRT_102441102",
            "UI/Emblem/utx_tex_em_102441102",
            "UI/Emblem/utx_tex_em_102441103",
        ] {
            let asset = Asset {
                path: sample.clone(),
                seed: 0,
            };
            ctx.assets.insert(key.into(), asset);
        }
        ctx.cards[0].links.clear();
        let none = card_display(&ctx, &params)?;
        assert!(none["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["kind"] != "emblem" && v["kind"] != "faith"));
        ctx.cards[2].art = "102441100".into();
        let paired = card_display(&ctx, &params)?;
        let icons = paired["visuals"].as_array().unwrap();
        for (art, variant, kinds) in [
            ("102441100", 0, vec!["emblem"]),
            ("102441102", 1, vec!["emblem"]),
            ("102441103", 1, vec![]),
        ] {
            let found: Vec<_> = icons
                .iter()
                .filter(|v| {
                    v["art"] == art
                        && v["variant"] == variant
                        && matches!(v["kind"].as_str(), Some("emblem" | "faith"))
                })
                .map(|v| v["kind"].as_str().unwrap())
                .collect();
            assert_eq!(found, kinds);
        }
        ctx.cards[2].typ = 7;
        assert_eq!(
            faith_asset(&ctx, 0, "102441102").as_deref(),
            Some("Card/IconCrest/CRT_102441102")
        );
        ctx.assets
            .remove("Assets/_Wizard2Resources/Card/Textures/102441102");
        ctx.assets
            .remove("Assets/_Wizard2Resources/Card/Textures/102441103");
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
