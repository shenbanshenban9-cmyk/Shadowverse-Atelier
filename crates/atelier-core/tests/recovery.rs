use atelier_core::{
    master_edits::{self, baseline_path, read_state, stage_edits, synchronize},
    transaction::Transaction,
    AtelierContext, Result,
};
use atelier_master::{
    battle_field::{fields, patch_fields, FieldEdit, Target},
    master_memory::MasterMemory,
    rename,
    schema::MasterTextLabel,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const SAMPLE: &[u8] = include_bytes!("../../../shared/fixtures/generated/master_memory.bytes");
const CARD: i64 = 10734120;
const TOKEN: Target = Target::Card(86534930);
fn connected(root: &Path, raw: &[u8]) -> Result<AtelierContext> {
    let root = root.canonicalize()?;
    let game = root.join("game");
    let p = game.join("Game_Data/Persistent");
    fs::create_dir_all(p.join("dat/AB"))?;
    let db = rusqlite::Connection::open(p.join("meta"))?;
    db.execute_batch("CREATE TABLE a(i INTEGER,n TEXT,h TEXT,e INTEGER); CREATE TABLE r(f INTEGER,t INTEGER);
        INSERT INTO a VALUES (1,'Master/mastermemory.bytes','ABmaster',0),(2,'Card/Materials/test','BBabc',3),(3,'Card/Textures/test','CCabc',4);
        INSERT INTO r VALUES (2,3);")?;
    drop(db);
    fs::write(p.join("dat/AB/ABmaster"), raw)?;
    let mut ctx = AtelierContext::open(root.join("data"), vec![])?;
    ctx.connect_game(Some(&game))?;
    assert_eq!(ctx.deps["Card/Materials/test"], ["Card/Textures/test"]);
    assert_eq!(fs::read(ctx.cache_dir.join("master-original.bytes"))?, raw);
    Ok(ctx)
}
fn stage(ctx: &AtelierContext, data: Vec<u8>) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let mut tx = Transaction::new(scratch.path());
    tx.put(ctx.master_path()?.to_owned(), data)?;
    stage_edits(
        ctx,
        &mut tx,
        &BTreeSet::from([CARD.to_string(), "主界面-1".into()]),
    )?;
    tx.commit(|_| {})?;
    Ok(())
}
fn patch(data: &[u8], target: Target, value: f32) -> Result<Vec<u8>> {
    Ok(patch_fields(
        data,
        target,
        &FieldEdit::new(fields(data, target)?, [value; 12]),
    )?)
}
fn with_line(data: &[u8], key: &str, text: &str) -> Result<Vec<u8>> {
    let master = MasterMemory::parse(data)?;
    let mut rows = MasterTextLabel::read(&master)?;
    rows.push(MasterTextLabel {
        key: format!("HomeIllustMessageText_dx_home_1_{key}"),
        text: text.to_owned(),
    });
    Ok(rename::write_text_labels(&master, rows)?)
}
#[test]
fn variant_replacement_keeps_framing_when_voice_pack_missing() -> Result<()> {
    use atelier_core::cards::{load_variant_replacement, slot_index, VariantFace};
    use atelier_master::index::Asset;
    let tmp = tempfile::tempdir()?;
    let mut ctx = connected(tmp.path(), SAMPLE)?;
    let card = ctx.cards.iter().find(|c| c.id == CARD).unwrap();
    let donor = "108641202";
    let resource = 990000010;
    ctx.style_faces
        .entry((card.art.clone(), card.evo.clone()))
        .or_default()
        .insert(
            5,
            vec![VariantFace {
                art: donor.into(),
                variant: 0,
                state: 0,
                resource: Some(resource),
                label: String::new(),
            }],
        );
    for art in [card.art.as_str(), donor] {
        for prefix in [
            "Assets/_Wizard2Resources/Card/Textures/",
            "Card/Header/log_",
        ] {
            let path = tmp.path().join(art);
            fs::write(&path, [])?;
            ctx.assets
                .insert(format!("{prefix}{art}"), Asset { path, seed: 0 });
        }
    }
    let target = Target::Resource(resource);
    stage(&ctx, patch(SAMPLE, target, 0.5)?)?;
    let slots = slot_index(&ctx, card)?;
    let plan = load_variant_replacement(&ctx, card, &slots, 1, true)?;
    assert_eq!(plan.images.len(), 2);
    assert!(plan.voice.unwrap().is_err());
    let field = plan.field.unwrap();
    assert_eq!(field.before, fields(SAMPLE, Target::Card(CARD))?);
    assert_eq!(field.default, fields(SAMPLE, target)?);
    assert_eq!(field.after, [0.5; 12]);
    Ok(())
}

#[test]
fn card_rename_refreshes_catalog_and_restores_distinct_summon() -> Result<()> {
    use atelier_core::cards::{modified_card_ids, rename_card_and_commit};
    let tmp = tempfile::tempdir()?;
    let mut ctx = connected(tmp.path(), SAMPLE)?;
    let original = rename::card_name(SAMPLE, CARD)?;
    assert_eq!(
        rename_card_and_commit(&mut ctx, CARD, "新随从", false)?,
        "新随从"
    );
    let card = ctx.cards.iter().find(|c| c.id == CARD).unwrap();
    assert_eq!(card.catalog_names[0], "新随从");
    assert_eq!(
        ctx.cards.iter().find(|c| c.id == 86534930).unwrap().name,
        "新随从"
    );
    assert_eq!(modified_card_ids(&ctx)?, [CARD]);
    let before = fs::read(ctx.master_path()?)?;
    assert!(rename_card_and_commit(&mut ctx, CARD, "<invalid>", false).is_err());
    assert_eq!(fs::read(ctx.master_path()?)?, before);
    assert_eq!(rename_card_and_commit(&mut ctx, CARD, "", true)?, original);
    assert_eq!(
        rename::summon_name(&fs::read(ctx.master_path()?)?)?,
        rename::summon_name(SAMPLE)?
    );
    assert!(modified_card_ids(&ctx)?.is_empty());
    assert!(read_state(&ctx)?.entries.is_empty());
    Ok(())
}

#[test]
fn numeric_variants_require_paired_headers_and_keep_sparse_group_ids() -> Result<()> {
    use atelier_core::cards::{variant_faces, variant_resource};
    let tmp = tempfile::tempdir()?;
    let mut ctx = connected(tmp.path(), SAMPLE)?;
    for suffix in [1, 2, 6, 7] {
        for prefix in [
            "Card/Header/log_",
            "Assets/_Wizard2Resources/Card/Textures/",
        ] {
            ctx.assets.insert(
                format!("{prefix}1073412{suffix:02}"),
                atelier_master::index::Asset {
                    path: "stub".into(),
                    seed: 0,
                },
            );
        }
    }
    let card = ctx.cards.iter().find(|c| c.id == CARD).unwrap();
    let groups = variant_faces(&ctx, card)
        .into_iter()
        .map(|f| (f.variant, f.state))
        .collect::<Vec<_>>();
    assert_eq!(groups, [(0, 0), (0, 1), (3, 0), (3, 1)]);
    assert!(variant_resource(&ctx, card, 0).is_err());
    assert!(variant_resource(&ctx, card, 1).is_err());
    assert_eq!(variant_resource(&ctx, card, 3)?, 107341206);
    Ok(())
}

#[test]
fn all_kinds_replay_and_preserve_new_rows() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let raw = with_line(SAMPLE, "01", "旧台词")?;
    let mut ctx = connected(tmp.path(), &raw)?;
    let data = rename::rename_card(&raw, CARD, "改名", None)?;
    let data = rename::rename_summon(&data, "新召唤物")?;
    let data = patch(&data, Target::Card(CARD), 0.1)?;
    let data =
        master_edits::patch_home(&data, 1, &BTreeMap::from([("01".into(), "新台词".into())]))?;
    stage(&ctx, data)?;
    let state = read_state(&ctx)?;
    assert_eq!(state.entries.len(), 4);
    assert_eq!(
        state.entries["10734120|field|0"].art.as_deref(),
        Some("107341200")
    );
    assert_eq!(
        state.entries["主界面-1|home-text|"].before,
        json!({"01":"旧台词"})
    );
    assert_eq!(
        state.baseline,
        format!(
            "ABmaster-{}.bytes",
            &hex::encode(Sha256::digest(&raw))[..20]
        )
    );
    assert_eq!(fs::read(baseline_path(&ctx)?.unwrap())?, raw);
    let updated = with_line(&raw, "02", "更新新增")?;
    fs::write(ctx.master_path()?, &updated)?;
    let p = ctx.persistent.clone();
    ctx.connect_game(p.as_deref())?;
    assert_eq!(ctx.master_recovery.restored, 4);
    assert!(ctx.master_recovery.pending.is_empty());
    assert_eq!(fs::read(baseline_path(&ctx)?.unwrap())?, updated);
    assert_eq!(
        fs::read(ctx.settings.path.join("10734120/ABmaster"))?,
        updated
    );
    let result = fs::read(ctx.master_path()?)?;
    assert_eq!(
        ctx.cards.iter().find(|c| c.id == CARD).unwrap().name,
        "改名"
    );
    assert_eq!(rename::summon_name(&result)?, "新召唤物");
    assert_eq!(fields(&result, TOKEN)?, [0.1; 12]);
    let lines = master_edits::home_values(&result, 1)?;
    assert_eq!(lines["01"], "新台词");
    assert_eq!(lines["02"], "更新新增");
    assert_eq!(synchronize(&mut ctx, false)?.restored, 0);
    stage(&ctx, updated)?;
    assert!(read_state(&ctx)?.entries.is_empty());
    Ok(())
}
#[test]
fn conflict_then_force_rebases_before() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut ctx = connected(tmp.path(), SAMPLE)?;
    stage(&ctx, rename::rename_card(SAMPLE, CARD, "我的名称", None)?)?;
    let update = rename::rename_card(SAMPLE, CARD, "官方改名", None)?;
    fs::write(ctx.master_path()?, &update)?;
    let report = synchronize(&mut ctx, false)?;
    assert_eq!(report.pending.len(), 1);
    assert_eq!(fs::read(ctx.master_path()?)?, update);
    assert_eq!(synchronize(&mut ctx, false)?.pending.len(), 1);
    assert_eq!(synchronize(&mut ctx, true)?.restored, 1);
    let state = read_state(&ctx)?;
    assert!(state.pending.is_empty());
    assert_eq!(state.entries["10734120|card-name|"].before, "官方改名");
    assert_eq!(fs::read(baseline_path(&ctx)?.unwrap())?, update);
    Ok(())
}
#[test]
fn upgrade_matching_primary_repairs_only_compatible_siblings() -> Result<()> {
    for conflict in [false, true] {
        let tmp = tempfile::tempdir()?;
        let mut ctx = connected(tmp.path(), SAMPLE)?;
        let all = patch(SAMPLE, Target::Card(CARD), -0.5)?;
        let before = if conflict {
            [2.; 12]
        } else {
            fields(SAMPLE, TOKEN)?
        };
        let partial = patch_fields(
            &all,
            Target::Resource(865349300),
            &FieldEdit::new([-0.5; 12], before),
        )?;
        stage(&ctx, partial)?;
        let report = synchronize(&mut ctx, false)?;
        assert!(read_state(&ctx)?.shared_fields);
        let data = fs::read(ctx.master_path()?)?;
        if conflict {
            assert_eq!(report.pending.len(), 1);
            assert_eq!(fields(&data, TOKEN)?, [2.; 12]);
        } else {
            assert_eq!(report.restored, 1);
            assert_eq!(fields(&data, TOKEN)?, [-0.5; 12]);
            assert_eq!(
                fields(&fs::read(baseline_path(&ctx)?.unwrap())?, TOKEN)?,
                before
            );
        }
    }
    Ok(())
}
#[test]
fn preserves_source_variant_when_restaging_names() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let ctx = connected(tmp.path(), SAMPLE)?;
    let mut tx = Transaction::new(tmp.path());
    let data = patch(SAMPLE, Target::Card(CARD), 0.25)?;
    tx.put(ctx.master_path()?.to_owned(), data.clone())?;
    master_edits::stage_edits_with_sources(
        &ctx,
        &mut tx,
        &BTreeSet::from([CARD.to_string()]),
        &BTreeMap::from([(CARD.to_string(), 3)]),
    )?;
    tx.commit(|_| {})?;
    stage(&ctx, rename::rename_card(&data, CARD, "另一名称", None)?)?;
    let state = serde_json::to_value(read_state(&ctx)?)?;
    assert_eq!(state["entries"]["10734120|field|0"]["sourceVariant"], 3);
    Ok(())
}

#[test]
fn journal_and_master_rollback_together() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let ctx = connected(tmp.path(), SAMPLE)?;
    let mut tx = Transaction::new(tmp.path());
    tx.put(
        ctx.master_path()?.to_owned(),
        rename::rename_summon(SAMPLE, "新名称")?,
    )?;
    stage_edits(&ctx, &mut tx, &BTreeSet::from([CARD.to_string()]))?;
    let dir = master_edits::directory(&ctx)?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("state.json"), br#"{"schema":2,"entries":{}}"#)?;
    assert!(tx.commit(|_| {}).is_err());
    assert_eq!(fs::read(ctx.master_path()?)?, SAMPLE);
    assert_eq!(fs::read_dir(dir.join("versions"))?.count(), 0);
    assert!(read_state(&ctx).is_err());
    Ok(())
}
#[test]
fn legacy_schema_and_unsafe_baseline() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let ctx = connected(tmp.path(), SAMPLE)?;
    let dir = master_edits::directory(&ctx)?;
    fs::create_dir_all(&dir)?;
    let path = dir.join("state.json");
    fs::write(
        &path,
        br#"{"schema":1,"entries":{},"master":"ABmaster","baseline":"../state.json"}"#,
    )?;
    let state = read_state(&ctx)?;
    assert!(baseline_path(&ctx)?.is_none());
    let serialized: Value = serde_json::to_value(state)?;
    assert_eq!(serialized["sharedFields"], false);
    assert_eq!(serialized["server"], "cn");
    assert!(
        master_edits::patch_home(SAMPLE, 1, &BTreeMap::from([("01".into(), "text".into())]))
            .is_err()
    );
    Ok(())
}
