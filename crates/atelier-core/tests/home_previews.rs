use atelier_core::{
    home, master_edits,
    packs::{self, suspended, PackAction, PackScope},
    texture_io::{current_rgba, original_rgba},
    AtelierContext, Result,
};
use atelier_master::crypto::decrypt_bytes;
use atelier_unity::{BundleArchive, BundleCompression, SerializedFile};
use md5::Digest;
use serde_json::json;
use std::{
    fs,
    io::{Cursor, Read},
    path::Path,
};

const TO: u32 = 1005;
const FROM: u32 = 900005;
const COVER: &str = "UI/Home/utx_pict_Illustration_";
const GALLERY: &str = "UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_";

fn fixture(root: &Path) -> Result<AtelierContext> {
    let persistent = root.join("game/Game_Data/Persistent");
    fs::create_dir_all(&persistent)?;
    let db = rusqlite::Connection::open(persistent.join("meta"))?;
    db.execute_batch(
        "CREATE TABLE a(i INTEGER PRIMARY KEY,n TEXT,h TEXT,e INTEGER);
        CREATE TABLE r(f INTEGER,t INTEGER);",
    )?;
    let key = vec![17; 256];
    let write = |name: &str, data: &[u8]| -> Result<()> {
        let raw = if name.ends_with(".pck") || name == atelier_core::context::MASTER {
            data.to_vec()
        } else {
            decrypt_bytes(data, &key, 7)?
        };
        let hash = data_encoding::BASE32_NOPAD.encode(&md5::Md5::digest(&raw));
        db.execute("INSERT INTO a(n,h,e) VALUES (?1,?2,7)", [name, &hash])?;
        let folder = persistent.join("dat").join(&hash[..2]);
        fs::create_dir_all(&folder)?;
        fs::write(folder.join(hash), raw)?;
        Ok(())
    };
    let mut zip = zip::ZipArchive::new(Cursor::new(include_bytes!(
        "../../atelier-desktop/tests/workshop.zip"
    )))?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let mut bytes = vec![];
        file.read_to_end(&mut bytes)?;
        write(file.name(), &bytes)?;
    }
    let mut template = vec![];
    zip.by_name("UI/BattleStage/utx_pict_stage_101")?
        .read_to_end(&mut template)?;
    for (id, shade) in [(TO, 40), (FROM, 200)] {
        for (prefix, width, height) in [(COVER, 44, 28), (GALLERY, 64, 36)] {
            let name = format!("{prefix}{id}");
            let mut bundle = BundleArchive::parse(&template)?;
            let mut file = SerializedFile::parse(&bundle.files[0].data)?;
            let mut texture = file.read_tree(7)?;
            texture
                .get_mut("m_Name")?
                .set_str(name.rsplit('/').next().unwrap())?;
            texture.get_mut("m_Width")?.set_i64(width)?;
            texture.get_mut("m_Height")?.set_i64(height)?;
            texture
                .get_mut("image data")?
                .set_bytes([shade, width as u8, 90, 255].repeat((width * height) as usize))?;
            file.save_tree(7, &texture)?;
            bundle.files[0].data = file.encode()?;
            write(&name, &bundle.encode(BundleCompression::Lz4)?)?;
        }
    }
    db.execute_batch(
        "INSERT INTO r SELECT p.i,c.i FROM a p,a c WHERE
        (p.n='Prefabs/UI/HomeIllustration/hi_900005' AND c.n='Home/Link')
        OR (p.n='Home/Link' AND c.n='Home/Textures');",
    )?;
    drop(db);
    let mut ctx = AtelierContext::open(root.join("data"), key)?;
    ctx.settings.path = root.join("backup");
    ctx.connect_game(Some(&persistent))?;
    Ok(ctx)
}

fn verify(ctx: &AtelierContext, expected: u32) -> Result<()> {
    assert_eq!(
        home::home_cover_png(ctx, TO)?,
        home::original_home_cover_png(ctx, expected)?
    );
    for prefix in [COVER, GALLERY] {
        let name = format!("{prefix}{TO}");
        assert_eq!(
            current_rgba(ctx, &name)?,
            original_rgba(ctx, &format!("{prefix}{expected}"))?
        );
        assert_eq!(original_rgba(ctx, &name)?[(0, 0)][0], 40);
    }
    Ok(())
}

#[test]
fn home_previews_follow_replacement_pack_suspend_restore_and_recovery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut ctx = fixture(&dir.path().canonicalize()?)?;
    let archive = dir.path().join("home.zip");
    let scope = PackScope {
        homes: true,
        ..Default::default()
    };
    let row = json!({"key":"主界面-1005","id":TO,"group":"homes","enabled":true});
    verify(&ctx, TO)?;
    home::commit_home_replacement(&ctx, TO, FROM)?;
    verify(&ctx, FROM)?;
    packs::execute_pack_transfer(
        &mut ctx,
        PackAction::Export,
        scope,
        None,
        Some(&archive),
        |_, _| {},
    )?;
    suspended::change(&mut ctx, "主界面-1005", "disable", Some(&row))?;
    verify(&ctx, TO)?;
    suspended::change(&mut ctx, "主界面-1005", "enable", None)?;
    verify(&ctx, FROM)?;
    home::restore_home(&ctx, TO)?;
    verify(&ctx, TO)?;
    packs::execute_pack_transfer(
        &mut ctx,
        PackAction::Import,
        scope,
        None,
        Some(&archive),
        |_, _| {},
    )?;
    verify(&ctx, FROM)?;
    let name = format!("{COVER}{TO}");
    let path = ctx.assets[&name].path.clone();
    fs::copy(atelier_core::texture_io::original_path(&ctx, &name)?, &path)?;
    assert_eq!(home::recovery::pending(&ctx)?, [TO]);
    assert_eq!(
        master_edits::recover_edits(&mut ctx, false)?.homes_restored,
        1
    );
    verify(&ctx, FROM)?;
    let altered = fs::read(&path)?;
    fs::write(&path, b"outside edit")?;
    assert!(home::restore_home(&ctx, TO).is_err());
    assert_eq!(fs::read(&path)?, b"outside edit");
    fs::write(&path, altered)?;
    home::restore_home(&ctx, TO)?;
    verify(&ctx, TO)?;
    Ok(())
}

#[test]
fn legacy_home_preview_repair_waits_for_confirmation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut ctx = fixture(&dir.path().canonicalize()?)?;
    let mut missing = vec![];
    for prefix in [COVER, GALLERY] {
        missing.push(ctx.assets.remove_entry(&format!("{prefix}{TO}")).unwrap());
    }
    home::commit_home_replacement(&ctx, TO, FROM)?;
    ctx.assets.extend(missing);
    let path = master_edits::directory(&ctx)?.join("homes/1005.json");
    let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    record.as_object_mut().unwrap().remove("previews");
    fs::write(&path, serde_json::to_vec(&record)?)?;
    assert_eq!(home::recovery::pending(&ctx)?, [TO]);
    verify(&ctx, TO)?;
    assert_eq!(
        master_edits::recover_edits(&mut ctx, false)?.homes_restored,
        1
    );
    verify(&ctx, FROM)?;
    assert!(home::recovery::pending(&ctx)?.is_empty());
    Ok(())
}
