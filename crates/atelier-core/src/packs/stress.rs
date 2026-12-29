//! Synthetic local profiles only. No game directory, assets or cloud access required.
use super::*;
use atelier_master::index::Asset;
use serde_json::json;
use std::{
    io::{Seek, SeekFrom, Write},
    time::Instant,
};
use zip::{write::SimpleFileOptions, ZipWriter};

const SAMPLE: &[u8] = include_bytes!("../../../../shared/fixtures/generated/master_memory.bytes");

#[test]
fn title_import_keeps_each_backup_and_roundtrips_the_selected_cards() -> Result<()> {
    let tmp = crate::test_tempdir()?;
    let init = |dir: &Path| -> Result<AtelierContext> {
        let mut ctx = profile(dir)?;
        let path = dir.join("game/dat/MA/MASTER");
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, SAMPLE)?;
        ctx.assets.insert(MASTER.into(), Asset { path, seed: 0 });
        ctx.cards = load_catalog(SAMPLE)?;
        Ok(ctx)
    };
    let mut ctx = init(&tmp.path().join("source"))?;
    let pack = tmp.path().join("names.zip");
    let write = |last: &str| -> Result<()> {
        let mut zip = ZipWriter::new(fs::File::create(&pack)?);
        let mut items = Vec::new();
        for (owner, title) in [(10734120, "一"), (99000001, "二"), (10734120, last)] {
            zip.start_file(items.len().to_string(), SimpleFileOptions::default())?;
            zip.write_all(&serde_json::to_vec(title)?)?;
            items.push(json!({"owner":owner.to_string(),"name":MASTER,"kind":"card-name"}));
        }
        zip.start_file("manifest", SimpleFileOptions::default())?;
        zip.write_all(&serde_json::to_vec(&items)?)?;
        zip.finish()?;
        Ok(())
    };
    let apply = |ctx: &mut AtelierContext, path: &Path| {
        execute_pack_transfer(ctx, PackAction::Import, CARDS, None, Some(path), |_, _| {})
    };
    write("<invalid>")?;
    assert!(apply(&mut ctx, &pack).is_err());
    assert_eq!(fs::read(ctx.master_path()?)?, SAMPLE);
    write("三")?;
    apply(&mut ctx, &pack)?;
    let table = fs::read(ctx.master_path()?)?;
    for (id, title) in [(10734120, "三"), (99000001, "二")] {
        assert_eq!(rename::card_name(&table, id)?, title);
        let path = ctx.settings.path.join(id.to_string()).join("MASTER");
        assert_eq!(fs::read(path)?, SAMPLE);
    }
    let roundtrip = tmp.path().join("roundtrip.zip");
    execute_pack_transfer(
        &mut ctx,
        PackAction::Export,
        CARDS,
        None,
        Some(&roundtrip),
        |_, _| {},
    )?;
    let mut target = init(&tmp.path().join("target"))?;
    apply(&mut target, &roundtrip)?;
    assert_eq!(fs::read(target.master_path()?)?, table);
    Ok(())
}

fn profile(tmp: &Path) -> Result<AtelierContext> {
    let mut ctx = AtelierContext::open(tmp.join("data"), vec![])?;
    fs::create_dir_all(&ctx.data_dir)?;
    ctx.settings.path = tmp.join("backup");
    fs::create_dir_all(tmp.join("game"))?;
    ctx.persistent = Some(tmp.join("game"));
    Ok(ctx)
}

fn put_json(path: &Path, member: &str, value: &Value) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let mut zip = ZipWriter::new(fs::File::create(path)?);
    zip.start_file(member, SimpleFileOptions::default())?;
    serde_json::to_writer(&mut zip, value)?;
    zip.finish()?;
    Ok(())
}

#[test]
fn malformed_history_member_does_not_hide_healthy_versions() -> Result<()> {
    let tmp = crate::test_tempdir()?;
    let mut ctx = profile(tmp.path())?;
    let key = "10734120";
    let dir = ctx.data_dir.join("mod-versions").join(key);
    let row = json!({"id":10734120, "key":key, "group":"cards", "server":ctx.server, "versionName":"keep"});
    put_json(&dir.join("01798354100000000000.zip"), "item.json", &row)?;
    fs::write(dir.join("99999999999999999999.zip"), b"truncated")?;
    let list = library::request(&mut ctx, &json!({"action":"versions", "key":key}))?;
    let items = list["versions"].as_array().unwrap();
    assert!(items
        .iter()
        .any(|r| r["name"] == "keep" && r["damaged"] == false));
    assert!(items.iter().any(|r| r["damaged"] == true));
    Ok(())
}

#[test]
fn uninstalling_art_keeps_official_changes_after_master_hash_rotation() -> Result<()> {
    let tmp = crate::test_tempdir()?;
    let mut ctx = profile(tmp.path())?;
    let key = "10734120";
    let backups = ctx.settings.path.join(key);
    fs::create_dir_all(&backups)?;
    fs::write(backups.join("old-master"), SAMPLE)?;
    let updated = rename::rename_card(SAMPLE, 10734120, "新版官方名称", None)?;
    let master = tmp.path().join("game/new-master");
    fs::write(&master, &updated)?;
    ctx.cards = load_catalog(&updated)?;
    ctx.assets.insert(
        MASTER.into(),
        Asset {
            path: master.clone(),
            seed: 0,
        },
    );
    let face = tmp.path().join("game/face");
    fs::write(&face, b"mod")?;
    fs::write(backups.join("face"), b"original")?;
    ctx.assets.insert(
        format!("{TEXTURES}107341200"),
        Asset {
            path: face.clone(),
            seed: 0,
        },
    );
    assert_eq!(installed(&ctx, Some(key))?[key].1, BTreeSet::from(["卡面"]));
    let scope = PackScope {
        cards: true,
        ..PackScope::default()
    };
    transfer_selection(&mut ctx, scope, &BTreeSet::from([key.to_owned()]), None)?;
    assert_eq!(fs::read(&face)?, b"original");
    assert_eq!(fs::read(&master)?, updated);
    assert_eq!(fs::read(backups.join("old-master"))?, SAMPLE);
    assert!(installed(&ctx, Some(key))?.is_empty());
    // A backup that matches the current master still tracks ordinary name edits.
    fs::write(backups.join("new-master"), &updated)?;
    fs::write(
        &master,
        rename::rename_card(&updated, 10734120, "本地改名", None)?,
    )?;
    assert!(installed(&ctx, Some(key))?[key].1.contains("卡名"));
    Ok(())
}

#[test]
fn stale_paused_card_can_be_archived_without_restoring_old_game_files() -> Result<()> {
    let tmp = crate::test_tempdir()?;
    let mut ctx = profile(tmp.path())?;
    let card = load_catalog(SAMPLE)?.remove(0);
    let key = card.id.to_string();
    let face = format!("{TEXTURES}{}", card.art);
    let old_file = tmp.path().join("game/old-hash");
    let backup = ctx.settings.path.join(&key).join("old-hash");
    fs::create_dir_all(backup.parent().unwrap())?;
    fs::write(&old_file, b"old mod")?;
    fs::write(&backup, b"old original")?;
    ctx.assets.insert(
        face.clone(),
        Asset {
            path: old_file,
            seed: 0,
        },
    );
    let row = json!({"key":key,"id":card.id,"group":"cards","name":"unavailable","modified":23});
    ctx.cards.push(card);
    let ledger = workshop_install::path(&ctx);
    let stamp = json!({"卡面":{"id":"a".repeat(32),"modVersion":1}});
    fs::write(&ledger, serde_json::to_vec(&json!({(key.clone()):stamp}))?)?;
    suspended::change(&mut ctx, &key, "disable", Some(&row))?;
    let paused = suspended::location(&ctx, &key)?;
    let saved = fs::read(&paused)?;
    let updated = tmp.path().join("game/new-hash");
    fs::write(&updated, b"new original")?;
    ctx.assets.insert(
        face,
        Asset {
            path: updated.clone(),
            seed: 1,
        },
    );
    assert!(installed(&ctx, Some(&key))?.is_empty());
    let failure = suspended::change(&mut ctx, &key, "enable", None).unwrap_err();
    assert!(failure.to_string().contains("游戏资源已更新"));
    let mut archive =
        json!({"action":"archive-paused","key":key,"server":ctx.server,"modified":24});
    assert!(library::request(&mut ctx, &archive).is_err());
    archive["modified"] = json!(23);
    // A failed copy must leave both the snapshot and the installation ledger.
    let blocked = ctx.data_dir.join("mod-versions");
    fs::write(&blocked, b"blocked")?;
    assert!(library::request(&mut ctx, &archive).is_err());
    assert_eq!(fs::read(&paused)?, saved);
    assert_eq!(workshop_install::snapshot(&ctx, &key)?, stamp);
    fs::remove_file(blocked)?;
    let archived = library::request(&mut ctx, &archive)?;
    assert!(!paused.exists());
    assert!(workshop_install::snapshot(&ctx, &key)?.is_null());
    let version = archived["id"].as_str().unwrap();
    let path = ctx
        .data_dir
        .join("mod-versions")
        .join(&key)
        .join(format!("{version}.zip"));
    suspended::verify(&path)?;
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let stored: Value = serde_json::from_reader(zip.by_name("item.json")?)?;
    assert_eq!(stored["installed"], stamp);
    assert_eq!(std::io::read_to_string(zip.by_name("0")?)?, "old mod");
    let switch = json!({"action":"switch","key":key,"id":version});
    assert!(library::request(&mut ctx, &switch).is_err());
    assert_eq!(fs::read(&updated)?, b"new original");
    assert_eq!(fs::read(&backup)?, b"old original");

    // If there is a new active mod too, archiving must not untrack or overwrite it.
    fs::write(&paused, saved)?;
    let new_backup = ctx.settings.path.join(&key).join("new-hash");
    fs::write(&new_backup, b"new original")?;
    fs::write(&updated, b"new mod")?;
    let active = json!({"卡面":{"id":"b".repeat(32),"modVersion":2}});
    fs::write(&ledger, serde_json::to_vec(&json!({(key.clone()):active}))?)?;
    library::request(&mut ctx, &archive)?;
    assert_eq!(workshop_install::snapshot(&ctx, &key)?, active);
    assert_eq!(fs::read(&updated)?, b"new mod");
    suspended::change(&mut ctx, &key, "disable", Some(&row))?;
    assert_eq!(fs::read(&updated)?, b"new original");
    assert_eq!(fs::read(&backup)?, b"old original");
    Ok(())
}

#[test]
fn conflict_check_ignores_broken_audio_for_unselected_cards() -> Result<()> {
    let tmp = crate::test_tempdir()?;
    let mut ctx = profile(tmp.path())?;
    let mut first = load_catalog(SAMPLE)?.remove(0);
    first.catalog_ids = vec![first.id];
    let mut other = first.clone();
    other.id += 1;
    other.voice.clear();
    let face = format!("{TEXTURES}{}", first.art);
    let bad_audio = cards::voice_pack(&other);
    for (card, name, file) in [(&first, &face, "face"), (&other, &bad_audio, "voice")] {
        let path = tmp.path().join("game").join(file);
        let backup = ctx.settings.path.join(card.id.to_string()).join(file);
        fs::create_dir_all(backup.parent().unwrap())?;
        fs::write(&path, b"changed")?;
        fs::write(&backup, b"initial")?;
        ctx.assets.insert(name.to_owned(), Asset { path, seed: 0 });
    }
    let archive = tmp.path().join("incoming.zip");
    put_json(
        &archive,
        "manifest",
        &json!([
            {"owner":first.id.to_string(), "name":face, "kind":"texture"},
            {"owner":other.id.to_string(), "name":bad_audio, "kind":"resource"}
        ]),
    )?;
    let selected_id = first.id;
    ctx.cards.extend([first, other]);
    let scope = PackScope {
        cards: true,
        ..PackScope::default()
    };
    // Including the damaged file still blocks the operation.
    assert!(import_conflicts(&ctx, &archive, scope, None).is_err());
    let conflicts = import_conflicts(&ctx, &archive, scope, Some(selected_id))?;
    assert_eq!(conflicts.len(), 1);
    assert!(conflicts[0].contains("卡面"));
    Ok(())
}

#[test]
#[ignore = "synthetic large profile, run separately for timing"]
fn large_profile_conflicts_disabled_and_archives() -> Result<()> {
    const COUNT: usize = 512;
    let tmp = crate::test_tempdir()?;
    let mut ctx = profile(tmp.path())?;
    let template = load_catalog(SAMPLE)?.remove(0);
    let mut manifest = Vec::new();
    let mut keys = Vec::new();
    for i in 0..COUNT {
        let mut card = template.clone();
        card.id = 10000000 + i as i64;
        let key = card.id.to_string();
        card.art = format!("{key}00");
        card.catalog_ids = vec![card.id];
        let name = format!("{TEXTURES}{}", card.art);
        let path = tmp.path().join("game").join(format!("file-{i}"));
        let backup = ctx.settings.path.join(&key).join(format!("file-{i}"));
        fs::create_dir_all(backup.parent().unwrap())?;
        fs::write(&path, b"modified")?;
        fs::write(&backup, b"original")?;
        ctx.assets.insert(name.clone(), Asset { path, seed: 0 });
        let row =
            json!({"name":card.name,"id":card.id,"group":"cards","key":key,"server":ctx.server});
        let history = ctx
            .data_dir
            .join("mod-versions")
            .join(&key)
            .join("01798354100000000000.zip");
        put_json(&history, "item.json", &row)?;
        if i % 2 == 0 {
            put_json(&suspended::location(&ctx, &key)?, "item.json", &row)?;
        }
        manifest.push(json!({"owner":key, "name":name, "kind":"texture"}));
        keys.push(key);
        ctx.cards.push(card);
    }
    let archive = tmp.path().join("import.zip");
    put_json(&archive, "manifest", &json!(manifest))?;
    let config = json!({"groups":{"favorites":keys}, "presets":{"all":keys}});
    library::request(&mut ctx, &json!({"action":"write","data":config}))?;
    let start = Instant::now();
    let saved = library::request(&mut ctx, &json!({"action":"read"}))?;
    assert_eq!(saved["data"], config);
    assert_eq!(saved["archived"].as_array().unwrap().len(), COUNT);
    let read = start.elapsed();
    let start = Instant::now();
    let active = installed(&ctx, None)?;
    assert_eq!(active.len(), COUNT);
    let mut rows: Vec<_> = active.keys().map(|k| json!({"key":k})).collect();
    suspended::append(&ctx, &mut rows, None)?;
    assert_eq!(rows.len(), COUNT + COUNT / 2);
    assert_eq!(
        rows.iter().filter(|r| r["conflict"] == true).count(),
        COUNT / 2
    );
    let list = start.elapsed();
    let start = Instant::now();
    let conflicts = import_conflicts(&ctx, &archive, PackScope::default(), None)?;
    assert_eq!(conflicts.len(), COUNT);
    let batch = start.elapsed();
    let start = Instant::now();
    let single = import_conflicts(&ctx, &archive, PackScope::default(), Some(10000001))?;
    assert_eq!(single.len(), 1);
    assert!(single[0].contains("10000001"));
    let one = start.elapsed();
    let start = Instant::now();
    let stats = library::request(&mut ctx, &json!({"action":"stats"}))?;
    assert_eq!(stats["items"].as_array().unwrap().len(), COUNT);
    assert_eq!(stats["backupTotal"], 8 * COUNT);
    assert!(stats["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["versions"].as_u64().unwrap() > 0));
    eprintln!("512 active, 256 paused, 512 archived: history={read:?}, list={list:?}, conflicts={batch:?}, single={one:?}, stats={:?}", start.elapsed());
    assert!(crate::resource_watch::changed(&ctx).is_empty());
    for card in ctx.cards.iter().take(COUNT / 2) {
        ctx.assets
            .get_mut(&format!("{TEXTURES}{}", card.art))
            .unwrap()
            .seed = 42;
    }
    assert_eq!(crate::resource_watch::changed(&ctx).len(), COUNT / 2);
    Ok(())
}

#[test]
#[ignore = "64 MiB game resource and its backup, run in a separate process for peak memory"]
fn equal_size_large_files_last_byte_differs() -> Result<()> {
    let tmp = crate::test_tempdir()?;
    let mut ctx = profile(tmp.path())?;
    let card = load_catalog(SAMPLE)?.remove(0);
    let owner = card.id.to_string();
    let name = format!("{TEXTURES}{}", card.art);
    let path = tmp.path().join("game/asset");
    let backup = ctx.settings.path.join(&owner).join("asset");
    fs::create_dir_all(backup.parent().unwrap())?;
    let size = 64 * 1024 * 1024;
    fs::File::create(&path)?.set_len(size)?;
    fs::File::create(&backup)?.set_len(size)?;
    ctx.cards.push(card);
    ctx.assets.insert(
        name,
        Asset {
            path: path.clone(),
            seed: 0,
        },
    );
    assert!(installed(&ctx, None)?.is_empty());
    let mut file = fs::OpenOptions::new().write(true).open(&path)?;
    file.seek(SeekFrom::End(-1))?;
    file.write_all(&[1])?;
    assert_eq!(installed(&ctx, None)?.len(), 1);
    assert_eq!(
        library::request(&mut ctx, &json!({"action":"stats"}))?["items"][0]["bytes"],
        size
    );
    Ok(())
}
