use atelier_core::{
    backup::{prior_backup, BackupMigration},
    profiles::{
        active_server, profile_data_dir, validate_profile_paths, ProfileSettings,
        ServerMode::{Cn, Global},
    },
    transaction::Transaction,
    AtelierContext, Result,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, bytes)?;
    Ok(())
}

#[test]
fn settings_round_trip_and_switch() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path().canonicalize()?.join("用户数据");
    let mut ctx = AtelierContext::open(base.clone(), vec![7])?;
    assert!(!base.exists());
    assert_eq!(ctx.settings.path, base.join("备份"));
    assert_eq!(ctx.server.label(), "国服");
    let global = base.join("profiles/global");
    let path = global.join("settings.json");
    let layout = json!({"x":30,"y":0,"transparency":70});
    write(
        &path,
        &serde_json::to_vec(&json!({"gamePath":"","wallLayout":layout,"unknown":{"a":[1,2]}}))?,
    )?;
    let session = ctx.environment()["session_id"].clone();
    ctx.switch_server(Global, true)?;
    assert_eq!(ctx.environment()["session_id"], session);
    assert_eq!(ctx.server.label(), "国际服");
    assert_eq!(ctx.data_dir, global);
    assert_eq!(active_server(&base), Global);
    assert!(ctx.settings.game_path.is_none());
    let backup = base.join("new");
    write(&ctx.settings.path.join("1/file"), b"original")?;
    ctx.update_settings(None, &backup)?;
    assert_eq!(ctx.environment()["session_id"], session);
    assert_eq!(fs::read(backup.join("1/file"))?, b"original");
    assert!(!global.join("备份").exists());
    let cfg: Value = serde_json::from_slice(&fs::read(path)?)?;
    assert_eq!(cfg["previous"], json!([global.join("备份")]));
    assert_eq!(cfg["gamePath"], "");
    assert_eq!(cfg["wallLayout"], layout);
    assert_eq!(cfg["unknown"]["a"], json!([1, 2]));
    ctx.switch_server(Cn, false)?;
    assert_eq!(active_server(&base), Global);
    assert_eq!(ctx.data_dir, base);
    assert_eq!(ctx.base_key, [7]);
    Ok(())
}

#[test]
fn profile_boundaries_and_failed_switch() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path().canonicalize()?;
    let global = profile_data_dir(&base, Global);
    let mut cfg = ProfileSettings::load(&base, Global)?;
    let previous = base.join("history/a");
    cfg.previous.push(previous.clone());
    let game = base.join("game");
    let persistent = game.join("Client_Data/Persistent");
    fs::create_dir_all(persistent.join("dat"))?;
    fs::write(persistent.join("meta"), b"invalid")?;
    let backup = base.join("valid");
    validate_profile_paths(&base, Cn, Some(&game), &backup)?;
    assert!(validate_profile_paths(&base, Cn, Some(&game), &game.join("backup")).is_err());
    assert!(validate_profile_paths(&base, Global, Some(&game), &backup).is_err());
    fs::write(game.join("ShadowverseWB.exe"), [])?;
    validate_profile_paths(&base, Global, Some(&game), &backup)?;
    cfg.game_path = Some(game.clone());
    cfg.save(&global)?;
    for path in [
        cfg.path.clone(),
        previous.join("child"),
        base.join("history"),
        base.join("absent/../history/a"),
        game.join("backup"),
    ] {
        assert!(validate_profile_paths(&base, Cn, None, &path).is_err());
    }
    assert!(validate_profile_paths(&base, Cn, Some(&persistent), &backup).is_err());
    let mut ctx = AtelierContext::open(base.clone(), vec![])?;
    assert!(ctx.switch_server(Global, true).is_err());
    assert_eq!(ctx.server, Cn);
    assert!(!base.join("server-mode.json").exists());
    Ok(())
}

#[test]
fn migration_conflicts_rollback_and_cleanup() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let from = root.join("old");
    let to = root.join("new");
    write(&from.join("a/file"), b"a")?;
    write(&from.join("b/file"), b"b")?;
    write(&to.join("b/file"), b"conflict")?;
    assert!(BackupMigration::prepare(&from, &to).is_err());
    assert!(!to.join("a/file").exists());
    assert!(BackupMigration::prepare(&from, &from.join("new")).is_err());
    assert!(BackupMigration::prepare(&from, &root).is_err());
    write(&to.join("b/file"), b"b")?;
    BackupMigration::prepare(&from, &to)?.rollback();
    assert!(!to.join("a/file").exists());
    assert_eq!(fs::read(to.join("b/file"))?, b"b");
    let migration = BackupMigration::prepare(&from, &to)?;
    write(&to.join("b/file"), b"external")?;
    migration.finish();
    assert!(from.join("b/file").exists());
    assert!(!from.join("a").exists());
    assert_eq!(fs::read(to.join("a/file"))?, b"a");
    Ok(())
}

#[test]
fn failed_settings_publication_reverts_copies() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let mut ctx = AtelierContext::open(root.clone(), vec![])?;
    let source = ctx.settings.path.join("a/file");
    write(&source, b"x")?;
    fs::create_dir(root.join("settings.json"))?;
    let target = root.join("new");
    assert!(ctx.update_settings(None, &target).is_err());
    assert!(source.exists());
    assert!(!target.join("a/file").exists());
    assert_eq!(ctx.settings.path, root.join("备份"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_linked_sources_and_destinations() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let from = root.join("from");
    let to = root.join("to");
    let outside = root.join("outside");
    write(&from.join("a/file"), b"a")?;
    fs::create_dir(&outside)?;
    fs::create_dir(&to)?;
    symlink(&outside, to.join("unrelated"))?;
    assert!(BackupMigration::prepare(&from, &to).is_err());
    fs::remove_file(to.join("unrelated"))?;
    symlink(&outside, to.join("a"))?;
    assert!(BackupMigration::prepare(&from, &to).is_err());
    assert!(BackupMigration::prepare(&from, &to.join("a")).is_err());
    assert!(!outside.join("file").exists());
    symlink(root.join("missing"), from.join("broken"))?;
    assert!(BackupMigration::prepare(&from, &outside).is_err());
    Ok(())
}

#[test]
fn earliest_original_survives_migration() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let from = root.join("from");
    let to = root.join("to");
    let old = from.join("owner/file");
    write(&old, b"old")?;
    fs::File::options()
        .write(true)
        .open(&old)?
        .set_modified(SystemTime::now() - Duration::from_secs(300))?;
    write(&root.join("another/1/file"), b"other")?;
    write(&root.join("another/1/file.tmp"), b"ignore")?;
    BackupMigration::prepare(&from, &to)?.finish();
    let roots = [root.join("another"), to.clone()];
    assert_eq!(prior_backup(&roots, "file"), Some(to.join("owner/file")));
    assert_eq!(prior_backup(&roots, "file.tmp"), None);
    assert!(!from.exists());
    Ok(())
}

#[test]
fn transaction_repeated_put_and_originals() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let mut tx = Transaction::new(&root.join("scratch"));
    let path = root.join("asset");
    let saved = root.join("backup/a");
    let first = root.join("backup/b");
    write(&path, b"initial")?;
    write(&saved, b"original")?;
    tx.add_backup(saved.clone(), path.clone());
    tx.add_backup(first.clone(), path.clone());
    assert_eq!(tx.current(&path)?, b"initial");
    tx.put(path.clone(), b"intermediate".to_vec())?;
    tx.put(path.clone(), b"final".to_vec())?;
    assert_eq!(tx.current(&path)?, b"final");
    assert_eq!(tx.commit(|p| assert_eq!(p, 1.))?, 1);
    assert_eq!(fs::read(path)?, b"final");
    assert_eq!(fs::read(first)?, b"initial");
    assert_eq!(fs::read(saved)?, b"original");
    Ok(())
}

#[test]
fn optimistic_conflicts_reverse_all_published_targets() -> Result<()> {
    for (before, after) in [(Some(1), Some(2)), (Some(1), None), (None, Some(1))] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let old = root.join("old");
        let new = root.join("new");
        let last = root.join("last");
        fs::write(&old, [1])?;
        if let Some(b) = before {
            fs::write(&last, [b])?;
        }
        let mut tx = Transaction::new(root);
        for path in [&old, &new, &last] {
            tx.put(path.to_owned(), vec![3])?;
        }
        let err = tx
            .commit(|p| {
                if p > 0.5 {
                    match after {
                        Some(b) => fs::write(&last, [b]).unwrap(),
                        None => fs::remove_file(&last).unwrap(),
                    }
                }
            })
            .unwrap_err();
        assert!(err.to_string().contains("资源已发生变化，请重试"));
        assert_eq!(fs::read(&old)?, [1]);
        assert!(!new.exists());
        assert_eq!(fs::read(last).ok(), after.map(|b| vec![b]));
    }
    Ok(())
}
