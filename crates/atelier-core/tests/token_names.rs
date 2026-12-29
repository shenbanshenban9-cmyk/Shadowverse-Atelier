//! Opt-in regression with a locally provided master. All writes go to temp profiles.
use atelier_core::{
    cards::rename_card_and_commit,
    master_edits::{self, read_state, stage_edits},
    packs::{self, suspended, PackAction, PackScope},
    transaction::Transaction,
    AtelierContext, Result,
};
use atelier_master::{
    catalog::load_catalog, index::Asset, master_memory::MasterMemory, rename,
    schema::MasterTextLabel,
};
use serde_json::json;
use std::{collections::BTreeSet, fs, path::Path};

const MASTER: &str = "Master/mastermemory.bytes";
const COPY: i64 = 86204130;
const TOKEN: i64 = 90004110;

fn profile(root: &Path, raw: &[u8]) -> Result<AtelierContext> {
    let mut ctx = AtelierContext::open(root.join("data"), vec![])?;
    let game = root.join("game");
    fs::create_dir_all(&ctx.data_dir)?;
    fs::create_dir_all(game.join("dat/AB"))?;
    let path = game.join("dat/AB/ABmaster");
    fs::write(&path, raw)?;
    ctx.settings.path = root.join("backup");
    ctx.persistent = Some(game);
    ctx.assets.insert(MASTER.into(), Asset { path, seed: 0 });
    ctx.cards = load_catalog(raw)?;
    Ok(ctx)
}

fn check(ctx: &AtelierContext, title: &str) -> Result<()> {
    let raw = fs::read(ctx.master_path()?)?;
    for id in [COPY, TOKEN, 66204130, 86204131, 90004111, 95004110] {
        assert_eq!(rename::card_name(&raw, id)?, title, "card {id}");
    }
    let visible = ctx.cards.iter().find(|c| c.id == COPY).unwrap();
    assert!(visible.catalog_ids.contains(&TOKEN));
    assert!(!visible.catalog_hidden);
    assert_eq!(visible.name, title);
    Ok(())
}

fn change_one(raw: &[u8], id: i64, title: &str) -> Result<Vec<u8>> {
    let master = MasterMemory::parse(raw)?;
    let mut labels = MasterTextLabel::read(&master)?;
    let key = rename::card_name_key(raw, id)?;
    labels.iter_mut().find(|l| l.key == key).unwrap().text = title.into();
    Ok(rename::write_text_labels(&master, labels)?)
}

#[test]
#[ignore = "set ATELIER_TEST_MASTER to a read-only local game master"]
fn paired_token_names_round_trip() -> Result<()> {
    let root = tempfile::tempdir()?;
    let raw = fs::read(std::env::var("ATELIER_TEST_MASTER")?)?;
    let mut ctx = profile(root.path(), &raw)?;
    let before = rename::card_name(&raw, COPY)?;
    let peers = rename::token_name_peers(&ctx.cards);
    let mut edits = Vec::new();
    for card in ctx.cards.iter().filter(|c| c.pack_id == 81002) {
        let token = card.art.parse::<i64>()? / 10;
        assert_eq!(peers.get(&card.id), Some(&token));
        assert_eq!(peers.get(&token), Some(&card.id));
        let id = if edits.len() % 2 == 0 { card.id } else { token };
        edits.push((id, format!("测试{}", card.id)));
    }
    assert!(edits.len() >= 43);
    let changed = rename::rename_cards(&raw, &edits)?;
    let after = load_catalog(&changed)?;
    for (old, new) in ctx.cards.iter().zip(&after) {
        let expected = match peers.get(&old.id) {
            Some(&other) => format!("测试{}", old.id.min(other)),
            None => old.name.clone(),
        };
        assert_eq!(new.name, expected, "unexpected name on {}", old.id);
    }
    let mem = MasterMemory::parse(&changed)?;
    let baseline = MasterMemory::parse(&raw)?;
    for table in mem.toc().keys().filter(|k| *k != MasterTextLabel::TABLE) {
        assert_eq!(
            mem.block(table)?,
            baseline.block(table)?,
            "unexpected change in {table}"
        );
    }
    let labels = MasterTextLabel::read(&mem)?;
    for key in ["SD_10154110_01", "SD_86254110_01"] {
        let row = labels.iter().find(|l| l.key == key).unwrap();
        assert!(row.text.contains("测试86254140") && row.text.contains("测试86254150"));
    }
    println!("pairs={} all catalogue rows={}", edits.len(), after.len());

    // Simulate a pre-fix game file and its journal, including an already-current digest.
    let one = change_one(&raw, COPY, "旧版单边改名")?;
    let mut tx = Transaction::new(root.path());
    tx.put(ctx.master_path()?.to_owned(), one.clone())?;
    stage_edits(&ctx, &mut tx, &BTreeSet::from([COPY.to_string()]))?;
    tx.commit(|_| {})?;
    ctx.cards = load_catalog(&one)?;
    assert_ne!(rename::card_name(&one, TOKEN)?, "旧版单边改名");
    master_edits::synchronize(&mut ctx, false)?;
    assert_eq!(
        fs::read(ctx.master_path()?)?,
        one,
        "startup must be passive"
    );
    let report = master_edits::recover_edits(&mut ctx, false)?;
    assert_eq!(report.restored, 1);
    check(&ctx, "旧版单边改名")?;
    assert_eq!(fs::read(master_edits::baseline_path(&ctx)?.unwrap())?, raw);
    rename_card_and_commit(&mut ctx, TOKEN, "从另一侧修改", false)?;
    check(&ctx, "从另一侧修改")?;
    assert_eq!(read_state(&ctx)?.entries.len(), 1);
    rename_card_and_commit(&mut ctx, COPY, "", true)?;
    check(&ctx, &before)?;
    assert!(read_state(&ctx)?.entries.is_empty());
    println!("one-sided recovery, opposite owner & restore PASS");

    let mut source = profile(&root.path().join("source"), &raw)?;
    rename_card_and_commit(&mut source, COPY, "集成测试", false)?;
    check(&source, "集成测试")?;
    let zip = root.path().join("test.zip");
    let scope = PackScope {
        cards: true,
        ..Default::default()
    };
    packs::execute_pack_transfer(
        &mut source,
        PackAction::Export,
        scope,
        Some(COPY),
        Some(&zip),
        |_, _| {},
    )?;
    let mut recipient = profile(&root.path().join("recipient"), &raw)?;
    packs::execute_pack_transfer(
        &mut recipient,
        PackAction::Import,
        scope,
        None,
        Some(&zip),
        |_, _| {},
    )?;
    check(&recipient, "集成测试")?;
    let key = COPY.to_string();
    let row = json!({"group":"cards","key":key,"id":COPY,"enabled":true,"name":"集成测试"});
    suspended::change(&mut recipient, &key, "disable", Some(&row))?;
    check(&recipient, &before)?;
    suspended::change(&mut recipient, &key, "enable", None)?;
    check(&recipient, "集成测试")?;
    packs::execute_pack_transfer(
        &mut recipient,
        PackAction::Restore,
        scope,
        Some(COPY),
        None,
        |_, _| {},
    )?;
    check(&recipient, &before)?;
    assert!(read_state(&recipient)?.entries.is_empty());
    println!("export/import/disable/enable/restore PASS");

    let conflict = change_one(&raw, TOKEN, "其他工具的独立改名")?;
    fs::write(source.master_path()?, &conflict)?;
    source.cards = load_catalog(&conflict)?;
    let report = master_edits::recover_edits(&mut source, false)?;
    assert_eq!(report.pending.len(), 1);
    assert_eq!(fs::read(source.master_path()?)?, conflict);
    println!("external conflict preserved PASS");
    Ok(())
}
