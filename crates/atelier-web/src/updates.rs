use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use image::{codecs::webp::WebPDecoder, ImageDecoder};
use serde_json::{json, Map, Value};
use std::{
    fs,
    io::{BufRead, Cursor, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

const KEY: &str = "a3e6f3c6ea0a9d05fa032ae0544e9e371782c818c9b071d925e4a8f6c8f0d7cc";
const URL: &str = "https://raw.githubusercontent.com/shenbanshenban9-cmyk/Shadowverse-Atelier/main/updates/windows/stable.json";
const DEFAULT_TINT: &str = "#e8edf6";
const LIMIT: usize = 6 * 1024 * 1024;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn verify(packet: &Value, fresh: bool) -> Result<Value> {
    if packet.is_null() {
        ensure!(!fresh, "更新包为空");
        return Ok(json!({}));
    }
    let data = STANDARD.decode(packet["data"].as_str().context("缺少更新数据")?)?;
    ensure!(data.len() <= 4 * 1024 * 1024, "更新包过大");
    let signature = hex::decode(packet["signature"].as_str().context("缺少签名")?)?;
    let key = VerifyingKey::from_bytes(&hex::decode(KEY)?.try_into().expect("32-byte update key"))?;
    key.verify_strict(&data, &Signature::from_slice(&signature)?)?;
    let manifest: Value = serde_json::from_slice(&data)?;
    ensure!(
        manifest["schema"] == 1 && manifest["api"] == 1 && manifest["platform"] == "windows",
        "需要更新工坊核心"
    );
    let sequence = manifest["sequence"].as_u64().context("无效版本")?;
    let expires = manifest["expires"].as_i64().context("无效有效期")?;
    ensure!((1..(1 << 31)).contains(&sequence), "无效版本");
    ensure!(
        !fresh || u64::try_from(expires).is_ok_and(|expires| expires > now()),
        "资源包已过期"
    );
    let fields = [
        "schema", "api", "platform", "sequence", "expires", "note", "tint", "covers", "packs",
    ];
    ensure!(
        manifest
            .as_object()
            .context("无效更新格式")?
            .keys()
            .all(|key| fields.contains(&key.as_str())),
        "不支持的字段"
    );
    ensure!(
        manifest["note"]
            .as_str()
            .is_some_and(|s| s.chars().count() <= 160),
        "说明过长"
    );
    let tint = manifest
        .get("tint")
        .map_or(Some(DEFAULT_TINT), Value::as_str)
        .context("无效背景色")?
        .as_bytes();
    ensure!(
        tint.len() == 7
            && tint[0] == b'#'
            && tint[1..].iter().enumerate().all(|(i, b)| {
                b.is_ascii_hexdigit()
                    && (i % 2 != 0 || matches!(b.to_ascii_lowercase(), b'd'..=b'f'))
            }),
        "无效背景色"
    );
    if let Some(packs) = manifest.get("packs") {
        for (server, labels) in packs.as_object().context("无效卡包列表")? {
            ensure!(
                matches!(server.as_str(), "cn" | "intl" | "global"),
                "未知区服"
            );
            for (id, label) in labels.as_object().context("无效卡包列表")? {
                ensure!(
                    id.len() == 5 && id.starts_with('1') && id.bytes().all(|b| b.is_ascii_digit()),
                    "无效卡包编号"
                );
                ensure!(
                    label
                        .as_str()
                        .is_some_and(|s| (1..=32).contains(&s.chars().count()) && s != "衍生物"),
                    "卡包显示名称错误"
                );
            }
        }
    }
    if let Some(covers) = manifest.get("covers") {
        for (name, cover) in covers.as_object().context("无效封面列表")? {
            ensure!(
                matches!(name.as_str(), "tile0.webp" | "tile1.webp" | "tile2.webp"),
                "非法封面"
            );
            let decoder = WebPDecoder::new(Cursor::new(
                STANDARD.decode(cover.as_str().context("无效封面")?)?,
            ))?;
            let (width, height) = decoder.dimensions();
            ensure!(
                width <= 2048 && height <= 2048 && !decoder.has_animation(),
                "封面尺寸超限"
            );
            let mut decoded = vec![0; usize::try_from(decoder.total_bytes())?];
            decoder.read_image(&mut decoded)?;
        }
    }
    Ok(manifest)
}

#[path = "program_update.rs"]
mod program_update;

#[derive(Clone)]
struct ProgramUpdate {
    version: String,
    url: String,
    notes: String,
    size: u64,
    sha256: Option<String>,
}

pub(crate) struct Updates {
    file: PathBuf,
    state: Map<String, Value>,
    pub(crate) active: Value,
    candidate: Value,
    warning: &'static str,
    check_ticket: u64,
    launch_checked: bool,
    release: Option<ProgramUpdate>,
    transfer: program_update::Transfer,
}

impl Updates {
    pub(crate) fn open(root: &Path) -> Self {
        let file = root.join("pc-resources-v1.json");
        let mut warning = "";
        let mut state: Map<String, Value> = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                warning = "本地更新记录损坏，已使用内置资源";
                Map::new()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Map::new(),
            Err(_) => {
                warning = "本地更新记录损坏，已使用内置资源";
                Map::new()
            }
        };
        let active =
            verify(state.get("current").unwrap_or(&Value::Null), false).unwrap_or_else(|_| {
                warning = "资源校验失败，已自动回退";
                let previous = state.remove("previous").unwrap_or(Value::Null);
                let valid = verify(&previous, false).unwrap_or_else(|_| json!({}));
                state.insert(
                    "current".into(),
                    if valid["sequence"].is_number() {
                        previous
                    } else {
                        Value::Null
                    },
                );
                valid
            });
        if let Some(version) = active["sequence"].as_u64() {
            if state.get("highest").and_then(Value::as_u64).unwrap_or(0) < version {
                state.insert("highest".into(), json!(version));
            }
        }
        if state
            .get("previous")
            .is_some_and(|v| verify(v, false).is_err())
        {
            state.remove("previous");
            warning = "上个资源包校验失败，已停用回退";
        }
        Self {
            file,
            state,
            active,
            candidate: Value::Null,
            warning,
            check_ticket: 0,
            launch_checked: false,
            release: None,
            transfer: Default::default(),
        }
    }

    fn save(&mut self, changes: Value) -> Result<()> {
        let mut state = self.state.clone();
        state.extend(changes.as_object().context("配置格式错误")?.clone());
        let active = verify(state.get("current").unwrap_or(&Value::Null), false)?;
        let dir = self.file.parent().context("无效设置目录")?;
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(temp.as_file_mut(), &state)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.file)?;
        self.state = state;
        self.active = active;
        Ok(())
    }

    fn accept(&mut self, packet: Value, online: bool) -> Result<()> {
        self.candidate = Value::Null;
        if online && packet.is_null() {
            return Ok(());
        }
        let manifest = verify(&packet, !online)?;
        let highest = self
            .state
            .get("highest")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if manifest["sequence"].as_u64().unwrap_or(0) <= highest {
            ensure!(online, "已检查，没有更高版本的资源包");
        } else {
            ensure!(
                manifest["expires"].as_u64().unwrap_or_default() > now(),
                "资源包已过期"
            );
            self.candidate = packet;
        }
        Ok(())
    }

    // Network I/O must not block the local HTTP server or resource reads.
    pub(crate) fn request(store: &Mutex<Self>, req: Value) -> Result<Value> {
        let lock = || store.lock().unwrap_or_else(|e| e.into_inner());
        let auto = req["action"] == "check-auto";
        if req["action"] != "check" && !auto {
            return lock().action(req);
        }
        let ticket = {
            let mut local = lock();
            if (auto && local.launch_checked) || local.transfer.pending() {
                return local.action(json!({}));
            }
            local.transfer = Default::default();
            local.launch_checked = true;
            local.check_ticket += 1;
            local.candidate = Value::Null;
            local.release = None;
            local.check_ticket
        };
        let (program, resource) = std::thread::scope(|scope| {
            let latest = scope.spawn(program_update::latest);
            let packet = fetch_json(URL);
            (
                latest
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("程序检查失败"))),
                packet,
            )
        });
        let mut local = lock();
        if ticket != local.check_ticket {
            bail!("检查已被新的请求替代");
        }
        let mut issues = Vec::new();
        match program {
            Ok(available) => local.release = available,
            Err(_) => issues.push("程序版本检查失败，请稍后重试。"),
        }
        match resource {
            Ok(data) => {
                if local.accept(data, true).is_err() {
                    issues.push("资源包未通过校验，已保留当前资源。");
                }
            }
            Err(_) => issues.push("资源更新检查失败，请稍后重试。"),
        }
        let mut result = local.action(json!({}))?;
        result["status"]["issues"] = json!(issues);
        Ok(result)
    }

    pub(crate) fn action(&mut self, req: Value) -> Result<Value> {
        let highest = self
            .state
            .get("highest")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        match req["action"].as_str().unwrap_or("status") {
            "ignore" => {
                let mut skipped = Map::new();
                if let Some(program) = req["program"].as_str() {
                    ensure!(
                        self.release.as_ref().is_some_and(|r| r.version == program),
                        "版本已变化，请重新检查"
                    );
                    skipped.insert("ignoredProgram".into(), json!(program));
                }
                if let Some(sequence) = req["sequence"].as_u64() {
                    let candidate = verify(&self.candidate, true)?;
                    ensure!(
                        sequence > highest && candidate["sequence"] == sequence,
                        "版本已变化，请重新检查"
                    );
                    skipped.insert("ignoredResource".into(), json!(sequence));
                }
                ensure!(!skipped.is_empty(), "没有可忽略的更新");
                self.save(Value::Object(skipped))?;
            }
            "download" => {
                let update = self
                    .release
                    .as_ref()
                    .filter(|r| req["program"] == r.version)
                    .context("请重新检查更新")?;
                self.transfer.start(update.clone())?;
            }
            "cancel" => {
                ensure!(
                    self.release
                        .as_ref()
                        .is_some_and(|r| req["program"] == r.version),
                    "请重新检查更新"
                );
                self.transfer.cancel()?;
            }
            "shutdown" => {
                self.transfer.cancel()?;
            }
            "install" => {
                let update = self
                    .release
                    .as_ref()
                    .filter(|r| req["program"] == r.version)
                    .context("请重新检查更新")?;
                self.transfer.install(update)?;
            }
            "import" => {
                self.check_ticket += 1;
                self.accept(req["packet"].clone(), false)?;
            }
            "activate" => {
                let verified = verify(&self.candidate, true)?;
                let sequence = verified["sequence"].as_u64().unwrap_or(0);
                ensure!(
                    sequence > highest && req["sequence"] == sequence,
                    "版本已变化，请重新检查"
                );
                self.save(json!({"current":self.candidate,"previous":self.state.get("current"),"highest":sequence}))?;
                self.candidate = Value::Null;
                self.warning = "";
            }
            "rollback" | "reset" => {
                let current = if req["action"] == "rollback" {
                    self.state.get("previous")
                } else {
                    None
                };
                ensure!(
                    req["action"] != "rollback" || current.is_some_and(|p| !p.is_null()),
                    "没有可用的上一版"
                );
                self.save(json!({"current":current,"previous":null}))?;
                self.check_ticket += 1;
                self.candidate = Value::Null;
                self.warning = "";
            }
            "status" => {}
            _ => bail!("未知更新操作"),
        }
        let next = if self.candidate.is_null() {
            json!({})
        } else {
            verify(&self.candidate, true).unwrap_or_else(|_| {
                self.candidate = Value::Null;
                json!({})
            })
        };
        Ok(json!({
            "status":{
                "program":self.release.as_ref().map(|r|&r.version),
                "programNotes":self.release.as_ref().map(|r|&r.notes),
                "transfer":self.transfer.status(),
                "version":self.active["sequence"].as_u64().unwrap_or(0),
                "note":self.active["note"].as_str().unwrap_or(""),
                "next":next["sequence"],"description":next["note"].as_str().unwrap_or(""),
                "ignoredProgram":self.state.get("ignoredProgram"),
                "ignoredResource":self.state.get("ignoredResource"),
                "warning":self.warning,
                "previous":self.state.get("previous").is_some_and(|p| !p.is_null()),
                "tint":self.active["tint"].as_str().unwrap_or(DEFAULT_TINT),
            },
            "active":self.active,
        }))
    }
}

const RELEASE_API: &str =
    "https://api.github.com/repos/shenbanshenban9-cmyk/Shadowverse-Atelier/releases/latest";

fn version_numbers(version: &str) -> Result<[u32; 4]> {
    let mut parts = [0; 4];
    let fields = version.split('.').collect::<Vec<_>>();
    ensure!((2..=4).contains(&fields.len()), "无效版本号");
    for (i, field) in fields.iter().enumerate() {
        ensure!(
            !field.is_empty() && field.len() <= 9 && field.bytes().all(|b| b.is_ascii_digit()),
            "无效版本号"
        );
        parts[i] = field.parse()?;
    }
    Ok(parts)
}

fn program_release(release: &Value) -> Result<Option<ProgramUpdate>> {
    if release.is_null() || release["draft"] == true || release["prerelease"] == true {
        return Ok(None);
    }
    let tag = release["tag_name"].as_str().context("缺少版本号")?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    if version_numbers(version)? <= version_numbers(env!("ATELIER_VERSION"))? {
        return Ok(None);
    }
    let file = format!("Shadowverse-Atelier-v{version}-Windows.zip");
    let asset = release["assets"]
        .as_array()
        .and_then(|files| {
            files
                .iter()
                .find(|a| a["name"] == file && a["state"] == "uploaded")
        })
        .context("该版本缺少 Windows 安装包")?;
    let size = asset["size"].as_u64().context("缺少安装包大小")?;
    ensure!(
        (1..=program_update::LIMIT).contains(&size),
        "安装包大小无效"
    );
    let sha256 = asset["digest"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| program_update::digest(s.strip_prefix("sha256:").context("安装包摘要格式无效")?))
        .transpose()?;
    let notes = release["body"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(16384)
        .collect();
    Ok(Some(ProgramUpdate {
        version: version.to_string(),
        url: format!("https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/releases/download/{tag}/{file}"),
        notes,
        size,
        sha256,
    }))
}

fn fetch_json(url: &str) -> Result<Value> {
    let mut command = Command::new(
        Path::new(&std::env::var_os("SystemRoot").context("找不到 Windows 系统目录")?)
            .join("System32/curl.exe"),
    );
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = command
        .args([
            "--disable",
            "--user-agent",
            "Shadowverse-Atelier/1.2",
            "--silent",
            "--show-error",
            "--max-time",
            "8",
            "--max-filesize",
            "6291456",
            "--proto",
            "=https",
            "--write-out",
            "\n%{http_code}",
            url,
        ])
        .output()?;
    ensure!(output.status.success(), "连接失败，请检查网络");
    let (data, status) = output
        .stdout
        .split_at(output.stdout.len().checked_sub(4).context("更新响应无效")?);
    if status == b"\n404" {
        return Ok(Value::Null);
    }
    ensure!(status == b"\n200" && data.len() <= LIMIT, "更新响应无效");
    let packet: Value = serde_json::from_slice(data)?;
    ensure!(packet.is_object(), "更新响应无效");
    Ok(packet)
}

pub fn serve(root: &Path) -> Result<()> {
    let updates = Mutex::new(Updates::open(root));
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        ensure!(line.len() <= LIMIT + 32768, "更新包过大");
        let result = serde_json::from_str(&line)
            .map_err(anyhow::Error::from)
            .and_then(|request| Updates::request(&updates, request));
        let response = result.unwrap_or_else(|error| json!({"error":error.to_string()}));
        serde_json::to_writer(&mut out, &response)?;
        writeln!(out)?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignore_survives_restart_and_cannot_skip_an_unseen_release() {
        let dir = tempfile::tempdir().unwrap();
        let mut updates = Updates::open(dir.path());
        let ignore = json!({"action":"ignore","program":"8.0.0"});
        assert!(updates.action(ignore.clone()).is_err());
        updates.release = Some(ProgramUpdate {
            version: "8.0.0".into(),
            url: "test".into(),
            notes: String::new(),
            size: 0,
            sha256: None,
        });
        assert!(updates
            .action(json!({"action":"ignore","program":"8.1.0"}))
            .is_err());
        assert!(updates
            .action(json!({"action":"ignore","sequence":4}))
            .is_err());
        updates.action(ignore).unwrap();
        let status = Updates::open(dir.path()).action(json!({})).unwrap();
        assert_eq!(status["status"]["ignoredProgram"], "8.0.0");
        assert!(status["status"]["ignoredResource"].is_null());
        assert_eq!(status["status"]["version"], 0);
    }

    #[test]
    fn only_newer_stable_desktop_releases_with_a_package() {
        let mut r = json!({"tag_name":"v9.10.0","assets":[{"name":"Shadowverse-Atelier-v9.10.0-Windows.zip","size":512,"state":"uploaded"}]});
        assert!(version_numbers("1.3.3.1").unwrap() > version_numbers("1.3.3").unwrap());
        assert!(version_numbers("1.3.3.1").unwrap() < version_numbers("1.3.4").unwrap());
        assert!(version_numbers("1.3.3.1.5").is_err());
        assert!(version_numbers("1.10.0").unwrap() > version_numbers("1.9.9").unwrap());
        let hotfix = json!({"tag_name":"v9.10.0.1","assets":[{"name":"Shadowverse-Atelier-v9.10.0.1-Windows.zip","size":512,"state":"uploaded"}]});
        assert_eq!(
            program_release(&hotfix).unwrap().unwrap().version,
            "9.10.0.1"
        );
        let unnamed = program_release(&r).unwrap().unwrap();
        assert_eq!(unnamed.version, "9.10.0");
        assert!(unnamed.notes.is_empty());
        r["body"] = json!("## 问题修复\n- 改进卡面导入");
        let release = program_release(&r).unwrap().unwrap();
        assert_eq!(release.notes, r["body"].as_str().unwrap());
        assert!(release
            .url
            .ends_with("/v9.10.0/Shadowverse-Atelier-v9.10.0-Windows.zip"));
        r["prerelease"] = json!(true);
        assert!(program_release(&r).unwrap().is_none());
        r["prerelease"] = json!(false);
        r["assets"] = json!([]);
        assert!(program_release(&r).is_err());
        r["tag_name"] = json!(env!("ATELIER_VERSION"));
        assert!(program_release(&r).unwrap().is_none());
        assert!(program_release(&Value::Null).unwrap().is_none());
    }
}
