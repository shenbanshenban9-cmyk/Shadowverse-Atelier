//! Private, profile-local card history. Only canonical owner and version IDs
//! are accepted from the UI. Each revision is a self-contained paused archive.
use super::*;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const MAX_DATA: u64 = 4 << 20;

fn checked(path: PathBuf) -> Result<PathBuf> {
    reject_links(&path)?;
    Ok(path)
}

fn directory(ctx: &AtelierContext, key: &str) -> Result<PathBuf> {
    ensure!(id(key, "").is_some_and(|n| n > 0), "无效卡牌编号");
    checked(ctx.data_dir.join("mod-versions").join(key))
}

fn valid_version(s: &str) -> bool {
    s.len() == 20 && s.bytes().all(|c| c.is_ascii_digit())
}

fn version_path(ctx: &AtelierContext, key: &str, version: &str) -> Result<PathBuf> {
    ensure!(valid_version(version), "无效的本地版本");
    checked(directory(ctx, key)?.join(format!("{version}.zip")))
}

fn member_id(entry: &fs::DirEntry) -> Result<Option<String>> {
    if !entry.file_type()?.is_file() {
        return Ok(None);
    }
    Ok(entry
        .file_name()
        .to_str()
        .and_then(|name| name.strip_suffix(".zip"))
        .filter(|s| valid_version(s))
        .map(str::to_owned))
}

fn members(dir: &Path) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    if dir.try_exists()? {
        for entry in fs::read_dir(dir)? {
            if let Some(id) = member_id(&entry?)? {
                ids.push(id);
            }
        }
    }
    ids.sort_unstable_by(|a, b| b.cmp(a));
    Ok(ids)
}

fn info(ctx: &AtelierContext, key: &str, path: &Path) -> Result<Value> {
    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    let mut row: Value = serde_json::from_reader(zip.by_name("item.json")?.take(65536))?;
    ensure!(
        row["server"] == json!(ctx.server)
            && row["key"] == key
            && row["group"] == "cards"
            && row["id"].as_u64() == Some(key.parse()?),
        "本地版本的区服或卡牌不符"
    );
    row["hasCover"] = json!(zip.index_for_name("cover.png").is_some());
    Ok(row)
}

pub fn preview(ctx: &AtelierContext, key: &str, version: &str) -> Result<Vec<u8>> {
    let path = version_path(ctx, key, version)?;
    info(ctx, key, &path)?;
    suspended::preview_file(&path)
}

fn previous_path(ctx: &AtelierContext, key: &str) -> Result<PathBuf> {
    checked(directory(ctx, key)?.join("previous"))
}

fn previous(ctx: &AtelierContext, key: &str) -> Result<String> {
    let path = previous_path(ctx, key)?;
    if path.try_exists()? && path.metadata()?.len() == 20 {
        let s = fs::read_to_string(path)?;
        if valid_version(&s) && version_path(ctx, key, &s)?.is_file() {
            return Ok(s);
        }
    }
    Ok(String::new())
}

fn versions(ctx: &AtelierContext, key: &str) -> Result<Value> {
    let mut list = Vec::new();
    for version in members(&directory(ctx, key)?)? {
        let path = version_path(ctx, key, &version)?;
        let entry = info(ctx, key, &path);
        let damaged = entry.is_err();
        let row = entry.unwrap_or_default();
        let cover = if row["hasCover"] == true {
            format!("mod-version-cover?key={key}&version={version}")
        } else {
            String::new()
        };
        let name = if damaged {
            "版本已损坏"
        } else {
            row["versionName"].as_str().unwrap_or("本地存档")
        };
        // Twenty decimal digits can overflow u64 nanoseconds. Convert after
        // dividing so one unusual filename cannot hide all of a card's history.
        let time = (version.parse::<u128>()? / 1_000_000) as u64;
        list.push(json!({"id":version,"name":name,"time":time,
            "bytes":path.metadata()?.len(),"cover":cover,"tags":row["tags"].as_array().cloned().unwrap_or_default(),
            "damaged":damaged,"automatic":row["automatic"]==true}));
    }
    Ok(json!({"ok":true,"versions":list,"previousId":previous(ctx,key)?}))
}

fn archive_dirs(ctx: &AtelierContext) -> Result<Vec<(String, PathBuf)>> {
    let parent = checked(ctx.data_dir.join("mod-versions"))?;
    let mut dirs = Vec::new();
    if parent.try_exists()? {
        for item in fs::read_dir(parent)? {
            let item = item?;
            let key = item.file_name().to_string_lossy().into_owned();
            if !item.file_type()?.is_dir() || !id(&key, "").is_some_and(|n| n > 0) {
                continue;
            }
            dirs.push((key, checked(item.path())?));
        }
    }
    Ok(dirs)
}

fn archived(ctx: &AtelierContext) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for (key, dir) in archive_dirs(ctx)? {
        let ids = members(&dir)?;
        if let Some(ver) = ids.first() {
            let path = checked(dir.join(format!("{ver}.zip")))?;
            let name = info(ctx, &key, &path)
                .ok()
                .and_then(|row| row["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| key.clone());
            rows.push(json!({"key":key,"name":name,"id":key.parse::<u32>()?,"group":"cards","count":ids.len()}));
        }
    }
    Ok(rows)
}

// Hash this card's effective edits only. Restoring a later version may leave
// more pristine backup files behind, and the master contains unrelated cards.
fn fingerprint(
    ctx: &AtelierContext,
    key: &str,
    records: &[Record],
    ledger: &Value,
) -> Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(&ledger)?);
    for r in records {
        let path = &asset(ctx, &r.name)?.path;
        if r.name == MASTER {
            let old = fs::read(&r.backup)?;
            let current = fs::read(path)?;
            for entry in master_edits::differences(ctx, key, &old, &current)? {
                hasher.update(serde_json::to_vec(&(entry.kind, entry.group, entry.after))?);
            }
        } else {
            let current = crate::transaction::fingerprint(path)?;
            if path.metadata()?.len() == r.backup.metadata()?.len()
                && current == crate::transaction::fingerprint(&r.backup)?
            {
                continue;
            }
            hasher.update(r.name.as_bytes());
            hasher.update(current);
        }
    }
    Ok(hex::encode(hasher.finalize()))
}

fn save_active(
    ctx: &AtelierContext,
    key: &str,
    title: &str,
    automatic: bool,
) -> Result<Option<String>> {
    let dir = directory(ctx, key)?;
    let Some((modified, tags)) = installed(ctx, Some(key))?.remove(key) else {
        return Ok(None);
    };
    let (index, card) = ctx
        .cards
        .iter()
        .enumerate()
        .find(|(_, c)| c.id.to_string() == key)
        .context("当前游戏缺少对应卡牌")?;
    let records = owner_records(ctx, [key.to_owned()], None, false)?;
    let ledger = workshop_install::snapshot(ctx, key)?;
    let fingerprint = fingerprint(ctx, key, &records, &ledger)?;
    // Never recycle a user-named or preset-referenced version as the automatic
    // rollback slot. Repeated saves of the same name and contents reuse one file.
    for version in members(&dir)? {
        let path = version_path(ctx, key, &version)?;
        if let Ok(row) = info(ctx, key, &path) {
            if row["automatic"] == automatic
                && row["versionName"] == title
                && row["fingerprint"] == fingerprint
            {
                if suspended::verify(&path).is_ok() {
                    return Ok(Some(version));
                }
            }
        }
    }
    let row = json!({"id":card.id,"index":index,"key":key,"group":"cards","server":ctx.server,
        "name":card.name,"art":card.art,"tags":tags,"modified":modified,"versionName":title,
        "installed":ledger,"automatic":automatic,"fingerprint":fingerprint});
    let cover = suspended::cover(ctx, &row).unwrap_or_default();
    let version = new_version()?;
    let path = version_path(ctx, key, &version)?;
    fs::create_dir_all(&dir)?;
    export::write_paused(ctx, records, &path, &row, &cover)?;
    suspended::verify(&path)?;
    Ok(Some(version))
}

fn new_version() -> Result<String> {
    Ok(format!(
        "{:020}",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ))
}

fn save_paused(ctx: &AtelierContext, key: &str, title: &str, automatic: bool) -> Result<String> {
    let source = suspended::location(ctx, key)?;
    let mut row = info(ctx, key, &source)?;
    row["versionName"] = json!(title);
    row["automatic"] = json!(automatic);
    if row.get("installed").is_none() {
        row["installed"] = workshop_install::snapshot(ctx, key)?;
    }
    let dir = directory(ctx, key)?;
    fs::create_dir_all(dir)?;
    let version = new_version()?;
    let dest = version_path(ctx, key, &version)?;
    let tmp = crate::transaction::sibling(&dest)?;
    let mut out = ZipWriter::new(tmp.reopen()?);
    let mut zip = ZipArchive::new(fs::File::open(&source)?)?;
    for i in 0..zip.len() {
        let file = zip.by_index(i)?;
        if file.name() != "item.json" {
            out.raw_copy_file(file)?;
        }
    }
    out.start_file("item.json", SimpleFileOptions::default())?;
    serde_json::to_writer(&mut out, &row)?;
    out.finish()?.sync_all()?;
    suspended::verify(tmp.path())?;
    tmp.persist_noclobber(dest)?;
    Ok(version)
}

// A paused ZIP contains the old game's binary resources. Never bypass resume's
// baseline checks. Keep the snapshot in history so a fresh import can proceed.
fn archive_paused(ctx: &AtelierContext, key: &str, req: &Value) -> Result<Value> {
    ensure!(ctx.persistent.is_some(), "请先连接游戏");
    ensure!(req["server"] == json!(ctx.server), "当前区服已变化，请刷新");
    let source = suspended::location(ctx, key)?;
    let fingerprint = crate::transaction::fingerprint(&source)?;
    let row = info(ctx, key, &source)?;
    ensure!(req["modified"] == row["modified"], "停用记录已变化，请刷新");
    let active = ctx.cards.iter().any(|c| c.id.to_string() == key)
        && installed(ctx, Some(key))?.contains_key(key);
    let version = save_paused(ctx, key, "归档 · 停用版本", false)?;
    ensure!(
        crate::transaction::fingerprint(&source)? == fingerprint,
        "停用记录已变化，已保留原文件，请刷新"
    );
    // A newer active mod owns the ledger when both appear in the manager.
    if !active {
        let scratch = tempfile::tempdir_in(&ctx.data_dir)?;
        let mut tx = Transaction::new(scratch.path());
        workshop_install::forget(ctx, &mut tx, &BTreeSet::from([key.to_owned()]))?;
        tx.commit(|_| {})?;
    }
    fs::remove_file(source).context("已保存到卡牌版本，停用记录清理失败，请刷新")?;
    Ok(json!({"ok":true,"id":version}))
}

// Called under the profile operation lock after staging succeeded. The restore
// pointer changes in the same transaction as game files and the workshop ledger.
pub(crate) fn capture_before(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    key: &str,
    switch: bool,
) -> Result<bool> {
    if !id(key, "").is_some_and(|n| n > 0) {
        return Ok(false);
    }
    let active = save_active(ctx, key, "自动保存 · 替换前", true)?;
    let paused = suspended::location(ctx, key)?;
    let saved = if switch && paused.is_file() {
        let stored = save_paused(ctx, key, "自动保存 · 停用版本", true)?;
        active.or(Some(stored))
    } else {
        active
    };
    if let Some(version) = saved {
        tx.put(previous_path(ctx, key)?, version.into_bytes())?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn request(ctx: &mut AtelierContext, req: &Value) -> Result<Value> {
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let config = checked(ctx.data_dir.join("mod-library.json"))?;
    let action = req["action"].as_str().context("缺少版本操作")?;
    match action {
        "read" => {
            let data: Value = if config.try_exists()? {
                ensure!(config.metadata()?.len() <= MAX_DATA, "方案及分组配置过大");
                serde_json::from_slice(&fs::read(config)?)?
            } else {
                json!({})
            };
            ensure!(data.is_object(), "方案及分组配置格式错误");
            return Ok(json!({"ok":true,"data":data,"archived":archived(ctx)?}));
        }
        "write" => {
            ensure!(req["data"].is_object(), "方案及分组配置格式错误");
            let data = serde_json::to_vec(&req["data"])?;
            ensure!(
                data.len() as u64 <= MAX_DATA,
                "方案及分组配置不能超过 4 MiB"
            );
            crate::transaction::atomic_write(&config, &data)?;
            return Ok(json!({"ok":true}));
        }
        "stats" => return stats(ctx),
        _ => {}
    }
    let key = req["key"].as_str().context("缺少卡牌编号")?;
    directory(ctx, key)?;
    if action == "versions" {
        return versions(ctx, key);
    }
    if action == "archive-paused" {
        return archive_paused(ctx, key, req);
    }
    if action == "save" {
        let title = req["name"].as_str().unwrap_or("").trim();
        let title = if title.is_empty() {
            "手动保存"
        } else {
            title
        };
        ensure!(
            title.chars().count() <= 128 && !title.chars().any(char::is_control),
            "版本名称无效"
        );
        let id = if req["paused"] == true {
            save_paused(ctx, key, title, false)?
        } else {
            save_active(ctx, key, title, false)?.context("该卡牌尚无已启用的改动")?
        };
        return Ok(json!({"ok":true,"id":id}));
    }
    let version = req["id"].as_str().context("缺少版本编号")?;
    let path = version_path(ctx, key, version)?;
    match action {
        "switch" => {
            ensure!(ctx.persistent.is_some(), "请先连接游戏");
            let row = info(ctx, key, &path)?;
            let paused = suspended::location(ctx, key)?;
            if !paused.try_exists()? && row["fingerprint"].is_string() {
                let records = owner_records(ctx, [key.to_owned()], None, false)?;
                let ledger = workshop_install::snapshot(ctx, key)?;
                if row["fingerprint"] == fingerprint(ctx, key, &records, &ledger)? {
                    return Ok(json!({"ok":true,"unchanged":true}));
                }
            }
            suspended::verify(&path)?;
            import::resume_inner(ctx, &path, key, Some(&row))?;
            if paused.is_file() {
                fs::remove_file(paused).context("版本已切换，旧停用记录清理失败，请刷新")?;
            }
        }
        "remove" => {
            ensure!(path.is_file(), "版本不存在");
            fs::remove_file(path)?;
        }
        _ => bail!("未知版本操作"),
    }
    Ok(json!({"ok":true}))
}

fn cache_bytes(path: &Path) -> Result<u64> {
    if !path.try_exists()? || reject_links(path).is_err() || !path.is_dir() {
        return Ok(0);
    }
    let mut total = 0;
    for file in fs::read_dir(path)? {
        let file = file?;
        let kind = file.file_type()?;
        if kind.is_dir() {
            total += cache_bytes(&file.path())?;
        } else if kind.is_file() {
            total += file.metadata()?.len();
        }
    }
    Ok(total)
}

fn valid_owner(key: &str) -> bool {
    ["", "战场-", "主界面-", "主战者-"]
        .iter()
        .any(|prefix| id(key, prefix).is_some_and(|n| n > 0))
}

#[derive(Default)]
struct Usage {
    bytes: u64,
    backup: u64,
    versions: u64,
}

fn stats(ctx: &AtelierContext) -> Result<Value> {
    let mut items = BTreeMap::<String, Usage>::new();
    let mut identities = HashSet::new();
    let mut backup_total = 0;
    let mut active = HashSet::new();
    // Local backups, archives and caches remain available without a game path.
    let connected = ctx.persistent.is_some();
    let lookup: BTreeMap<_, _> = ctx
        .assets
        .iter()
        .filter(|_| connected)
        .filter_map(|(name, a)| Some((a.path.file_name()?, (name, &a.path))))
        .collect();
    let edits = if connected {
        master_edits::read_state(ctx)?.entries
    } else {
        BTreeMap::new()
    };
    for root in ctx.backup_roots() {
        if !root.is_dir() || reject_links(&root).is_err() {
            continue;
        }
        for folder in fs::read_dir(root)? {
            let folder = folder?;
            let key = folder.file_name().to_string_lossy().into_owned();
            if !valid_owner(&key)
                || !folder.file_type()?.is_dir()
                || reject_links(&folder.path()).is_err()
            {
                continue;
            }
            for file in fs::read_dir(folder.path())? {
                let file = file?;
                if !file.file_type()?.is_file() {
                    continue;
                }
                let path = file.path();
                let bytes = file.metadata()?.len();
                let usage = items.entry(key.clone()).or_default();
                usage.backup += bytes;
                // Deduplicated original files may be hard-linked by the backup manager.
                if identities.insert(same_file::Handle::from_path(&path)?) {
                    backup_total += bytes;
                }
                let Some(&(name, target)) = lookup.get(file.file_name().as_os_str()) else {
                    continue;
                };
                if !target.is_file() || !active.insert((key.clone(), target)) {
                    continue;
                }
                if name == MASTER {
                    // The shared game table is not a separate copy for each MOD.
                    for edit in edits.values().filter(|e| e.owner == key) {
                        usage.bytes += serde_json::to_vec(edit)?.len() as u64;
                    }
                } else if !crate::transaction::files_equal(target, &path)? {
                    usage.bytes += target.metadata()?.len();
                }
            }
        }
    }
    let disabled = checked(ctx.data_dir.join("disabled-mods"))?;
    if disabled.try_exists()? {
        for entry in fs::read_dir(disabled)? {
            let file = entry?;
            if !file.file_type()?.is_file() {
                continue;
            }
            if let Some(key) = file
                .file_name()
                .to_str()
                .and_then(|s| s.strip_suffix(".zip"))
                .filter(|s| valid_owner(s))
            {
                items.entry(key.to_owned()).or_default().bytes += file.metadata()?.len();
            }
        }
    }
    // Usage needs directory metadata only. Do not open the newest ZIP for
    // every card or rescan the history folders to get their sizes.
    for (key, dir) in archive_dirs(ctx)? {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if member_id(&entry)?.is_some() {
                items.entry(key.clone()).or_default().versions += entry.metadata()?.len();
            }
        }
    }
    let mut cache = cache_bytes(&ctx.data_dir.join("cache"))?;
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|_| !cfg!(test)) {
        let profile = PathBuf::from(local).join("Shadowverse-Atelier/workshop");
        for dir in ["workshop-thumbs-v1", "requests-v1"] {
            cache += cache_bytes(&profile.join(dir)).unwrap_or_default();
        }
    }
    let rows=items.into_iter().map(|(key,usage)|json!({"key":key,"bytes":usage.bytes,"backup":usage.backup,"versions":usage.versions})).collect::<Vec<_>>();
    Ok(
        json!({"ok":true,"items":rows,"backupTotal":backup_total,"cache":cache,"connected":connected}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use atelier_master::index::Asset;
    const SAMPLE: &[u8] =
        include_bytes!("../../../../shared/fixtures/generated/master_memory.bytes");

    #[test]
    fn disconnected_stats_include_local_storage() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), vec![])?;
        ctx.persistent = None;
        ctx.settings.path = tmp.path().join("backup");
        let paused = ctx.data_dir.join("disabled-mods");
        let cache = ctx.data_dir.join("cache");
        fs::create_dir_all(&paused)?;
        fs::create_dir_all(&cache)?;
        fs::write(paused.join("10734120.zip"), b"test")?;
        fs::write(cache.join("preview"), b"cache")?;
        let disk = request(&mut ctx, &json!({"action":"stats"}))?;
        assert_eq!(disk["connected"], false);
        assert_eq!(disk["items"][0]["bytes"], 4);
        assert_eq!(disk["cache"], 5);
        Ok(())
    }

    #[test]
    fn archived_rows_survive_deactivation_and_invalid_versions_never_replace_game_files(
    ) -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), vec![])?;
        fs::create_dir_all(&ctx.data_dir)?;
        ctx.settings.path = tmp.path().join("backup");
        ctx.persistent = Some(tmp.path().join("game"));
        fs::create_dir_all(tmp.path().join("game"))?;
        let master = tmp.path().join("master");
        fs::write(&master, SAMPLE)?;
        ctx.assets.insert(
            MASTER.into(),
            Asset {
                path: master.clone(),
                seed: 0,
            },
        );
        ctx.cards = load_catalog(SAMPLE)?;
        let key = "10734120";
        cards::rename_card_and_commit(&mut ctx, 10734120, "存档前", false)?;
        let saved = request(
            &mut ctx,
            &json!({"action":"save","key":key,"name":"方案 1"}),
        )?;
        let row = json!({"name":"存档前","key":key,"id":10734120,"tags":["卡名"],"group":"cards","art":"107341200"});
        suspended::change(&mut ctx, key, "disable", Some(&row))?;
        let paused = request(
            &mut ctx,
            &json!({"action":"save","key":key,"name":"停用存档","paused":true}),
        )?;
        assert!(suspended::location(&ctx, key)?.is_file());
        let state = request(&mut ctx, &json!({"action":"read"}))?;
        assert_eq!(state["archived"][0]["count"], 2);
        request(
            &mut ctx,
            &json!({"action":"switch","key":key,"id":saved["id"]}),
        )?;
        assert!(!suspended::location(&ctx, key)?.exists());
        let previous = previous(&ctx, key)?;
        assert!(!previous.is_empty());
        let list = versions(&ctx, key)?;
        let same = request(
            &mut ctx,
            &json!({"action":"switch","key":key,"id":saved["id"]}),
        )?;
        assert_eq!(same["unchanged"], true);
        assert_eq!(versions(&ctx, key)?, list);
        let bytes = fs::read(&master)?;
        assert_eq!(rename::card_name(&bytes, 10734120)?, "存档前");
        let path = version_path(&ctx, key, paused["id"].as_str().unwrap())?;
        fs::write(path, b"broken")?;
        assert!(request(
            &mut ctx,
            &json!({"action":"switch","key":key,"id":paused["id"]})
        )
        .is_err());
        assert_eq!(fs::read(master)?, bytes);
        request(
            &mut ctx,
            &json!({"action":"remove","key":key,"id":previous}),
        )?;
        assert_eq!(versions(&ctx, key)?["previousId"], "");
        let disk = stats(&ctx)?;
        assert!(disk["items"][0]["versions"].as_u64().unwrap() > 0);
        assert!(disk["items"][0]["bytes"].as_u64().unwrap() > 0);
        assert!(disk["backupTotal"].as_u64().unwrap() > 0);
        Ok(())
    }
}
