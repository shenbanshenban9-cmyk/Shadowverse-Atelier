use anyhow::Result;
use atelier_core::{context::MASTER, texture_io, AtelierContext};
use atelier_master::{
    master_memory::MasterMemory,
    schema::{BaseCardMaster, CardMaster, CardResourceMaster, CardText, MasterTextLabel},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
};

// Preserve the legacy ordering of related cards, including repeated IDs.
fn insert(table: &mut [Option<i64>], id: i64) -> bool {
    let mask = table.len() - 1;
    let mut perturb = id as usize;
    let mut pos = perturb & mask;
    loop {
        let span = if pos + 9 <= mask { 10 } else { 1 };
        for slot in &mut table[pos..pos + span] {
            if slot.is_none() {
                *slot = Some(id);
                return true;
            }
            if *slot == Some(id) {
                return false;
            }
        }
        perturb >>= 5;
        pos = (pos.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb)) & mask;
    }
}
fn link_order(base: &BaseCardMaster) -> Vec<i64> {
    let mut table = vec![None; 8];
    let mut used = 0;
    for id in base.catalog_links().chain([base.id]) {
        if insert(&mut table, id) {
            used += 1;
        }
        if used * 5 >= (table.len() - 1) * 3 {
            let mut larger = vec![None; (used * 4 + 1).next_power_of_two()];
            for key in table.into_iter().flatten() {
                insert(&mut larger, key);
            }
            table = larger;
        }
    }
    table.into_iter().flatten().collect()
}

pub fn slots(ctx: &AtelierContext, i: usize) -> Result<Vec<u8>> {
    let raw = fs::read(ctx.master_path()?)?;
    let data = MasterMemory::parse(&raw)?;
    let resources: HashMap<_, _> = CardResourceMaster::read(&data)?
        .into_iter()
        .map(|r| (r.id, r.art_name()))
        .collect();
    let mut black = HashSet::new();
    for row in data.table("CardStyleResource")? {
        if row[4].as_i64() == Some(101) {
            if let Some(art) = row[2].as_i64().and_then(|k| resources.get(&k)) {
                black.insert(art);
            }
        }
    }
    let mut result = Vec::new();
    let mut slots = atelier_core::cards::describe_slots(ctx, &ctx.cards[i])?;
    atelier_core::cards::append_style_voices(ctx, &ctx.cards[i], &mut slots);
    let banks = atelier_core::cards::voice_banks(ctx, &ctx.cards[i]);
    for s in slots {
        let mut r = serde_json::to_value(&s)?;
        let audio = r["kind"] == "voice";
        let mut item = json!({"label":s.label,"audio":audio,"size":s.size});
        if audio {
            item["variant"] = json!(s.variant);
            item["art"] = json!(s.art);
        } else {
            if s.kind == atelier_core::cards::SlotKind::Face {
                item["voiceGroup"] = json!(banks
                    .get(&s.variant)
                    .and_then(|path| banks.iter().find(|(_, p)| *p == path).map(|(v, _)| *v)));
            }
            for k in ["kind", "state", "variant", "art", "layer"] {
                if !r[k].is_null() {
                    item[k] = r[k].take();
                }
            }
            if item["kind"] != "crest" && item["kind"] != "faith" {
                item["blackFrame"] = json!(black.contains(&s.art));
                item["foil"] = json!(s.has_foil);
            }
        }
        result.push(item);
    }
    Ok(serde_json::to_vec(&result)?)
}

pub fn catalog(ctx: &AtelierContext) -> Result<Vec<u8>> {
    catalog_with_labels(ctx, &Value::Null)
}

pub fn catalog_with_labels(ctx: &AtelierContext, labels: &Value) -> Result<Vec<u8>> {
    let display: Vec<&str> = ctx
        .cards
        .iter()
        .map(|c| {
            labels
                .get(c.pack_id.to_string())
                .and_then(Value::as_str)
                .unwrap_or(&c.pack)
        })
        .collect();
    let raw = fs::read(ctx.master_path()?)?;
    let original = fs::read(texture_io::original_path(ctx, MASTER)?)?;
    let data = MasterMemory::parse(&raw)?;
    let old = MasterMemory::parse(&original)?;
    let labels: HashMap<_, _> = MasterTextLabel::read(&data)?
        .into_iter()
        .map(|x| (x.key, x.text))
        .collect();
    let printed: HashMap<_, _> = MasterTextLabel::read(&old)?
        .into_iter()
        .map(|x| (x.key, x.text))
        .collect();
    let names: HashMap<_, _> = CardText::read(&old)?
        .into_iter()
        .map(|x| (x.id, x.name))
        .collect();
    let text: HashMap<_, _> = CardText::read(&data)?
        .into_iter()
        .map(|x| (x.id, x.description))
        .collect();
    let cards: HashMap<_, _> = CardMaster::read(&data)?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let resources: HashMap<_, _> = CardResourceMaster::read(&data)?
        .into_iter()
        .map(|r| (r.id, r.art_name()))
        .collect();
    let mut styles: HashMap<i64, HashMap<String, String>> = HashMap::new();
    for row in old.table("CardStyleResource")? {
        if let (Some(id), Some(rid), Some(tid)) =
            (row[1].as_i64(), row[2].as_i64(), row[3].as_i64())
        {
            if let (Some(art), Some(name)) = (
                resources.get(&rid),
                names.get(&tid).and_then(|key| printed.get(key)),
            ) {
                if !name.is_empty() {
                    styles
                        .entry(id)
                        .or_default()
                        .insert(art.clone(), name.clone());
                }
            }
        }
    }
    let effect = |id: i64| {
        cards
            .get(&id)
            .and_then(|c| text.get(&c.text))
            .and_then(|k| labels.get(k))
            .or_else(|| labels.get(&format!("SD_{id}_01")))
            .cloned()
            .unwrap_or_default()
    };
    let identity = |i: usize| {
        let c = &ctx.cards[i];
        (c.typ, c.art.as_str(), c.evo.as_str())
    };
    let originals: HashSet<_> = (0..ctx.cards.len())
        .filter(|&i| ctx.cards[i].pack_id < 80000 && !ctx.cards[i].art.is_empty())
        .map(identity)
        .collect();
    let mut copies = HashMap::new();
    let mut icons = vec![];
    let mut groups = HashMap::new();
    let mut out = vec![];
    for (i, c) in ctx.cards.iter().enumerate() {
        let mut row = serde_json::to_value(c)?;
        let original = cards
            .get(&c.id)
            .and_then(|card| names.get(&card.text))
            .and_then(|k| printed.get(k))
            .filter(|n| !n.is_empty())
            .or_else(|| printed.get(&format!("CN_{}", c.id)))
            .unwrap_or(&c.name);
        let mut variants = styles.remove(&c.id).unwrap_or_default();
        variants.retain(|_, v| v != original);
        let mut effects = vec![effect(c.id)];
        if let Some(pair) = cards.get(&c.id).map(|x| x.pair).filter(|x| *x != 0) {
            let e = effect(pair);
            if !e.is_empty() && e != effects[0] {
                effects.push(e);
            }
        }
        row["effects"] = json!(effects);
        row["originalName"] = json!(original);
        row["variantNames"] = json!(variants);
        row["hasVariants"] = json!(ctx.has_variants.contains(&c.id));
        row["pack"] = json!(display[i]);
        row["catalogPacks"] = json!([display[i]]);
        row["catalogNames"] = json!([c.name]);
        row["catalogIds"] = json!([c.id]);
        row["catalogHidden"] = json!(true);
        out.push(row);
        if c.pack_id == 81001 && originals.contains(&identity(i)) {
            copies
                .entry(identity(i))
                .or_insert_with(Vec::new)
                .push(c.id);
        } else if c.pack_id == 80000 || !(1..=4).contains(&c.typ) {
            if (5..=7).contains(&c.typ) {
                icons.push(c)
            }
        } else {
            let key = json!([
                c.printing_id,
                c.name,
                c.typ,
                c.job,
                c.cost,
                c.rar,
                c.art,
                c.evo,
                c.voice,
                c.catalog_stats,
                c.catalog_rules
            ]);
            groups
                .entry(key.to_string())
                .or_insert_with(Vec::new)
                .push(i);
        }
    }
    for indices in groups.values() {
        let i = *indices
            .iter()
            .min_by_key(|&&k| {
                let c = &ctx.cards[k];
                (c.pack_id >= 80000, c.id)
            })
            .unwrap();
        let c = &ctx.cards[i];
        let mut packs = Vec::new();
        let mut ids = Vec::new();
        for &k in indices {
            let r = &ctx.cards[k];
            ids.push(r.id);
            if r.pack_id < 80000
                && !display[k].starts_with("卡组编号 ")
                && !matches!(display[k], "附属卡牌" | "复数卡牌")
                && !packs.contains(&display[k])
            {
                packs.push(display[k]);
            }
        }
        if packs.is_empty() {
            packs.push("衍生物")
        } else if let Some(more) = copies.get(&identity(i)) {
            ids.extend(more)
        }
        let mut titles = vec![&c.name];
        for icon in &icons {
            if c.art == icon.art || c.links.iter().any(|x| x.0 == icon.id) {
                if !ids.contains(&icon.id) {
                    ids.push(icon.id)
                }
                titles.push(&icon.name);
            }
        }
        let row = &mut out[i];
        row["catalogHidden"] = Value::Bool(false);
        row["catalogIds"] = json!(ids);
        row["catalogNames"] = json!(titles);
        row["catalogPacks"] = json!(packs);
    }
    Ok(serde_json::to_vec(&out)?)
}

pub fn order_links(ctx: &mut AtelierContext) -> Result<()> {
    let raw = fs::read(ctx.master_path()?)?;
    let data = MasterMemory::parse(&raw)?;
    let cards = CardMaster::read(&data)?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let order: HashMap<_, _> = BaseCardMaster::catalog_rows(&data, &cards)?
        .iter()
        .map(|b| (b.id, link_order(b)))
        .collect();
    for c in &mut ctx.cards {
        if let Some(keys) = order.get(&c.id) {
            c.links
                .sort_by_key(|(id, _)| keys.iter().position(|k| k == id));
        }
    }
    Ok(())
}

pub fn shelf(ctx: &AtelierContext, only: Option<&str>) -> Result<Vec<u8>> {
    use atelier_core::{leaders, packs};
    let leader = only
        .and_then(|key| key.strip_prefix("主战者-"))
        .map(str::parse::<u32>)
        .transpose()?;
    // The manager already has originalName in its card catalogue on a keyed refresh.
    let rows: Value = if only.is_none() {
        serde_json::from_slice(&catalog(ctx)?)?
    } else {
        Value::Null
    };
    let installed = if leader.is_some() {
        Default::default()
    } else {
        packs::installed(ctx, only)?
    };
    let mut labels = HashMap::new();
    if installed.keys().any(|key| key.starts_with("主界面-")) {
        let raw = fs::read(ctx.master_path()?)?;
        labels.extend(
            MasterTextLabel::read(&MasterMemory::parse(&raw)?)?
                .into_iter()
                .map(|x| (x.key, x.text)),
        );
    }
    let mut items = vec![];
    for (key, (modified, tags)) in installed {
        let id: i64 = key.rsplit('-').next().unwrap().parse()?;
        let index = ctx.cards.iter().position(|c| c.id.to_string() == key);
        let (group, name, alias, art) = if let Some(i) = index {
            let card = &ctx.cards[i];
            (
                "cards",
                card.name.clone(),
                rows[i]["originalName"].as_str().unwrap_or(""),
                card.art.as_str(),
            )
        } else if key.starts_with("战场-") {
            ("stages", format!("场地 {id:02}"), "", "")
        } else {
            (
                "homes",
                labels
                    .get(&format!("HomeIllustrationName_{id}"))
                    .cloned()
                    .unwrap_or_else(|| format!("主界面 {id}")),
                "",
                "",
            )
        };
        items.push(json!({"key":key,"id":id,"index":index,"group":group,"name":name,"alias":alias,"art":art,"tags":tags,"modified":modified}));
    }
    if only.is_none() || leader.is_some() {
        items.extend(leaders::shelf(ctx, leader)?);
    }
    packs::suspended::append(ctx, &mut items, only)?;
    if only.is_some() {
        return Ok(serde_json::to_vec(
            &json!({"connected":true,"items":items,"server":ctx.server}),
        )?);
    }
    let favorites: Vec<String> = fs::read(ctx.data_dir.join("mod-favorites.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    Ok(serde_json::to_vec(
        &json!({"connected":true,"items":items,"server":ctx.server,"favorites":favorites}),
    )?)
}
