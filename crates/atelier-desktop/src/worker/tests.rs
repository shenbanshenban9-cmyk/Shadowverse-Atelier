use super::*;
use atelier_master::rename;
use std::{io::Read, path::Path, time::Duration};
use WorkerCommand::*;

const MASTER: &[u8] = include_bytes!("../../../../shared/fixtures/generated/master_memory.bytes");
const CARD: i64 = 10734120;

fn game(root: &Path) -> Result<PathBuf> {
    let persistent = root.join("game/Game_Data/Persistent");
    fs::create_dir_all(persistent.join("dat/AB"))?;
    let db = rusqlite::Connection::open(persistent.join("meta"))?;
    db.execute_batch(
        "CREATE TABLE a(i INTEGER,n TEXT,h TEXT,e INTEGER); CREATE TABLE r(f INTEGER,t INTEGER);
        INSERT INTO a VALUES (1,'Master/mastermemory.bytes','ABmaster',0);",
    )?;
    let master = persistent.join("dat/AB/ABmaster");
    fs::write(&master, MASTER)?;
    Ok(master)
}

struct Client {
    worker: Worker,
    state: Snapshot,
    progress: Vec<f32>,
    hidden: bool,
}
impl Client {
    fn start(data: &Path) -> Result<Self> {
        let worker = Worker::spawn(egui::Context::default(), Some(data.to_owned()))?;
        Ok(Self {
            worker,
            state: Snapshot::default(),
            progress: vec![],
            hidden: false,
        })
    }
    fn run(&mut self, command: WorkerCommand) -> Result<Output> {
        self.progress.clear();
        self.worker.commands.send(command)?;
        loop {
            match self.worker.events.recv_timeout(Duration::from_secs(20))? {
                WorkerEvent::State(state) => self.state = state,
                WorkerEvent::Guide { hidden, text } => {
                    self.hidden = hidden;
                    assert!(text.contains("使用指南"));
                }
                WorkerEvent::TransferProgress { percent, label } => {
                    assert!(!label.is_empty());
                    self.progress.push(percent);
                }
                WorkerEvent::Finished(result) => return result.map_err(anyhow::Error::msg),
                _ => {}
            }
        }
    }
    fn transfer(&mut self, action: PackAction, path: Option<PathBuf>) -> Result<()> {
        self.run(TransferPack {
            action,
            scope: PackScope {
                cards: true,
                ..Default::default()
            },
            single_card: None,
            path,
        })?;
        assert_eq!(self.progress.first(), Some(&0.));
        assert_eq!(self.progress.last(), Some(&100.));
        assert!(self.progress.len() >= 3);
        Ok(())
    }
}

#[test]
fn worker_migrates_switches_transfers_and_exports_redacted_diagnostics() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let master = game(&root)?;
    let data = root.join("data");
    let mut client = Client::start(&data)?;
    client.run(Bootstrap)?;
    assert!(!client.state.connected && !client.hidden);
    client.run(SetGuideHidden(true))?;
    assert!(data.join("guide-hidden").is_file());
    client.run(SetGuideHidden(false))?;
    assert!(!data.join("guide-hidden").exists());

    let backup = root.join("backup");
    fs::create_dir_all(data.join("备份/10734120"))?;
    fs::write(data.join("备份/10734120/ABmaster"), MASTER)?;
    fs::write(
        &master,
        rename::rename_card(MASTER, CARD, "自定义卡名", None)?,
    )?;
    client.run(SaveSettings {
        game_path: Some(root.join("game")),
        backup_path: backup.clone(),
    })?;
    assert!(client.state.connected && client.state.counts[0] > 0);
    assert_eq!(fs::read(backup.join("10734120/ABmaster"))?, MASTER);
    assert!(client.state.recovery.legacy_available);
    client.run(ReplayMaster {
        force: false,
        migrate: true,
    })?;
    assert!(client.state.recovery.tracked > 0);
    fs::create_dir_all(data.join("profiles/global"))?;
    fs::write(
        data.join("profiles/global/settings.json"),
        r#"{"gamePath":""}"#,
    )?;
    client.run(SwitchServer(ServerMode::Global))?;
    assert_eq!(client.state.server, ServerMode::Global);
    assert!(!client.state.connected);
    client.run(SwitchServer(ServerMode::Cn))?;
    assert!(client.state.connected);
    let pack = root.join("changes.zip");
    client.transfer(PackAction::Export, Some(pack.clone()))?;
    client.transfer(PackAction::Restore, None)?;
    assert_eq!(fs::read(&master)?, MASTER);
    client.transfer(PackAction::Import, Some(pack))?;
    assert_eq!(rename::card_name(&fs::read(master)?, CARD)?, "自定义卡名");

    let Output::Preview(json) = client.run(LoadDiagnosticPreview)? else {
        panic!("expected preview");
    };
    assert!(!json.contains(&root.display().to_string()));
    let target = root.join("diagnostics.zip");
    client.run(ExportDiagnostics {
        description: "问题 token=private_test".into(),
        min_level: "WARN".into(),
        target_path: target.clone(),
    })?;
    let mut zip = zip::ZipArchive::new(fs::File::open(target)?)?;
    let mut description = String::new();
    zip.by_name("问题描述.txt")?
        .read_to_string(&mut description)?;
    assert!(description.contains("问题") && !description.contains("private_test"));
    Ok(())
}

#[test]
fn bootstrap_reconnects_and_survives_invalid_settings_update() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    game(&root)?;
    let data = root.join("profile");
    fs::create_dir(&data)?;
    fs::write(data.join("guide-hidden"), [])?;
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&serde_json::json!({"gamePath":root.join("game")}))?,
    )?;
    let mut client = Client::start(&data)?;
    client.run(Bootstrap)?;
    assert!(client.state.connected && client.hidden);
    assert!(client
        .run(SaveSettings {
            game_path: Some(root.join("wrong")),
            backup_path: root.join("backup")
        })
        .is_err());
    client.run(ReplayMaster {
        force: false,
        migrate: false,
    })?;
    assert!(client.state.connected);
    Ok(())
}

#[test]
fn card_workflow_tracks_and_restores_edits() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let master = game(&root)?;
    let mut client = Client::start(&root.join("data"))?;
    client.run(Bootstrap)?;
    client.run(SaveSettings {
        game_path: Some(root.join("game")),
        backup_path: root.join("backup"),
    })?;
    let run = |client: &mut Client, command| -> Result<CardOutput> {
        let Output::Card(output) = client.run(command)? else {
            anyhow::bail!("missing card output")
        };
        Ok(*output)
    };
    let CardOutput::Library(data) = run(&mut client, LoadLibrary)? else {
        panic!()
    };
    assert!(data.modified.is_empty());
    assert!(data.cards.iter().any(|c| c.id == CARD));
    let CardOutput::Open(card) = run(&mut client, OpenCard(CARD))? else {
        panic!()
    };
    let (before, default) = *card.fields[&0].as_ref().unwrap();
    assert_eq!(before, default);
    let rename = |restore| RenameCard {
        card_id: CARD,
        name: "新名称".into(),
        restore,
    };
    run(&mut client, rename(false))?;
    assert_eq!(rename::summon_name(&fs::read(&master)?)?, "新名称");
    let mut changed = before;
    changed[2] += 0.125;
    let apply = |before, after| ApplyCardEdits {
        gains: Default::default(),
        cross: false,
        card_id: CARD,
        request: Box::new(CardApplyRequest {
            field: Some(atelier_core::cards::CropEdit {
                before,
                after,
                states: Some(vec![0]),
                compatible: None,
            }),
            ..Default::default()
        }),
    };
    run(&mut client, apply(before, changed))?;
    let CardOutput::Library(data) = run(&mut client, LoadLibrary)? else {
        panic!()
    };
    assert!(data.modified.contains(&CARD));
    assert!(data
        .cards
        .iter()
        .any(|c| c.id == CARD && c.name == "新名称"));
    let CardOutput::Open(reloaded) = run(&mut client, OpenCard(CARD))? else {
        panic!()
    };
    assert_eq!(*reloaded.fields[&0].as_ref().unwrap(), (changed, default));
    assert_eq!(reloaded.original_name, card.original_name);
    assert!(client.run(apply(before, changed)).is_err());
    run(&mut client, rename(true))?;
    run(&mut client, apply(changed, before))?;
    let CardOutput::Library(data) = run(&mut client, LoadLibrary)? else {
        panic!()
    };
    assert!(!data.modified.contains(&CARD));
    Ok(())
}

#[test]
fn cross_import_stages_pending_fields_without_committing_source() -> Result<()> {
    use atelier_master::battle_field::{fields, Target};
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let master = game(&root)?;
    let dest = game(&root.join("other"))?;
    fs::write(root.join("other/game/ShadowverseWB.exe"), [])?;
    let data = root.join("data");
    fs::create_dir_all(data.join("profiles/global"))?;
    fs::write(
        data.join("profiles/global/settings.json"),
        serde_json::to_vec(&serde_json::json!({"gamePath":root.join("other/game")}))?,
    )?;
    let mut client = Client::start(&data)?;
    client.run(Bootstrap)?;
    client.run(SaveSettings {
        game_path: Some(root.join("game")),
        backup_path: root.join("backup"),
    })?;
    let before = fields(MASTER, Target::Card(CARD))?;
    let mut after = before;
    after[2] += 0.125;
    let mut request = CardApplyRequest {
        field: Some(atelier_core::cards::CropEdit {
            before,
            after,
            states: Some(vec![0]),
            compatible: None,
        }),
        ..Default::default()
    };
    let command = |request| ApplyCardEdits {
        card_id: CARD,
        request: Box::new(request),
        gains: Default::default(),
        cross: true,
    };
    request.foils.insert(
        "100".into(),
        atelier_core::foil::FoilAction::DonorArt("102".into()),
    );
    let Output::Card(result) = client.run(command(request.clone()))? else {
        panic!()
    };
    assert!(matches!(*result,CardOutput::MissingFoils{cross:true,arts} if arts==["100"]));
    assert_eq!(fs::read(&dest)?, MASTER);
    request.foils.clear();
    client.run(command(request))?;
    assert_eq!(fields(&fs::read(dest)?, Target::Card(CARD))?, after);
    assert_eq!(fs::read(master)?, MASTER);
    assert!(!root.join("backup/10734120/ABmaster").exists());
    Ok(())
}

#[test]
fn worker_replaces_and_restores_a_single_voice() -> Result<()> {
    use atelier_audio::pck;
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let master = game(&root)?;
    let persistent = master.ancestors().nth(3).unwrap();
    let cards = atelier_master::catalog::load_catalog(MASTER)?;
    let card = cards.iter().find(|c| c.id == CARD).unwrap();
    let voice = if card.voice.is_empty() {
        format!("dx_{CARD}")
    } else {
        card.voice.clone()
    };
    let db = rusqlite::Connection::open(persistent.join("meta"))?;
    db.execute(
        "INSERT INTO a VALUES (2,?1,'ABvoice',0)",
        [format!("sound/Windows/d/Japanese(JP)/{voice}.pck")],
    )?;
    drop(db);
    let sample = include_bytes!("../../../../shared/fixtures/generated/voice_sample.pck");
    let pack = persistent.join("dat/AB/ABvoice");
    fs::write(&pack, sample)?;
    let mut client = Client::start(&root.join("data"))?;
    client.run(Bootstrap)?;
    client.run(SaveSettings {
        game_path: Some(root.join("game")),
        backup_path: root.join("backup"),
    })?;
    let Output::Card(output) = client.run(OpenCard(CARD))? else {
        panic!()
    };
    let CardOutput::Open(data) = *output else {
        panic!()
    };
    let (index, key) = data
        .slots
        .iter()
        .enumerate()
        .find_map(|(i, s)| Some((i, s.media_key?)))
        .unwrap();
    let original = pck::media_slots(sample)?;
    let mut replacement = original[&key].clone();
    *replacement.last_mut().unwrap() ^= 1;
    let path = root.join("voice.WEM");
    let convert = || ConvertVoiceWav {
        card_id: CARD,
        slot_index: index,
        wav_path: path.clone(),
    };
    fs::write(&path, b"no audio")?;
    assert!(client.run(convert()).is_err());
    fs::write(&path, &replacement)?;
    for (command, expected) in [
        (convert(), replacement),
        (
            RestoreVoice {
                card_id: CARD,
                slot_index: index,
            },
            original[&key].clone(),
        ),
    ] {
        let Output::Card(output) = client.run(command)? else {
            panic!()
        };
        let CardOutput::Voices(mut slots) = *output else {
            panic!()
        };
        let (n, wem) = slots.pop().unwrap();
        assert_eq!(n, index);
        assert_eq!(wem, expected);
        client.run(ApplyCardEdits {
            gains: Default::default(),
            cross: false,
            card_id: CARD,
            request: Box::new(CardApplyRequest {
                voices: [(key, wem)].into(),
                ..Default::default()
            }),
        })?;
        let mut expected_pack = original.clone();
        expected_pack.insert(key, expected);
        assert_eq!(pck::media_slots(&fs::read(&pack)?)?, expected_pack);
    }
    Ok(())
}

#[test]
fn worker_round_trips_stages_and_homes() -> Result<()> {
    use atelier_core::stages::StageRecipe;
    use atelier_master::crypto::decrypt_bytes;
    use md5::Digest;
    use std::collections::BTreeMap;
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let master = game(&root)?;
    let persistent = master.ancestors().nth(3).unwrap();
    let db = rusqlite::Connection::open(persistent.join("meta"))?;
    let key = Assets::discover(Some(root.join("data")))?.key()?;
    let mut paths = BTreeMap::new();
    let mut archive =
        zip::ZipArchive::new(io::Cursor::new(include_bytes!("../../tests/workshop.zip")))?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let name = file.name().to_owned();
        let mut bytes = vec![];
        file.read_to_end(&mut bytes)?;
        if name == atelier_core::context::MASTER {
            fs::write(&master, bytes)?;
            continue;
        }
        if !name.ends_with(".pck") {
            bytes = decrypt_bytes(&bytes, &key, 7)?;
        }
        // Recovery identifies official home art by its on-disk content ID.
        let hash = if name.starts_with("Prefabs/UI/HomeIllustration/hi_") {
            data_encoding::BASE32_NOPAD.encode(&md5::Md5::digest(&bytes))
        } else {
            format!("ABworkshop{i}")
        };
        db.execute(
            "INSERT INTO a VALUES (?1,?2,?3,7)",
            rusqlite::params![i + 1, name, hash],
        )?;
        let folder = persistent.join("dat").join(&hash[..2]);
        fs::create_dir_all(&folder)?;
        let path = folder.join(hash);
        fs::write(&path, bytes)?;
        paths.insert(name, path);
    }
    // Reuse the fixture's inline RGBA32 texture to make two distinct catalog assets.
    for (i, (name, width, height)) in [
        ("UI/Home/utx_pict_Illustration_1005", 440, 268),
        (
            "UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_1005",
            640,
            360,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        use atelier_unity::{BundleArchive, BundleCompression, SerializedFile};
        let mut raw = vec![];
        archive
            .by_name("UI/BattleStage/utx_pict_stage_101")?
            .read_to_end(&mut raw)?;
        let mut bundle = BundleArchive::parse(&raw)?;
        let cab = &mut bundle.files[0];
        let mut file = SerializedFile::parse(&cab.data)?;
        let mut texture = file.read_tree(7)?;
        texture
            .get_mut("m_Name")?
            .set_str(name.rsplit('/').next().unwrap())?;
        texture.get_mut("m_Width")?.set_i64(width)?;
        texture.get_mut("m_Height")?.set_i64(height)?;
        texture
            .get_mut("image data")?
            .set_bytes(vec![255; (width * height * 4) as usize])?;
        file.save_tree(7, &texture)?;
        cab.data = file.encode()?;
        let hash = format!("ABhome{i}");
        db.execute(
            "INSERT INTO a VALUES (?1,?2,?3,7)",
            rusqlite::params![archive.len() + i + 1, name, hash],
        )?;
        let bytes = bundle.encode(BundleCompression::Lz4)?;
        fs::write(
            persistent.join("dat/AB").join(hash),
            decrypt_bytes(&bytes, &key, 7)?,
        )?;
    }
    for (parent, child) in [
        ("Prefabs/UI/HomeIllustration/hi_900005", "Home/Link"),
        ("Home/Link", "Home/Textures"),
    ] {
        db.execute(
            "INSERT INTO r SELECT p.i,c.i FROM a p, a c WHERE p.n=?1 AND c.n=?2",
            [parent, child],
        )?;
    }
    drop(db);
    let mut client = Client::start(&root.join("data"))?;
    client.run(Bootstrap)?;
    client.run(SaveSettings {
        game_path: Some(root.join("game")),
        backup_path: root.join("backup"),
    })?;
    let Output::Stages(list) = client.run(LoadStages)? else {
        panic!()
    };
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, 101);
    assert!(!list[0].has_backup);
    assert!(client.worker.try_image(1, LoadStageCover(101)));
    assert!(matches!(
        client.worker.events.recv_timeout(Duration::from_secs(5))?,
        WorkerEvent::Cover(1, CoverKey::Stage(101), Some(_))
    ));
    let open = |c: &mut Client| -> Result<Box<OpenedStage>> {
        let Output::Stage(details) = c.run(OpenStage(101))? else {
            panic!()
        };
        Ok(details)
    };
    let before = open(&mut client)?;
    assert_eq!(before.current, Some((32, 18)));
    assert_eq!(before.original, before.current);
    assert!(before.auto_fix && before.recipe.is_none());
    let scene = &paths["Scenes/BGb00101_Reduction"];
    let original = fs::read(scene)?;
    client.run(ApplyStage {
        stage: 101,
        image_png: vec![],
        recipe: Some(StageRecipe {
            zoom: 1.45,
            white: 25.,
            max_face_size: Some(32),
            ..Default::default()
        }),
    })?;
    assert_ne!(fs::read(scene)?, original);
    let changed = open(&mut client)?;
    assert!(changed.status.has_backup && changed.status.modified);
    assert_eq!(changed.recipe.unwrap().white, 25.);
    fs::write(scene, b"changed externally")?;
    assert!(open(&mut client)?.recipe.is_none());
    client.run(RestoreStage(101))?;
    assert_eq!(fs::read(scene)?, original);
    let restored = open(&mut client)?;
    assert!(restored.status.has_backup && !restored.status.modified && restored.recipe.is_none());

    let homes = |c: &mut Client| -> Result<Vec<home::HomeEntry>> {
        let Output::Homes(entries) = c.run(LoadHomes)? else {
            panic!()
        };
        Ok(entries)
    };
    let entries = homes(&mut client)?;
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .all(|h| h.has_voice && h.available && !h.modified));
    let files = [
        &master,
        &paths["Prefabs/UI/HomeIllustration/hi_1005"],
        &paths["sound/Windows/d/Japanese(JP)/dx_home_1005.pck"],
    ];
    let read_files = || files.iter().map(fs::read).collect::<io::Result<Vec<_>>>();
    let before = read_files()?;
    let Output::HomeChanged(report) = client.run(ApplyHome {
        target: 1005,
        donor: 900005,
    })?
    else {
        panic!()
    };
    assert!(report.contains("语音 1 条") && report.contains("台词已更新"));
    assert!(read_files()?.iter().zip(&before).all(|(a, b)| a != b));
    assert!(homes(&mut client)?[0].modified);
    let id = 1005;
    for (expected_key, size) in [
        (CoverKey::HomeCover(id), [440, 268]),
        (CoverKey::HomePreview { id, original: true }, [640, 360]),
        (
            CoverKey::HomePreview {
                id,
                original: false,
            },
            [128, 128],
        ),
        (
            CoverKey::HomePreview {
                id: 900005,
                original: true,
            },
            [128, 128],
        ),
    ] {
        assert!(client.worker.try_image(2, expected_key.command()));
        let WorkerEvent::Cover(2, key, Some(image)) =
            client.worker.events.recv_timeout(Duration::from_secs(5))?
        else {
            panic!("missing {expected_key:?}")
        };
        assert_eq!(key, expected_key);
        assert_eq!(image.size, size);
    }
    client.run(RestoreHome(1005))?;
    assert!(!homes(&mut client)?[0].modified);
    assert_eq!(read_files()?, before);
    Ok(())
}

#[test]
fn permission_error_suggests_closing_game() {
    let error = io::Error::from(io::ErrorKind::PermissionDenied);
    assert!(error_message(&error.into()).contains("关闭游戏客户端"));
}
