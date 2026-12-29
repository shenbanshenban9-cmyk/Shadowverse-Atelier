//! Downloads enter the private inbox. Only an explicit import can write to the game.
use anyhow::{anyhow, bail, ensure, Context, Result};
use atelier_core::{foil::FoilAction, packs, AtelierContext};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};
use tempfile::NamedTempFile;
use zip::{ZipArchive, ZipWriter};

#[path = "workshop_account.rs"]
mod account;

#[path = "workshop_cache.rs"]
mod cache;

#[path = "workshop_display.rs"]
mod display;
pub(crate) use display::faith_asset;

#[path = "workshop_progress.rs"]
mod progress;
pub(crate) use progress::Downloads;

#[path = "workshop_webp.rs"]
mod webp;

#[path = "workshop_upload.rs"]
mod upload;

#[cfg(workshop_local)]
#[path = "workshop_local.rs"]
mod local;

const VERSION: &str = env!("ATELIER_VERSION");
const MAX_ZIP: u64 = 100 << 20;
const MAX_JSON: u64 = 1 << 20;
const MAX_CARDS: usize = 100;

fn valid_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| matches!(b, b'0'..=b'9'|b'a'..=b'f'))
}

fn valid_preview_variant(value: &str) -> bool {
    value == "thumb"
        || [
            "before",
            "after",
            "header",
            "headerAfter",
            "emblem",
            "faith",
        ]
        .iter()
        .any(|&kind| matches!(value.strip_prefix(kind), Some("" | "2" | "3" | "4")))
}

// This is a build setting, never taken from a WebView parameter or a listing.
fn endpoint() -> Result<&'static str> {
    let url = option_env!("ATELIER_WORKSHOP_URL")
        .unwrap_or("http://127.0.0.1:18790")
        .trim_end_matches('/');
    let valid = url.strip_prefix("https://").is_some_and(|host| {
        !host.is_empty()
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
    }) || url
        .strip_prefix("http://127.0.0.1:")
        .is_some_and(|p| p.parse::<u16>().is_ok());
    ensure!(valid, "卡牌创意工坊地址无效");
    Ok(url)
}

// A separate key per service and Windows profile. Not included in exports or client backups.
fn credential(dir: &Path, url: &str) -> Result<String> {
    fs::create_dir_all(dir)?;
    let file = dir.join(format!(
        "{}.key",
        hex::encode(Sha256::digest(url.as_bytes()))
    ));
    if !file.try_exists()? {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|e| anyhow!("创建设备凭据失败 · {e}"))?;
        let mut temp = NamedTempFile::new_in(dir)?;
        temp.write_all(hex::encode(bytes).as_bytes())?;
        temp.as_file().sync_all()?;
        if let Err(err) = temp.persist_noclobber(&file) {
            if err.error.kind() != io::ErrorKind::AlreadyExists {
                return Err(err.error.into());
            }
        }
    }
    let key = fs::read_to_string(file)?;
    ensure!(valid_hex(&key, 64), "卡牌创意工坊设备凭据损坏");
    Ok(key)
}

struct Client<'a> {
    url: &'a str,
    token: String,
    profile: Option<&'a Path>,
}

impl Client<'_> {
    fn yokohama_tls(&self) -> bool {
        !cfg!(workshop_cloud_test) && self.url.strip_prefix("https://") == Some("svatelier.hyw.mom")
    }

    // Retain the private CA file until curl exits. Never follow redirects with credentials.
    fn curl(
        &self,
        method: &str,
        limit: u64,
        timeout: &str,
    ) -> Result<(Command, Option<NamedTempFile>)> {
        let root = std::env::var_os("SystemRoot").context("找不到 Windows 系统目录")?;
        let mut cmd = Command::new(Path::new(&root).join("System32/curl.exe"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.args([
            "--disable",
            "--config",
            "-",
            "--silent",
            "--globoff",
            "--connect-timeout",
            "8",
            "--proto",
            if self.url.starts_with("https:") {
                "=https"
            } else {
                "=http"
            },
            "--max-time",
            timeout,
            "--request",
            method,
            "--max-filesize",
            &limit.to_string(),
        ]);
        if self.url.starts_with("http:") {
            cmd.args(["--noproxy", "*"]);
        }
        // Some networks reset the public CA's CRL connection. Keep Schannel's
        // chain, host, expiry and known-revocation checks, without retrying POSTs.
        if self.yokohama_tls() {
            cmd.arg("--ssl-revoke-best-effort");
        }
        // Scope the test origin's CA to this request, without changing the Windows trust store.
        #[cfg(workshop_cloud_test)]
        let ca = {
            ensure!(
                self.url == env!("ATELIER_WORKSHOP_URL"),
                "云测试连接地址不匹配"
            );
            let mut certificate = NamedTempFile::new()?;
            certificate.write_all(include_bytes!(env!("ATELIER_WORKSHOP_CA")))?;
            certificate.flush()?;
            // The dedicated Caddy CA has no CRL endpoint. Schannel still validates
            // hostname, lifetime, trust chain and any available revocation data.
            cmd.args(["--noproxy", "*", "--ssl-revoke-best-effort", "--cacert"])
                .arg(certificate.path());
            Some(certificate)
        };
        #[cfg(not(workshop_cloud_test))]
        let ca = None;
        Ok((cmd, ca))
    }

    fn write_headers(&self, mut input: impl Write) -> io::Result<()> {
        #[cfg(workshop_cloud_test)]
        writeln!(
            input,
            "header = \"X-Atelier-Test: {}\"",
            env!("ATELIER_TEST_CODE")
        )?;
        writeln!(input, "header = \"Authorization: Bearer {}\"", self.token)
    }

    fn check_status(&self, status: u16, error: &Value) -> Result<()> {
        if (200..300).contains(&status) {
            return Ok(());
        }
        if status == 401 && error["code"] == "session_expired" {
            account::forget(self)?;
            bail!("登录已过期，请重新登录");
        }
        if let Some(message) = error["error"].as_str() {
            if !message.contains(&self.token) && !message.contains("ws1_") {
                bail!("{}", message);
            }
        }
        bail!("卡牌创意工坊请求失败（HTTP {status}）")
    }

    // Stream file uploads and downloads. The secret is supplied through a pipe, not argv.
    fn exchange(
        &self,
        method: &str,
        suffix: &str,
        body: Option<&Path>,
        dest: &Path,
        limit: u64,
    ) -> Result<()> {
        self.exchange_with_progress(method, suffix, body, dest, limit, None)
    }

    fn exchange_with_progress(
        &self,
        method: &str,
        suffix: &str,
        body: Option<&Path>,
        dest: &Path,
        limit: u64,
        progress: Option<&progress::Transfer<'_>>,
    ) -> Result<()> {
        let timeout = if dest.extension().is_some_and(|ext| ext == "ack") {
            // Leave room for the 8s TLS connect budget on a cold CRL lookup.
            if self.yokohama_tls() {
                "10"
            } else {
                "5"
            }
        } else if body.is_some() || limit == MAX_ZIP {
            "600"
        } else {
            "30"
        };
        let (mut cmd, _ca) = self.curl(method, limit, timeout)?;
        // Count the binary response as it arrives, independent of Windows file
        // metadata caching. Keep curl's status bytes out of the ZIP and digest.
        let sink = if progress.is_some() {
            cmd.args(["--write-out", "%{stderr}%{http_code}", "--output", "-"])
                .stderr(Stdio::piped());
            Some(File::create(dest)?)
        } else {
            cmd.args(["--write-out", "%{http_code}", "--output"])
                .arg(dest)
                .stderr(Stdio::null());
            None
        };
        if let Some(path) = body {
            cmd.args([
                "--header",
                if path.extension().is_some_and(|ext| ext == "json") {
                    "Content-Type: application/json"
                } else {
                    "Content-Type: application/octet-stream"
                },
                "--header",
                "Expect:",
                "--upload-file",
            ])
            .arg(path);
        }
        let mut child = cmd
            .arg(format!("{}/v1/mods{suffix}", self.url))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("无法启动 Windows 网络组件 curl.exe")?;
        let sent = self.write_headers(child.stdin.take().context("网络组件不可用")?);
        if let (Some(track), Some(file)) = (progress, sink) {
            let output = child.stdout.take().context("无法读取下载数据")?;
            // A stalled socket may block the pipe reader indefinitely. Keep the
            // curl handle here so cancellation can wake it even before byte one.
            let received = std::thread::scope(|scope| {
                let reader = scope.spawn(move || track.receive(output, file, limit));
                while !reader.is_finished() {
                    if track.cancelled() {
                        let _ = child.kill();
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
                reader.join().unwrap()
            });
            if let Err(err) = received {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        }
        let result = child.wait_with_output()?;
        ensure!(
            sent.is_ok() && result.status.success(),
            "无法连接卡牌创意工坊，请检查服务与网络后重试"
        );
        let status = if progress.is_some() {
            &result.stderr
        } else {
            &result.stdout
        };
        let status = std::str::from_utf8(status)?.parse::<u16>()?;
        if !(200..300).contains(&status) {
            let data = File::open(dest)?.take(8192);
            let error = serde_json::from_reader::<_, Value>(data).unwrap_or_default();
            self.check_status(status, &error)?;
        }
        ensure!(
            dest.metadata()?.len() <= limit,
            "卡牌创意工坊返回的数据过大"
        );
        Ok(())
    }

    fn json(&self, method: &str, suffix: &str, body: Option<&Path>, dest: &Path) -> Result<Value> {
        self.exchange(method, suffix, body, dest, MAX_JSON)?;
        let value: Value =
            serde_json::from_reader(File::open(dest)?).context("卡牌创意工坊响应无效")?;
        ensure!(value.is_object(), "卡牌创意工坊响应无效");
        Ok(value)
    }

    fn foil(&self, id: &str, params: &Value, dest: &Path) -> Result<Value> {
        let valid_art =
            |s: &str| (7..=12).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        let suffix = format!("/{id}/foil{}", member_suffix(params, false)?);
        self.exchange("GET", &suffix, None, dest, 4 << 20)?;
        let data: Value = serde_json::from_slice(&fs::read(dest)?).context("闪卡预览响应无效")?;
        let card = data["cardId"].as_str().context("缺少卡牌编号")?;
        ensure!(
            card.len() == 8 && !card.starts_with('0') && card.bytes().all(|b| b.is_ascii_digit()),
            "卡牌编号无效"
        );
        let effects = data["effects"].as_array().context("缺少闪卡预览")?;
        ensure!(effects.len() <= 500, "闪卡预览条目过多");
        let mut valid = Vec::new();
        for effect in effects {
            let art = effect["art"].as_str().context("缺少闪卡编号")?;
            ensure!(valid_art(art), "闪卡编号无效");
            let mode = effect["mode"].as_str().context("缺少闪卡配方")?;
            let portable = match mode.parse::<FoilAction>().map_err(anyhow::Error::msg)? {
                FoilAction::Current | FoilAction::Original => bail!("缺少可预览的闪卡配方"),
                FoilAction::DonorArt(donor) => {
                    ensure!(valid_art(&donor), "闪卡来源编号无效");
                    donor
                }
                FoilAction::Custom(recipe) => format!("custom:{recipe}"),
                _ => mode.to_owned(),
            };
            valid.push(json!({"art":art, "mode":portable}));
        }
        Ok(json!({"cardId":card, "effects":valid}))
    }

    fn list(&self, params: &Value, dir: &Path, response: &Path) -> Result<Value> {
        let mut filters = query(params)?;
        let cache = self.profile.zip(params["tiles"].as_array());
        if let Some((profile, known)) = cache {
            let mut extra = String::new();
            cache::hints(profile, &mut extra, known);
            filters = filters.replacen("&tiles=1", &format!("&tiles=1{extra}"), 1);
        }
        let mut page = if let Some(body) = card_filter(params)? {
            let file = dir.join("filters.json");
            fs::write(&file, body)?;
            self.json("POST", &format!("/query{filters}"), Some(&file), response)?
        } else {
            self.json("GET", &filters, None, response)?
        };
        if params["following"] == true {
            ensure!(
                page["following"] == true,
                "服务端尚未支持已关注列表，请稍后重试"
            );
        }
        if let Some((profile, _)) = cache {
            cache::attach(profile, &mut page);
        }
        Ok(page)
    }

    fn heart(&self, id: &str, params: &Value, dir: &Path, response: &Path) -> Result<Value> {
        let hearted = params["hearted"].as_bool().context("红心状态无效")?;
        let file = dir.join("heart.json");
        fs::write(&file, serde_json::to_vec(&json!({"hearted":hearted}))?)?;
        let reply = self.json("POST", &format!("/{id}/heart"), Some(&file), response)?;
        ensure!(
            reply["hearts"].is_u64() && reply["hearted"].is_boolean(),
            "红心统计响应无效"
        );
        Ok(reply)
    }

    fn report(&self, params: &Value, dir: &Path, response: &Path) -> Result<Value> {
        let (id, revision) = submission_target(params, "id")?;
        let category = params["category"].as_str().context("请选择举报原因")?;
        ensure!(
            matches!(
                category,
                "色情低俗"
                    | "暴力血腥"
                    | "政治敏感"
                    | "广告引流"
                    | "侵权搬运"
                    | "恶意或损坏文件"
                    | "其他"
            ),
            "举报分类无效"
        );
        let detail = params["detail"].as_str().unwrap_or_default().trim();
        ensure!(category != "其他" || !detail.is_empty(), "请填写举报说明");
        ensure!(detail.chars().count() <= 500, "举报说明最多 500 字");
        let file = dir.join("report.json");
        fs::write(
            &file,
            serde_json::to_vec(&json!({"revision":revision,"category":category,"detail":detail}))?,
        )?;
        let reply = self.json("POST", &format!("/{id}/report"), Some(&file), response)?;
        ensure!(reply["ok"] == true, "举报提交失败，请重试");
        Ok(reply)
    }

    fn updates(&self, params: &Value, dir: &Path, response: &Path) -> Result<Value> {
        let ids = work_ids(&params["ids"])?;
        let file = dir.join("updates.json");
        let mut items = Vec::new();
        for batch in ids.chunks(50) {
            fs::write(&file, serde_json::to_vec(&json!({"ids":batch}))?)?;
            let reply = self.json("POST", "/updates", Some(&file), response)?;
            let rows = reply["items"].as_array().context("作品更新信息无效")?;
            ensure!(
                rows.len() <= batch.len()
                    && rows.iter().all(|row| batch.contains(&row["id"])
                        && row["modVersion"].as_u64().is_some_and(|v| v > 0)),
                "作品更新信息无效"
            );
            items.extend_from_slice(rows);
        }
        Ok(json!({"items":items}))
    }

    // Do not allow an older origin to mistake a replacement for a new post.
    fn preflight(
        &self,
        resubmitting: bool,
        updating: bool,
        bundle: bool,
        response: &Path,
    ) -> Result<bool> {
        let caps = self.json("GET", "?page=9999999", None, response)?;
        ensure!(caps["moderation"] == 1, "作品库尚未启用审核，已停止上传");
        if caps["operations"]["submissionsOpen"] == false {
            let reason = caps["operations"]["reason"].as_str().unwrap_or("").trim();
            ensure!(!reason.is_empty(), "工坊已暂停投稿，请稍后再试");
            bail!("工坊已暂停投稿。{reason}");
        }
        ensure!(
            !bundle || caps["bundles"] == 1,
            "作品库尚不支持整合包，请更新测试服务"
        );
        ensure!(
            !updating || caps["updates"] == 1,
            "作品库尚不支持作品更新，已停止上传"
        );
        ensure!(
            !resubmitting || caps["resubmission"] == 1,
            "作品库暂不支持重新提交，请更新服务后重试"
        );
        Ok(caps["uploadCodec"] == webp::CODEC)
    }

    fn resubmit(&self, params: &Value, dir: &Path, response: &Path) -> Result<Value> {
        let (id, revision) = submission_target(params, "id")?;
        let mut changes = json!({
            "revision": revision,
            "title": params["title"].as_str().context("缺少模组名称")?,
            "author": params["author"].as_str().context("缺少作者昵称")?,
            "description": params["description"].as_str().unwrap_or("")
        });
        let bundle = params["bundle"] == true;
        if bundle && params["preview"].as_str().is_some_and(|s| !s.is_empty()) {
            changes["preview"] = params["preview"].clone();
        }
        add_change_log(&mut changes, params, false)?;
        let body = serde_json::to_vec(&changes)?;
        ensure!(
            body.len() <= if bundle { MAX_JSON as usize } else { 32 * 1024 },
            "投稿资料过长"
        );
        self.preflight(true, changes.get("changeLog").is_some(), bundle, response)?;
        let path = dir.join("resubmit.json");
        fs::write(&path, body)?;
        self.json("POST", &format!("/{id}/resubmit"), Some(&path), response)
    }
}

fn submission_target<'a>(params: &'a Value, field: &str) -> Result<(&'a str, u64)> {
    let id = params[field].as_str().unwrap_or("");
    ensure!(valid_hex(id, 32), "无效投稿编号");
    let revision = params["revision"]
        .as_u64()
        .context("投稿版本无效，请刷新后重试")?;
    Ok((id, revision))
}

fn replacement_target(params: &Value) -> Result<Option<(&str, u64)>> {
    if params.get("updateId").is_some() {
        ensure!(
            params.get("resubmitId").is_none(),
            "不能同时更新作品和重新投稿"
        );
        return submission_target(params, "updateId").map(Some);
    }
    if params.get("resubmitId").is_none() && params.get("revision").is_none() {
        return Ok(None);
    }
    submission_target(params, "resubmitId").map(Some)
}

fn add_change_log(metadata: &mut Value, params: &Value, required: bool) -> Result<()> {
    if required || params.get("changeLog").is_some() {
        let text = params["changeLog"]
            .as_str()
            .context("请填写更新说明")?
            .trim();
        ensure!(!required || !text.is_empty(), "请填写更新说明");
        ensure!(text.chars().count() <= 500, "更新说明最多 500 字");
        if !text.is_empty() {
            metadata["changeLog"] = json!(text);
        }
    }
    Ok(())
}

fn work_ids(value: &Value) -> Result<&[Value]> {
    let ids = value.as_array().context("作品编号应为列表")?;
    ensure!(
        ids.len() <= 500
            && ids
                .iter()
                .all(|v| v.as_str().is_some_and(|id| valid_hex(id, 32))),
        "作品编号无效或数量过多"
    );
    Ok(ids)
}

fn card_filter(params: &Value) -> Result<Option<Vec<u8>>> {
    let mut filter = json!({});
    if let Some(input) = params.get("cardIds") {
        let ids = input.as_array().context("卡牌筛选编号应为列表")?;
        ensure!(ids.len() <= 10_000, "卡牌筛选编号过多");
        ensure!(
            ids.iter().all(|v| v.as_str().is_some_and(|s| {
                s.len() == 8 && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit())
            })),
            "卡牌筛选编号无效"
        );
        filter["cardIds"] = input.clone();
    }
    if let Some(input) = params.get("workIds") {
        ensure!(!work_ids(input)?.is_empty(), "请选择要查看的作品");
        filter["workIds"] = input.clone();
    }
    if filter == json!({}) {
        return Ok(None);
    }
    // An empty filtered set must not become an unfiltered GET.
    let body = serde_json::to_vec(&filter)?;
    ensure!(body.len() <= 256 * 1024, "卡牌筛选条件过长");
    Ok(Some(body))
}

fn query(params: &Value) -> Result<String> {
    let page = params["page"].as_u64().unwrap_or(1).max(1);
    let mut suffix = format!("?page={page}");
    if let Some(hashes) = params["tiles"].as_array() {
        ensure!(hashes.len() <= 24, "缩略图缓存列表过长");
        suffix.push_str("&tiles=1");
        for hash in hashes {
            let hex = hash
                .as_str()
                .filter(|s| valid_hex(s, 64))
                .context("缩略图标识无效")?;
            suffix.push('.');
            suffix.push_str(hex);
        }
    }
    for (name, a, b) in [("server", "cn", "global"), ("platform", "pc", "android")] {
        if let Some(value) = params[name].as_str().filter(|v| !v.is_empty()) {
            ensure!(value == a || value == b, "无效的平台或区服");
            suffix.push_str(&format!("&{name}={value}"));
        }
    }
    if params["favorites"] == true {
        suffix.push_str("&favorites=1");
    }
    if let Some(following) = params.get("following") {
        ensure!(following.is_boolean(), "关注筛选条件无效");
        if following == true {
            ensure!(
                params["mine"] != true
                    && params["favorites"] != true
                    && params["authorId"].as_str().unwrap_or_default().is_empty(),
                "不能同时使用多个作品范围"
            );
            suffix.push_str("&following=1");
        }
    }
    if let Some(author) = params.get("authorId") {
        let author = author.as_str().context("作者编号无效")?;
        if !author.is_empty() {
            ensure!(
                valid_hex(author, 32) && params["mine"] != true,
                "作者编号或筛选范围无效"
            );
            suffix.push_str(&format!("&authorId={author}"));
        }
    }
    if params["mine"] == true {
        suffix.push_str("&mine=1");
        if let Some(scope) = params.get("scope") {
            match scope.as_str() {
                Some("") => {}
                Some("queue") => suffix.push_str("&scope=queue"),
                Some("published") => suffix.push_str("&scope=published"),
                _ => bail!("无效投稿范围"),
            }
        }
    }
    if let Some(kind) = params.get("kind") {
        match kind.as_str() {
            Some("") => {}
            Some("mod") => suffix.push_str("&kind=mod"),
            Some("bundle") => suffix.push_str("&kind=bundle"),
            _ => bail!("作品类型无效"),
        }
    }
    if let Some(sort) = params.get("sort") {
        let key = sort.as_str().context("排序方式无效")?;
        ensure!(
            matches!(
                key,
                "downloads" | "hearts" | "comments" | "name" | "published"
            ),
            "排序方式无效"
        );
        suffix.push_str(&format!("&sort={key}"));
    }
    if let Some(order) = params.get("order") {
        let direction = order.as_str().context("排序方向无效")?;
        ensure!(matches!(direction, "asc" | "desc"), "排序方向无效");
        suffix.push_str(&format!("&order={direction}"));
    }
    if let Some(q) = params["q"]
        .as_str()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        ensure!(q.chars().count() <= 120, "搜索词过长");
        suffix.push_str("&q=");
        for byte in q.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                suffix.push(byte as char);
            } else {
                suffix.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    Ok(suffix)
}

// Ordinary exports also contain manual installation copies under dat/. Those can
// include an entire game database. Only publish the precise manifest payloads.
fn check_publication(metadata: &Value, items: &[Value]) -> Result<()> {
    let cards = metadata["cards"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(metadata));
    for card in cards {
        for tag in card["tags"].as_array().context("缺少改动清单")? {
            let part = tag.as_str().context("无效改动项")?;
            if !matches!(part, "语音" | "卡面" | "战场取景") {
                continue;
            }
            ensure!(
                items.iter().any(|row| {
                    if row["owner"] != card["cardId"] {
                        return false;
                    }
                    let kind = row["kind"].as_str().unwrap_or_default();
                    let name = row["name"].as_str().unwrap_or_default();
                    match part {
                        "语音" => kind == "voice",
                        "战场取景" => kind == "field",
                        _ => {
                            matches!(kind, "portable-bundle" | "image" | "resource")
                                && !name.contains("Header/")
                                && !name.contains("IconCrest/")
                                && !name.contains("Emblem/")
                        }
                    }
                }),
                "卡牌 {} 的{}未能打包，请重新保存后再投稿",
                card["cardId"],
                part
            );
        }
    }
    Ok(())
}

#[test]
fn bundle_parts_are_verified_per_member() {
    let meta =
        json!({"cards":[{"cardId":"1","tags":["语音","卡面"]},{"cardId":"2","tags":["战场取景"]}]});
    let mut rows = vec![
        json!({"owner":"1","kind":"portable-bundle"}),
        json!({"owner":"1","kind":"voice"}),
        json!({"owner":"2","kind":"field"}),
    ];
    check_publication(&meta, &rows).unwrap();
    for i in 0..3 {
        let owner = rows[i]["owner"].take();
        rows[i]["owner"] = json!(if i == 2 { "1" } else { "2" });
        assert!(check_publication(&meta, &rows).is_err());
        rows[i]["owner"] = owner;
    }
}

fn selected_zip(
    source: &Path,
    output: &Path,
    keys: &BTreeSet<String>,
    ctx: Option<&AtelierContext>,
) -> Result<()> {
    let mut src = ZipArchive::new(File::open(source)?)?;
    let manifest = src.by_name("manifest")?;
    ensure!(manifest.size() <= 4 << 20, "模组清单过大");
    let mut items: Vec<Value> = serde_json::from_reader(manifest.take((4 << 20) + 1))?;
    // Keep old profile-picture edits recoverable locally, but never submit them as faith.
    let mut source_indices = Vec::new();
    let mut allowed = std::collections::BTreeMap::new();
    if let Some(ctx) = ctx {
        for card in ctx
            .cards
            .iter()
            .filter(|c| keys.contains(&c.id.to_string()))
        {
            let paths = atelier_core::cards::visual_slots(ctx, card)?
                .into_iter()
                .filter(|s| {
                    matches!(
                        s.kind,
                        atelier_core::cards::SlotKind::Faith | atelier_core::cards::SlotKind::Crest
                    )
                })
                .map(|s| s.asset)
                .collect::<BTreeSet<_>>();
            allowed.insert(card.id.to_string(), paths);
        }
    }
    let mut pos = 0;
    items.retain(|row| {
        let name = row["name"].as_str().unwrap_or_default();
        let keep = !name.starts_with("UI/Emblem/")
            && (!name.starts_with("Card/IconCrest/")
                || ctx.is_none()
                || allowed
                    .get(row["owner"].as_str().unwrap_or_default())
                    .is_some_and(|paths| paths.contains(name)));
        if keep {
            source_indices.push(pos);
        }
        pos += 1;
        keep
    });
    ensure!(!items.is_empty(), "没有可发布的更改");
    let actual = items
        .iter()
        .filter_map(|row| row["owner"].as_str())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    ensure!(&actual == keys, "模组内容与选择的卡牌不一致，请刷新后重试");
    let mut zip = ZipWriter::new(File::create(output)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (i, item) in items.iter_mut().enumerate() {
        ensure!(item["owner"].is_string(), "无效卡牌编号");
        let original = source_indices[i];
        zip.raw_copy_file_rename(src.by_name(&original.to_string())?, i.to_string())?;
        if let Some(ctx) = ctx {
            item["sourcePlatform"] = json!("pc");
            item["sourceServer"] = json!(ctx.server);
            if let Some(png) = packs::workshop_payload(ctx, item, i)? {
                zip.start_file(format!("images/{i}.png"), options)?;
                zip.write_all(&png)?;
                continue;
            }
        }
        if let Some(image) = item["image"].as_str() {
            ensure!(image == format!("images/{original}.png"), "预览图路径无效");
            let dest = format!("images/{i}.png");
            zip.raw_copy_file_rename(src.by_name(image)?, &dest)?;
            item["image"] = json!(dest);
        }
    }
    let bytes = serde_json::to_vec(&items)?;
    ensure!(bytes.len() <= 4 << 20, "模组清单过大");
    zip.start_file("manifest", options)?;
    zip.write_all(&bytes)?;
    // Enforce the upload limit on the negotiated wire format. The local
    // package may still contain large, redundant native Unity payloads.
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
fn single_card_zip(
    source: &Path,
    output: &Path,
    key: &str,
    ctx: Option<&AtelierContext>,
) -> Result<()> {
    selected_zip(source, output, &BTreeSet::from([key.to_owned()]), ctx)
}

fn member_suffix(params: &Value, has_query: bool) -> Result<String> {
    let Some(member) = params.get("member") else {
        return Ok(String::new());
    };
    let n = member
        .as_u64()
        .filter(|n| *n < MAX_CARDS as u64)
        .context("整合包卡牌序号无效")?;
    Ok(format!("{}member={n}", if has_query { '&' } else { '?' }))
}

fn card_keys<'a>(params: &'a Value, upload: bool) -> Result<Vec<&'a str>> {
    let key = if upload { "cards" } else { "cardIds" };
    let mut ordered = Vec::new();
    let mut unique = BTreeSet::new();
    let rows = match params.get(key) {
        Some(value) => value.as_array().context("卡牌列表格式无效")?.as_slice(),
        None => std::slice::from_ref(params),
    };
    ensure!(
        (1..=MAX_CARDS).contains(&rows.len()),
        "一次请选择 1 至 100 张卡牌"
    );
    for row in rows {
        let id = if upload {
            row["key"].as_str()
        } else if params.get(key).is_some() {
            row.as_str()
        } else {
            row["cardId"].as_str()
        }
        .context("请选择有效的卡牌模组")?;
        ensure!(
            id.len() == 8 && !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()),
            "无效的卡牌编号"
        );
        ensure!(
            !upload || row["cardId"] == id || row["cardId"] == id.parse::<u64>()?,
            "卡牌编号不匹配"
        );
        ensure!(unique.insert(id), "整合包中含有重复卡牌");
        ordered.push(id);
    }
    ensure!(
        params["cardId"] == ordered[0] || params["cardId"] == ordered[0].parse::<u64>()?,
        "整合包首张卡牌不匹配"
    );
    ensure!(
        !upload || params["key"] == ordered[0],
        "卡牌与所选模组不一致"
    );
    Ok(ordered)
}

fn package(
    ctx: &mut AtelierContext,
    params: &Value,
    replacement: Option<(&str, u64)>,
    dir: &Path,
) -> Result<(Value, PathBuf)> {
    let ordered = card_keys(params, true)?;
    let bundle = ordered.len() > 1;
    let preview = params["preview"].as_str().unwrap_or("");
    ensure!(
        !bundle || replacement.is_some() || !preview.is_empty(),
        "请上传整合包封面"
    );
    ensure!(ctx.persistent.is_some(), "请先连接游戏");
    let mut cards = Vec::with_capacity(ordered.len());
    let mut keys = BTreeSet::new();
    for key in ordered {
        let id = key.parse::<i64>()?;
        let card = ctx
            .cards
            .iter()
            .find(|c| c.id == id)
            .with_context(|| format!("当前区服找不到卡牌 {key}"))?;
        let (_, tags) = packs::installed(ctx, Some(key))?
            .remove(key)
            .with_context(|| format!("模组 {key} 已停用或已变更，请刷新后重试"))?;
        cards.push(json!({"cardId":key,"cardName":card.name,"tags":tags}));
        keys.insert(key.to_owned());
    }
    let mut metadata = json!({
        "cardId":cards[0]["cardId"],"cardName":cards[0]["cardName"],"title":params["title"],
        "description":params["description"].as_str().unwrap_or(""),
        "author":params["author"].as_str().unwrap_or(""),"platform":"pc","server":ctx.server,
        "version":VERSION,"tags":cards[0]["tags"],"preview":preview
    });
    if bundle {
        metadata["cards"] = Value::Array(cards);
    }
    if let Some((id, revision)) = replacement {
        let updating = params.get("updateId").is_some();
        metadata[if updating { "updateId" } else { "resubmitId" }] = json!(id);
        metadata["revision"] = json!(revision);
        add_change_log(&mut metadata, params, updating)?;
    }
    ensure!(
        serde_json::to_vec(&metadata)?.len() as u64 <= MAX_JSON,
        "发布资料过大，请缩小预览图"
    );
    let full = dir.join("local.zip");
    let zip = dir.join("card.zip");
    packs::transfer_selection(
        ctx,
        packs::PackScope {
            cards: true,
            ..Default::default()
        },
        &keys,
        Some(&full),
    )?;
    selected_zip(&full, &zip, &keys, Some(ctx))?;
    let mut archive = ZipArchive::new(File::open(&zip)?)?;
    let items: Vec<Value> =
        serde_json::from_reader(archive.by_name("manifest")?.take((4 << 20) + 1))?;
    check_publication(&metadata, &items)?;
    for owner in &keys {
        let expected = packs::voice_inventory::expected(ctx, owner)?;
        let mut actual = BTreeSet::new();
        for (index, row) in items
            .iter()
            .enumerate()
            .filter(|(_, r)| r["owner"] == *owner && r["kind"] == "voice")
        {
            let (bank, media): (u32, Option<u32>) = serde_json::from_value(row["media"].clone())?;
            let name = row["name"].as_str().context("语音资源名缺失")?;
            ensure!(
                actual.insert((
                    name.to_owned(),
                    atelier_audio::pck::MediaKey { bank, media }
                )),
                "卡牌 {owner} 的语音重复"
            );
            ensure!(
                archive.by_name(&index.to_string())?.size() >= 12,
                "语音内容缺失"
            );
        }
        ensure!(
            expected == actual,
            "卡牌 {owner} 的语音清单不完整，请刷新后重试"
        );
    }
    fs::remove_file(full)?;
    Ok((metadata, zip))
}

fn envelope(dir: &Path, metadata: &[u8], zip: &Path) -> Result<PathBuf> {
    ensure!(
        metadata.len() as u64 <= MAX_JSON,
        "发布资料过大，请缩小预览图"
    );
    ensure!(zip.metadata()?.len() <= MAX_ZIP, "单次投稿不能超过 100 MB");
    let body = dir.join("publish.bin");
    let mut out = File::create(&body)?;
    out.write_all(&(metadata.len() as u32).to_be_bytes())?;
    out.write_all(metadata)?;
    io::copy(&mut File::open(zip)?, &mut out)?;
    Ok(body)
}

fn verify_download(path: &Path, size: u64, hash: &str) -> Result<()> {
    let mut file = File::open(path)?;
    ensure!(file.metadata()?.len() == size, "模组下载不完整，请重试");
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest)?;
    ensure!(
        hex::encode(digest.finalize()) == hash,
        "模组校验失败，请重新下载"
    );
    Ok(())
}

fn download_source<'a>(params: &'a Value, server: &Value) -> Result<(&'a str, &'a str, &'a str)> {
    ensure!(params["status"] == "approved", "仅可下载已通过审核的模组");
    ensure!(
        params["targetPlatform"] == "pc" && params["targetServer"] == *server,
        "区服已切换，请刷新后重新下载"
    );
    let platform = params["platform"].as_str().unwrap_or("");
    let source = params["server"].as_str().unwrap_or("");
    let owner = params["cardId"].as_str().unwrap_or("");
    ensure!(
        matches!(platform, "pc" | "android")
            && matches!(source, "cn" | "global")
            && owner.len() == 8
            && !owner.starts_with('0')
            && owner.bytes().all(|c| c.is_ascii_digit()),
        "模组来源或卡牌编号无效"
    );
    Ok((platform, source, owner))
}

fn download(
    client: &Client<'_>,
    params: &Value,
    id: &str,
    path: &Path,
    target: (&Value, Option<PathBuf>),
    context: &Mutex<AtelierContext>,
    progress: Option<&progress::Transfer<'_>>,
) -> Result<Value> {
    let (server, game) = target;
    let (platform, source, _) = download_source(params, server)?;
    let keys = card_keys(params, false)?;
    let version = match params.get("modVersion") {
        Some(value) => value.as_u64().context("作品版本无效")?,
        None => 1,
    };
    let selection = packs::WorkshopSelection::new(id, version, &keys, params.get("selection"))?;
    let size = params["size"].as_u64().context("缺少模组大小")?;
    let hash = params["sha256"].as_str().unwrap_or("");
    ensure!(game.is_some(), "请先读取当前区服的游戏资源，再下载模组");
    ensure!(
        valid_hex(hash, 64) && (1..=MAX_ZIP).contains(&size),
        "模组下载信息无效"
    );
    let suffix = format!("/{id}/download");
    let mut keys = keys;
    let mut receipt = None;
    let mut restored = None;
    if let Some(parts) = params.get("selection") {
        let job = progress.context("缺少选装下载编号")?;
        let body = path.with_extension("json");
        fs::write(
            &body,
            serde_json::to_vec(&json!({
                "sha256":hash,"selection":parts,"imageCodec":webp::CODEC
            }))?,
        )?;
        client.exchange_with_progress(
            "POST",
            &suffix,
            Some(&body),
            path,
            MAX_ZIP + 110,
            progress,
        )?;
        let (bytes, checksum, token) =
            job.header.get().context("未收到选装文件，请更新工坊服务")?;
        job.stage("verify");
        verify_download(path, *bytes, checksum)?;
        restored = webp::restore(path, platform, job)?;
        keys.retain(|key| parts.get(*key).is_some());
        receipt = Some(token);
    } else {
        client.exchange_with_progress("GET", &suffix, None, path, MAX_ZIP, progress)?;
        verify_download(path, size, hash)?;
    }
    let ctx = context.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(
        json!(ctx.server) == *server && ctx.persistent == game,
        "游戏或区服已切换，请刷新后重新下载"
    );
    if let Some(job) = progress {
        job.stage("convert");
        ensure!(!job.cancelled(), "已取消下载");
    }
    let input = restored.as_ref().map_or(path, |file| file.path());
    let added = packs::queue_workshop_selection(
        &ctx,
        input,
        &keys,
        platform,
        source,
        hash,
        Some(&selection),
    )
    .map_err(|e| anyhow!("转换未完成 · {e:#}"))?;
    let label = ctx.server.label().to_owned();
    drop(ctx);
    // Counting is best effort. A lost acknowledgement must not undo a valid inbox file.
    let counted = receipt.is_none_or(|token| {
        let body = path.with_extension("json");
        let ack = path.with_extension("ack");
        fs::write(&body, json!({"complete":token}).to_string()).is_ok()
            && client.json("POST", &suffix, Some(&body), &ack).is_ok()
    });
    let message = if added {
        format!(
            "已放入「待导入」· 电脑{} · {} 张",
            label,
            selection.count(keys.len())
        )
    } else {
        "已在「待导入」中".to_owned()
    };
    Ok(json!({"inbox":true,"message":message,"counted":counted}))
}

fn listen(tools: &atelier_audio::codec::ExternalTools, wem: &[u8]) -> Result<Value> {
    ensure!(wem.len() <= 8 << 20, "试听语音过大");
    let wav = tools.decode_wem_to_wav(wem).context("投稿语音解码失败")?;
    ensure!(wav.len() <= 32 << 20, "试听语音过长");
    Ok(json!({"url":format!("data:audio/wav;base64,{}",STANDARD.encode(wav))}))
}

pub fn request(
    context: &Mutex<AtelierContext>,
    tools: &atelier_audio::codec::ExternalTools,
    downloads: &Downloads,
    args: &Value,
) -> Result<Value> {
    let action = args[0].as_str().context("无效卡牌创意工坊操作")?;
    let params = &args[1];
    // Conversion owns the game lock. Progress queries must never wait behind it.
    if action == "download_progress" {
        return Ok(downloads.query(params));
    }
    if action == "cancel_download" {
        return Ok(downloads.cancel(params));
    }
    let transfer = if action == "download" {
        let total = if params.get("selection").is_some() {
            0
        } else {
            params["size"].as_u64().unwrap_or(0)
        };
        downloads.begin(params, total)?
    } else {
        None
    };
    let clip_index = || {
        params["index"]
            .as_u64()
            .filter(|n| *n < 1000)
            .context("语音序号无效")
    };
    if action == "voice" && params.get("id").is_none() {
        let clip = {
            let ctx = context.lock().unwrap_or_else(|e| e.into_inner());
            display::local_voice(&ctx, params, clip_index()? as usize)?
        };
        return listen(tools, &clip);
    }
    let (server, game) = {
        let ctx = context.lock().unwrap_or_else(|e| e.into_inner());
        if action == "installed" {
            return packs::workshop_installed(&ctx);
        }
        if action == "display" {
            return display::card_display(&ctx, params);
        }
        if action == "foil" && params.get("id").is_none() {
            return display::local_foil(&ctx, params);
        }
        (json!(ctx.server), ctx.persistent.clone())
    };
    if action == "info" {
        return Ok(json!({"platform":"pc","server":server,"version":VERSION}));
    }
    let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少当前用户配置目录")?)
        .join("Shadowverse-Atelier/workshop");
    if action == "cache" {
        return cache::manage(&profile, params["clear"].as_str().unwrap_or(""));
    }
    let url = endpoint()?;
    if action == "account" {
        return account::request(&profile, url, params);
    }
    #[cfg(workshop_local)]
    local::ensure_running()?;
    let client = account::client(&profile, url)?;
    let dir = cache::scratch(&profile, action).or_else(|_| tempfile::tempdir())?;
    let response = dir.path().join("reply");
    let id = params["id"].as_str().unwrap_or("");
    if matches!(
        action,
        "preview" | "voice" | "foil" | "download" | "remove" | "heart" | "comments"
    ) {
        ensure!(valid_hex(id, 32), "无效模组编号");
    }
    match action {
        "list" => client.list(params, dir.path(), &response),
        "updates" => client.updates(params, dir.path(), &response),
        "report" => client.report(params, dir.path(), &response),
        "comments" => {
            let body = serde_json::to_vec(&params["body"])?;
            ensure!(
                body.len() <= 8192 && params["body"].is_object(),
                "评论请求无效"
            );
            let file = dir.path().join("comments.json");
            fs::write(&file, body)?;
            client.json("POST", &format!("/{id}/comments"), Some(&file), &response)
        }
        "heart" => client.heart(id, params, dir.path(), &response),
        "remove" => client.json("DELETE", &format!("/{id}"), None, &response),
        "resubmit" => client.resubmit(params, dir.path(), &response),
        "publish" => {
            let replacement = replacement_target(params)?;
            let updating = params.get("updateId").is_some();
            let compact = client.preflight(
                params.get("resubmitId").is_some(),
                updating,
                card_keys(params, true)?.len() > 1,
                &response,
            )?;
            // Never hold the game lock across a network request or a file dialog.
            let (metadata, zip) = {
                let mut ctx = context.lock().unwrap_or_else(|e| e.into_inner());
                ensure!(
                    server == json!(ctx.server)
                        && (params["server"].is_null() || params["server"] == server),
                    "服务器模式已切换，请重新选择模组"
                );
                package(&mut ctx, params, replacement, dir.path())?
            };
            let body = upload::request(dir.path(), metadata, &zip, compact)?;
            client.json("POST", "", Some(&body), &response)
        }
        "voice" => {
            let suffix = format!(
                "/{id}/voice?index={}{}",
                clip_index()?,
                member_suffix(params, true)?
            );
            client.exchange("GET", &suffix, None, &response, 8 << 20)?;
            listen(tools, &fs::read(response)?)
        }
        "foil" => client.foil(id, params, &response),
        "preview" => {
            let mut suffix = format!("/{id}/preview");
            if let Some(v) = params["variant"].as_str().filter(|v| !v.is_empty()) {
                ensure!(valid_preview_variant(v), "无效预览类型");
                suffix.push_str(&format!("?variant={v}"));
            }
            suffix.push_str(&member_suffix(params, suffix.contains('?'))?);
            client.exchange("GET", &suffix, None, &response, 4 << 20)?;
            let bytes = fs::read(response)?;
            ensure!(
                bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
                "预览图格式无效"
            );
            if params["variant"] == "thumb" {
                if let Some(hash) = params["thumbHash"].as_str() {
                    cache::remember(&profile, hash, &bytes);
                }
            }
            Ok(json!({"url":format!("data:image/webp;base64,{}",STANDARD.encode(bytes))}))
        }
        "download" => {
            let result = download(
                &client,
                params,
                id,
                &response,
                (&server, game),
                context,
                transfer.as_ref(),
            );
            if transfer.as_ref().is_some_and(|p| p.cancelled()) {
                Ok(json!({"cancelled":true}))
            } else {
                result
            }
        }
        _ => bail!("无效卡牌创意工坊操作"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(windows, not(workshop_cloud_test)))]
    #[test]
    fn offline_crl_handling_is_limited_to_the_exact_workshop_origin() {
        for (url, allow_offline) in [
            ("https://svatelier.hyw.mom", true),
            ("https://svatelier.hyw.mom.invalid", false),
            ("https://svatelier.hyw.mom:444", false),
            ("http://127.0.0.1:18790", false),
        ] {
            let client = Client {
                url,
                token: String::new(),
                profile: None,
            };
            let (cmd, _ca) = client.curl("POST", 1024, "30").unwrap();
            let flags: Vec<_> = cmd.get_args().filter_map(|s| s.to_str()).collect();
            assert_eq!(flags.contains(&"--ssl-revoke-best-effort"), allow_offline);
            assert_eq!(flags.contains(&"=https"), url.starts_with("https:"));
            for unsafe_flag in [
                "-k",
                "--insecure",
                "--ssl-no-revoke",
                "--location",
                "--retry",
            ] {
                assert!(!flags.contains(&unsafe_flag));
            }
        }
    }

    #[test]
    fn all_reviewed_origins_can_target_either_pc_server() {
        for platform in ["android", "pc"] {
            for origin in ["cn", "global"] {
                for server in ["cn", "global"] {
                    let mut p = json!({"platform":platform,"server":origin,"targetPlatform":"pc",
                        "targetServer":server,"cardId":"10244110","status":"approved"});
                    assert_eq!(
                        download_source(&p, &json!(server)).unwrap(),
                        (platform, origin, "10244110")
                    );
                    let other = if server == "cn" { "global" } else { "cn" };
                    assert!(download_source(&p, &json!(other)).is_err());
                    for state in ["pending", "rejected"] {
                        p["status"] = json!(state);
                        assert!(download_source(&p, &json!(server)).is_err());
                    }
                }
            }
        }
    }

    #[test]
    fn collection_ids_are_exact_and_member_zero_is_not_the_cover() -> Result<()> {
        let mut post = json!({"key":"10244110","cardId":"10244110","cards":[
            {"key":"10244110","cardId":"10244110"},{"key":"10104110","cardId":"10104110"}
        ]});
        let get = json!({"cardId":"10244110","cardIds":["10244110","10104110"]});
        assert_eq!(card_keys(&post, true)?, vec!["10244110", "10104110"]);
        assert_eq!(card_keys(&post, true)?, card_keys(&get, false)?);
        post["cards"][1] = post["cards"][0].clone();
        assert!(card_keys(&post, true).is_err());
        assert!(card_keys(
            &json!({"cardId":"10104110","cardIds":["10244110","10104110"]}),
            false
        )
        .is_err());
        assert_eq!(member_suffix(&json!({}), false)?, "");
        assert_eq!(member_suffix(&json!({"member":0}), false)?, "?member=0");
        assert_eq!(member_suffix(&json!({"member":1}), true)?, "&member=1");
        for wrong in [json!(100), json!(-1), json!("1&member=0"), json!(1.1)] {
            assert!(member_suffix(&json!({"member":wrong}), true).is_err());
        }
        Ok(())
    }
    #[test]
    fn collection_export_excludes_private_files_and_requires_exact_members() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.zip");
        let result = dir.path().join("result.zip");
        let mut zip = ZipWriter::new(File::create(&source)?);
        let keys = BTreeSet::from(["10104110".to_owned(), "10244110".to_owned()]);
        for name in ["0", "1", "dat/private", "manifest"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            if name == "manifest" {
                zip.write_all(br#"[{"owner":"10244110"},{"owner":"10104110"}]"#)?;
            } else {
                zip.write_all(b"demo")?;
            }
        }
        zip.finish()?;
        let mut wrong = keys.clone();
        wrong.insert("10524120".to_owned());
        assert!(selected_zip(&source, &result, &wrong, None).is_err());
        selected_zip(&source, &result, &keys, None)?;
        let zip = ZipArchive::new(File::open(&result)?)?;
        assert_eq!(zip.len(), 3);
        assert!(zip
            .file_names()
            .all(|n| matches!(n, "manifest" | "0" | "1")));
        Ok(())
    }
    #[test]
    #[ignore = "requires an isolated fixture root, original game reader and local single-card test packages"]
    fn workshop_conversion_fixture() -> Result<()> {
        let root =
            PathBuf::from(std::env::var_os("ATELIER_CONVERSION_FIXTURE").context("fixture")?);
        let data = root.join("data");
        let ctx = AtelierContext::open(data.clone(), fs::read(root.join("candidate.bin"))?)?;
        let game = ctx.settings.game_path.as_ref().context("fixture path")?;
        let ctx = ctx.reader(game)?;
        let cases: Vec<Value> = serde_json::from_slice(&fs::read(root.join("cases.json"))?)?;
        for (i, case) in cases.iter().enumerate() {
            let owner = case["owner"].as_str().unwrap();
            let source = root.join(format!("{i}.zip"));
            let result = root.join(format!("{i}-converted.zip"));
            if case["export"] == true {
                single_card_zip(&source, &result, owner, Some(&ctx))?;
                continue;
            }
            let mut target = File::create(&result)?;
            let owners = if let Some(members) = case["owners"].as_array() {
                members
                    .iter()
                    .map(|k| k.as_str().unwrap())
                    .collect::<Vec<_>>()
            } else {
                vec![owner]
            };
            let converted = packs::convert_workshop_cards(
                &ctx,
                &source,
                &mut target,
                &owners,
                case["platform"].as_str().unwrap(),
                case["server"].as_str().unwrap(),
            );
            if case["invalid"] == true {
                assert!(converted.is_err());
                continue;
            }
            converted.with_context(|| format!("case {i} · {owner}"))?;
            drop(target);
            let mut zip = ZipArchive::new(File::open(&result)?)?;
            let rows: Vec<Value> = serde_json::from_reader(zip.by_name("manifest")?)?;
            ensure!(
                !rows.is_empty()
                    && owners
                        .iter()
                        .all(|key| rows.iter().any(|r| r["owner"] == *key))
                    && rows
                        .iter()
                        .all(|r| owners.contains(&r["owner"].as_str().unwrap())
                            && r["sourcePlatform"] == "pc"
                            && r["sourceServer"] == json!(ctx.server)),
                "目标来源错误"
            );
            for j in 0..rows.len() {
                ensure!(zip.by_name(&j.to_string())?.size() > 0, "缺少条目");
            }
            println!(
                "case {i} · {} -> {} · {} resources",
                case["platform"],
                ctx.server.label(),
                rows.len()
            );
            drop(zip);
            // Point every asset and backup at disposable copies before testing import.
            let scratch = tempfile::tempdir_in(&root)?;
            let session = scratch.path().join("data");
            fs::create_dir_all(&session)?;
            atelier_core::profiles::save_active_server(&session, ctx.server)?;
            let local = AtelierContext::open(session, ctx.base_key.clone())?;
            let mut local = local.reader(game)?;
            fs::create_dir_all(&local.data_dir)?;
            let folder = scratch.path().join("Persistent");
            fs::create_dir_all(&folder)?;
            local.persistent = Some(folder.clone());
            local.settings.path = scratch.path().join("backup");
            local.settings.game_path = Some(folder.clone());
            local.settings.previous.clear();
            for (name, asset) in local.assets.iter_mut() {
                let to = folder.join(asset.path.file_name().unwrap());
                if name == "Master/mastermemory.bytes"
                    || name == "shader"
                    || rows.iter().any(|r| r["name"] == *name)
                {
                    fs::copy(&asset.path, &to)?;
                }
                asset.path = to;
            }
            if case["inbox"] == true {
                let sha = hex::encode(Sha256::digest(fs::read(&source)?));
                let queue = |ctx: &AtelierContext| {
                    packs::queue_workshop(
                        ctx,
                        &source,
                        &owners,
                        case["platform"].as_str().unwrap(),
                        case["server"].as_str().unwrap(),
                        &sha,
                    )
                };
                ensure!(queue(&local)? && !queue(&local)?, "重复下载未去重");
                let inbox = local.data_dir.join("待导入");
                let files = fs::read_dir(&inbox)?.collect::<std::io::Result<Vec<_>>>()?;
                ensure!(files.len() == 1, "待导入目录有临时文件");
                let path = files[0].path();
                let token = path.file_stem().unwrap().to_str().unwrap();
                let list = || {
                    crate::backend::inbox::request(
                        &local,
                        &json!({"id":token,"op":"inbox-list-item"}),
                    )
                };
                let detail: Value = serde_json::from_slice(&list()?)?;
                ensure!(
                    detail["workshop"] == true
                        && detail["items"].as_array().unwrap().len() == owners.len(),
                    "待导入列表缺少卡牌"
                );
                println!("inbox: {}", detail["items"]);
                for item in detail["items"].as_array().unwrap() {
                    if let Some((_, n)) =
                        item["cover"].as_str().and_then(|s| s.split_once("&item="))
                    {
                        let png = crate::backend::inbox::request(
                            &local,
                            &json!({"id":token,"op":"inbox-preview","item":n.parse::<usize>()?}),
                        )?;
                        ensure!(png.starts_with(b"\x89PNG"), "预览不可用");
                    }
                }
                ensure!(
                    packs::apply_android_inbox(&mut local, token, &BTreeSet::new()).is_err()
                        && path.is_file(),
                    "空选择应保留队列"
                );
                for (pos, key) in owners.iter().enumerate() {
                    packs::apply_android_inbox(
                        &mut local,
                        token,
                        &BTreeSet::from([format!("cards-{key}")]),
                    )?;
                    ensure!(
                        path.is_file() == (pos + 1 < owners.len()),
                        "分次导入后队列错误"
                    );
                }
                ensure!(fs::read_dir(inbox)?.next().is_none(), "导入后有文件残留");
                continue;
            }
            packs::execute_pack_transfer(
                &mut local,
                packs::PackAction::Import,
                packs::PackScope {
                    cards: true,
                    ..Default::default()
                },
                if owners.len() > 1 {
                    None
                } else {
                    Some(owner.parse()?)
                },
                Some(&result),
                |_, _| {},
            )?;
        }
        Ok(())
    }
    #[test]
    fn preview_variants_are_bounded() {
        for kind in [
            "before",
            "after",
            "header",
            "headerAfter",
            "emblem",
            "faith",
        ] {
            for suffix in ["", "2", "3", "4"] {
                assert!(valid_preview_variant(&format!("{kind}{suffix}")));
            }
        }
        for bad in [
            "before1",
            "after5",
            "thumb2",
            "header1",
            "headerAfter5",
            "faith02",
            "emblem2&q=1",
        ] {
            assert!(!valid_preview_variant(bad));
        }
    }

    #[test]
    fn owner_key_is_persistent_and_server_scoped() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = credential(dir.path(), "http://127.0.0.1:18790")?;
        assert!(valid_hex(&a, 64));
        assert_eq!(credential(dir.path(), "http://127.0.0.1:18790")?, a);
        assert_ne!(a, credential(dir.path(), "https://example.org")?);
        Ok(())
    }

    #[test]
    fn thumbnail_hints_are_bounded_and_cannot_add_filters() -> Result<()> {
        let hash = "a".repeat(64);
        assert_eq!(
            query(&json!({"tiles":[hash]}))?,
            format!("?page=1&tiles=1.{hash}")
        );
        assert!(query(&json!({"tiles":["&mine=1"]})).is_err());
        assert!(query(&json!({"tiles":vec![hash;25]})).is_err());
        Ok(())
    }

    #[test]
    fn query_cannot_override_filters() -> Result<()> {
        let input = json!({"page":3,"server":"global","platform":"android","q":" 风+&mine=1 "});
        assert_eq!(
            query(&input)?,
            "?page=3&server=global&platform=android&q=%E9%A3%8E%2B%26mine%3D1"
        );
        assert!(query(&json!({"server":"cn&platform=pc"})).is_err());
        assert!(!valid_hex("00../other", 10));
        assert_eq!(query(&json!({"mine":true}))?, "?page=1&mine=1");
        assert_eq!(query(&json!({"mine":false,"scope":"queue"}))?, "?page=1");
        for scope in ["queue", "published"] {
            assert_eq!(
                query(&json!({"mine":true,"scope":scope}))?,
                format!("?page=1&mine=1&scope={scope}")
            );
        }
        assert!(query(&json!({"mine":true,"scope":"queue&mine=0"})).is_err());
        assert_eq!(query(&json!({"kind":""}))?, "?page=1");
        assert_eq!(query(&json!({"authorId":""}))?, "?page=1");
        assert_eq!(
            query(&json!({"following":true,"page":2}))?,
            "?page=2&following=1"
        );
        for args in [
            json!({"following":true,"favorites":true}),
            json!({"following":true,"mine":true}),
            json!({"following":"true"}),
            json!({"following":true,"authorId":"a".repeat(32)}),
        ] {
            assert!(query(&args).is_err());
        }
        for id in [
            json!("a".repeat(31)),
            json!("B".repeat(32)),
            json!("a&mine=1"),
            json!(1),
            Value::Null,
        ] {
            assert!(query(&json!({"authorId":id})).is_err());
        }
        assert!(query(&json!({"authorId":"a".repeat(32),"mine":true})).is_err());
        for kind in ["mod", "bundle"] {
            assert_eq!(
                query(&json!({"kind":kind}))?,
                format!("?page=1&kind={kind}")
            );
        }
        assert!(query(&json!({"kind":"bundle&mine=1"})).is_err());
        assert!(query(&json!({"kind":true})).is_err());
        for key in ["downloads", "hearts", "comments", "published", "name"] {
            for order in ["asc", "desc"] {
                assert_eq!(
                    query(&json!({"sort":key, "order":order}))?,
                    format!("?page=1&sort={key}&order={order}")
                );
            }
        }
        assert!(query(&json!({"sort":"name&mine=1"})).is_err());
        assert!(query(&json!({"order":"asc&mine=1"})).is_err());
        Ok(())
    }

    #[test]
    fn replacement_requires_a_complete_target() -> Result<()> {
        let id = "f".repeat(32);
        assert_eq!(replacement_target(&json!({"title":"首发"}))?, None);
        assert_eq!(
            replacement_target(&json!({"resubmitId":id,"revision":0}))?,
            Some((id.as_str(), 0))
        );
        for bad in [
            json!({"resubmitId":id}),
            json!({"revision":2}),
            json!({"resubmitId":"../other","revision":1}),
            json!({"resubmitId":id,"revision":-1}),
            json!({"resubmitId":id,"revision":1.5}),
            json!({"resubmitId":id,"revision":"1"}),
        ] {
            assert!(replacement_target(&bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn updates_do_not_become_new_posts_or_lose_their_change_log() -> Result<()> {
        let id = "d".repeat(32);
        let params = json!({"updateId":id,"revision":0,"changeLog":"  更新了卡面和闪卡。  "});
        assert_eq!(replacement_target(&params)?, Some((id.as_str(), 0)));
        assert!(replacement_target(&json!({"updateId":id,"resubmitId":id,"revision":1})).is_err());
        assert!(replacement_target(&json!({"updateId":id})).is_err());
        let mut meta = json!({});
        for bad in [
            json!({}),
            json!({"changeLog":"   "}),
            json!({"changeLog":"改".repeat(501)}),
        ] {
            assert!(add_change_log(&mut meta, &bad, true).is_err());
        }
        add_change_log(&mut meta, &params, true)?;
        assert_eq!(meta, json!({"changeLog":"更新了卡面和闪卡。"}));
        assert_eq!(
            query(&json!({"favorites":true,"server":"global"}))?,
            "?page=1&server=global&favorites=1"
        );
        let filter = json!({"workIds":[id],"cardIds":["10734120"]});
        assert_eq!(
            serde_json::from_slice::<Value>(&card_filter(&filter)?.unwrap())?,
            filter
        );
        assert!(card_filter(&json!({"workIds":[]})).is_err());
        assert!(card_filter(&json!({"workIds":["/other"]})).is_err());
        Ok(())
    }

    #[test]
    fn updates_are_batched_and_reports_are_scoped_to_the_reviewed_revision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let listener = std::thread::spawn(move || {
            let receive = || {
                server
                    .recv_timeout(std::time::Duration::from_secs(8))
                    .unwrap()
                    .unwrap()
            };
            let req = receive();
            assert_eq!(req.url(), "/v1/mods?page=9999999");
            req.respond(tiny_http::Response::from_string(
                r#"{"moderation":1,"resubmission":1}"#,
            ))
            .unwrap();
            for count in [50, 1] {
                let mut req = receive();
                assert_eq!(req.url(), "/v1/mods/updates");
                let body: Value = serde_json::from_reader(req.as_reader()).unwrap();
                assert_eq!(body.as_object().unwrap().len(), 1);
                let ids = body["ids"].as_array().unwrap();
                assert_eq!(ids.len(), count);
                let rows = ids
                    .iter()
                    .map(|id| json!({"id":id,"modVersion":2}))
                    .collect::<Vec<_>>();
                req.respond(tiny_http::Response::from_string(
                    json!({"items":rows}).to_string(),
                ))
                .unwrap();
            }
            let mut req = receive();
            assert_eq!(req.url(), format!("/v1/mods/{}/report", "f".repeat(32)));
            let body: Value = serde_json::from_reader(req.as_reader()).unwrap();
            assert_eq!(
                body,
                json!({"category":"其他","detail":"说明","revision":5})
            );
            req.respond(tiny_http::Response::from_string(r#"{"ok":true}"#))
                .unwrap();
        });
        let client = Client {
            url: &url,
            token: "0".repeat(64),
            profile: None,
        };
        let response = dir.path().join("response");
        assert!(client.preflight(false, true, false, &response).is_err());
        let ids = (1..=51).map(|i| format!("{i:032x}")).collect::<Vec<_>>();
        let response_body =
            client.updates(&json!({"ids":ids,"private":"local"}), dir.path(), &response)?;
        assert_eq!(response_body["items"].as_array().unwrap().len(), 51);
        let mut params =
            json!({"id":"f".repeat(32),"category":"其他","revision":5,"private":"local"});
        assert!(client.report(&params, dir.path(), &response).is_err());
        params["detail"] = json!(" 说明 ");
        assert_eq!(client.report(&params, dir.path(), &response)?["ok"], true);
        listener.join().unwrap();
        Ok(())
    }

    #[test]
    fn filter_is_explicit_and_bounded() -> Result<()> {
        assert_eq!(card_filter(&json!({"q":"A"}))?, None);
        assert_eq!(
            card_filter(&json!({"cardIds":[],"mine":true}))?,
            Some(br#"{"cardIds":[]}"#.to_vec())
        );
        for bad in [
            json!(null),
            json!("10244110"),
            json!([10244110]),
            json!(["01234567"]),
            json!(["1234567"]),
            json!(["1111111?"]),
        ] {
            assert!(card_filter(&json!({"cardIds":bad})).is_err());
        }
        assert!(card_filter(&json!({"cardIds":vec!["10244110"; 10_000]}))?.is_some());
        assert!(card_filter(&json!({"cardIds":vec!["10244110"; 10_001]})).is_err());
        Ok(())
    }

    #[test]
    fn foil_fetch_uses_the_selected_member_and_a_dedicated_size_limit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let id = "b".repeat(32);
        let payload = json!({"cardId":"10244110","effects":[
            {"art":"102441100","mode":"common:frost"},
            {"art":"102441101","mode":"102441102"}
        ]});
        let expected = payload.clone();
        let expected_id = id.clone();
        let listener = std::thread::spawn(move || {
            for (suffix, data) in [
                ("", format!("{expected}{}", " ".repeat(1 << 20))),
                ("?member=0", expected.to_string()),
                (
                    "?member=1",
                    r#"{"cardId":"10244110","effects":[{"art":"102441100","mode":"custom:{}"}]}"#
                        .to_owned(),
                ),
                ("?member=2", format!("{expected}{}", " ".repeat(4 << 20))),
            ] {
                let req = server
                    .recv_timeout(std::time::Duration::from_secs(8))
                    .unwrap()
                    .unwrap();
                assert_eq!(req.method(), &tiny_http::Method::Get);
                assert_eq!(req.url(), format!("/v1/mods/{expected_id}/foil{suffix}"));
                // An oversized response can close the connection before the last chunk.
                let _ = req.respond(tiny_http::Response::from_string(data));
            }
        });
        let client = Client {
            url: &url,
            token: "0".repeat(64),
            profile: None,
        };
        let path = dir.path().join("response");
        assert_eq!(client.foil(&id, &json!({}), &path)?, payload);
        assert_eq!(client.foil(&id, &json!({"member":0}), &path)?, payload);
        assert!(client.foil(&id, &json!({"member":1}), &path).is_err());
        assert!(client.foil(&id, &json!({"member":2}), &path).is_err());
        assert!(client.foil(&id, &json!({"member":100}), &path).is_err());
        listener.join().unwrap();
        Ok(())
    }

    #[test]
    fn hearts_send_explicit_state_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let id = "a".repeat(32);
        let client = Client {
            url: &url,
            token: "0".repeat(64),
            profile: None,
        };
        let reply = dir.path().join("reply");
        assert!(client
            .heart(&id, &json!({"hearted":1}), dir.path(), &reply)
            .is_err());
        let listener = std::thread::spawn(move || {
            for desired in [true, false] {
                let mut request = server
                    .recv_timeout(std::time::Duration::from_secs(8))
                    .unwrap()
                    .unwrap();
                assert_eq!(request.method(), &tiny_http::Method::Post);
                assert_eq!(request.url(), format!("/v1/mods/{}/heart", "a".repeat(32)));
                let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                assert_eq!(body, json!({"hearted":desired}));
                let state = json!({"hearted":desired, "hearts":u8::from(desired)});
                request
                    .respond(tiny_http::Response::from_string(state.to_string()))
                    .unwrap();
            }
        });
        for desired in [true, false] {
            let state = client.heart(
                &id,
                &json!({"hearted":desired,"hearts":500}),
                dir.path(),
                &reply,
            )?;
            assert_eq!(state["hearted"], desired);
            assert_eq!(state["hearts"], u8::from(desired));
        }
        listener.join().unwrap();
        Ok(())
    }

    #[test]
    fn filtered_list_posts_only_ids_and_preserves_query() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let listener = std::thread::spawn(move || {
            for expected in [false, true] {
                let mut req = server
                    .recv_timeout(std::time::Duration::from_secs(8))
                    .unwrap()
                    .unwrap();
                if expected {
                    assert_eq!(req.method(), &tiny_http::Method::Post);
                    assert_eq!(
                        req.url(),
                        "/v1/mods/query?page=2&server=cn&platform=pc&authorId=0123456789abcdef0123456789abcdef&kind=bundle&sort=name&order=asc&q=A%26B"
                    );
                    let mut payload = String::new();
                    req.as_reader().read_to_string(&mut payload).unwrap();
                    assert_eq!(payload, r#"{"cardIds":["10244110"]}"#);
                } else {
                    assert_eq!(req.method(), &tiny_http::Method::Get);
                    assert_eq!(
                        req.url(),
                        "/v1/mods?page=1&authorId=0123456789abcdef0123456789abcdef"
                    );
                }
                req.respond(tiny_http::Response::from_string(
                    r#"{"items":[{"authorId":"0123456789abcdef0123456789abcdef"}],"total":1,"moderation":1,"resubmission":1}"#,
                ))
                .unwrap();
            }
        });
        let client = Client {
            url: &url,
            token: "0".repeat(64),
            profile: None,
        };
        let path = dir.path().join("response");
        let author = "0123456789abcdef0123456789abcdef";
        let first = client.list(&json!({"authorId":author}), dir.path(), &path)?;
        assert_eq!(first["items"][0]["authorId"], author);
        let reply = client.list(
            &json!({"cardIds":["10244110"],"page":2,"q":"A&B","authorId":author,
            "server":"cn","platform":"pc","kind":"bundle","sort":"name","order":"asc"}),
            dir.path(),
            &path,
        )?;
        assert_eq!(reply["items"][0]["authorId"], author);
        assert_eq!(reply["moderation"], 1);
        assert_eq!(reply["resubmission"], 1);
        listener.join().unwrap();
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn resubmit_checks_support_and_sends_only_editable_fields() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let id = "a".repeat(32);
        let params = json!({
            "id":id, "revision":2, "title":"新版", "author":"作者", "description":"改好啦",
            "status":"approved", "cardId":"10244110", "preview":"unused"
        });
        let listener = std::thread::spawn(move || {
            let receive = || {
                server
                    .recv_timeout(std::time::Duration::from_secs(8))
                    .unwrap()
                    .unwrap()
            };
            for caps in [
                r#"{"moderation":1,"resubmission":1,"operations":{"submissionsOpen":false,"reason":"维护中"}}"#,
                r#"{"moderation":1}"#,
                r#"{"moderation":1,"resubmission":1}"#,
            ] {
                let req = receive();
                assert_eq!(req.method(), &tiny_http::Method::Get);
                assert_eq!(req.url(), "/v1/mods?page=9999999");
                req.respond(tiny_http::Response::from_string(caps)).unwrap();
            }
            let mut req = receive();
            assert_eq!(req.method(), &tiny_http::Method::Post);
            assert_eq!(req.url(), format!("/v1/mods/{id}/resubmit"));
            assert!(req
                .headers()
                .iter()
                .any(|h| h.field.equiv("Content-Type") && h.value.as_str() == "application/json"));
            let body: Value = serde_json::from_reader(req.as_reader()).unwrap();
            assert_eq!(
                body,
                json!({
                    "revision":2,"title":"新版","author":"作者","description":"改好啦"
                })
            );
            req.respond(tiny_http::Response::from_string(
                r#"{"item":{"status":"pending"}}"#,
            ))
            .unwrap();
        });
        let client = Client {
            url: &url,
            token: "a".repeat(64),
            profile: None,
        };
        let response = dir.path().join("reply");
        let error = client.resubmit(&params, dir.path(), &response).unwrap_err();
        assert!(error.to_string().contains("暂停投稿。维护中"));
        let error = client.resubmit(&params, dir.path(), &response).unwrap_err();
        assert!(error.to_string().contains("暂不支持重新提交"));
        let reply = client.resubmit(&params, dir.path(), &response)?;
        listener.join().unwrap();
        assert_eq!(reply["item"]["status"], "pending");
        Ok(())
    }

    #[test]
    fn sharing_removes_manual_files_and_rejects_other_owners() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.zip");
        let target = dir.path().join("output.zip");
        let mut zip = ZipWriter::new(File::create(&source)?);
        for file in ["0", "images/0.png", "dat/XX/master", "manifest"] {
            zip.start_file(
                file,
                zip::write::SimpleFileOptions::default().large_file(true),
            )?;
            zip.write_all(if file == "manifest" {
                br#"[{"owner":"10101010","kind":"resource","image":"images/0.png"}]"#
            } else {
                b"asset"
            })?;
        }
        drop(zip.finish()?);
        assert!(single_card_zip(&source, &target, "10101011", None).is_err());
        single_card_zip(&source, &target, "10101010", None)?;
        let mut zip = ZipArchive::new(File::open(target)?)?;
        assert_eq!(zip.len(), 3);
        assert!(zip.by_name("dat/XX/master").is_err());
        for file in ["0", "images/0.png"] {
            let mut data = Vec::new();
            zip.by_name(file)?.read_to_end(&mut data)?;
            assert_eq!(data, b"asset");
        }
        Ok(())
    }

    #[test]
    fn download_must_match_length_and_digest() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("download.zip");
        fs::write(&path, b"example")?;
        let hash = hex::encode(Sha256::digest(b"example"));
        verify_download(&path, 7, &hash)?;
        assert!(verify_download(&path, 8, &hash).is_err());
        fs::write(&path, b"Example")?;
        assert!(verify_download(&path, 7, &hash).is_err());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an isolated workshop on 127.0.0.1:18793, ATELIER_FIXTURE_AUTHOR and a single-card ATELIER_SMOKE_ZIP"]
    fn local_workshop_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source =
            PathBuf::from(std::env::var_os("ATELIER_SMOKE_ZIP").context("missing test archive")?);
        let mut original = ZipArchive::new(File::open(&source)?)?;
        let rows: Vec<Value> = serde_json::from_reader(original.by_name("manifest")?)?;
        let key = rows[0]["owner"].as_str().context("missing test card")?;
        let meta = serde_json::to_vec(&json!({
            "platform":"pc","server":"cn","version":VERSION,"cardId":key,
            "cardName":"本地联调","title":"单卡测试","author":"本机","tags":["卡面","闪卡"]
        }))?;
        let url = "http://127.0.0.1:18793";
        let token =
            std::env::var("ATELIER_FIXTURE_AUTHOR").context("missing local test account")?;
        ensure!(
            token
                .strip_prefix("ws1_")
                .is_some_and(|key| valid_hex(key, 64)),
            "invalid fixture account"
        );
        let client = Client {
            url,
            token,
            profile: None,
        };
        let response = dir.path().join("reply");
        let zip = dir.path().join("card.zip");
        single_card_zip(&source, &zip, key, None)?;
        let body = envelope(dir.path(), &meta, &zip)?;
        let result = client.json("POST", "", Some(&body), &response)?;
        let item = &result["item"];
        let id = item["id"].as_str().context("missing workshop ID")?;
        assert!(valid_hex(id, 32));
        assert_eq!(item["cardId"], key);
        let filter = query(&json!({"platform":"pc","server":"cn","mine":true,"q":"单卡测试"}))?;
        let list = client.json("GET", &filter, None, &response)?;
        assert_eq!(list["items"][0]["id"], id);
        assert_eq!(list["items"][0]["mine"], true);
        for kind in ["thumb", "before", "after", "header"] {
            client.exchange(
                "GET",
                &format!("/{id}/preview?variant={kind}"),
                None,
                &response,
                4 << 20,
            )?;
            assert_eq!(fs::read(&response)?.get(8..12), Some(b"WEBP".as_slice()));
        }
        assert_eq!(item["status"], "pending");
        let public = client.json("GET", &filter.replace("&mine=1", ""), None, &response)?;
        assert_eq!(public["moderation"], 1);
        assert_eq!(public["total"], 0);
        assert!(client
            .exchange("GET", &format!("/{id}/download"), None, &response, MAX_ZIP)
            .is_err());
        client.json("DELETE", &format!("/{id}"), None, &response)?;
        assert_eq!(client.json("GET", &filter, None, &response)?["total"], 0);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_upload_preserves_body_and_maps_errors() -> Result<()> {
        let server = tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let dir = tempfile::tempdir()?;
        let body = dir.path().join("request");
        let result = dir.path().join("reply");
        let payload = b"\x00\x00\x00\x02{}PK\x03\x04";
        fs::write(&body, payload)?;
        let token = "a".repeat(64);
        let expected = format!("Bearer {token}");
        let listener = std::thread::spawn(move || {
            let mut req = server
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
                .unwrap();
            assert_eq!(req.method(), &tiny_http::Method::Post);
            assert_eq!(req.url(), "/v1/mods");
            assert!(req
                .headers()
                .iter()
                .any(|h| h.field.equiv("Authorization") && h.value.as_str() == expected));
            let mut received = Vec::new();
            req.as_reader().read_to_end(&mut received).unwrap();
            assert_eq!(received, payload);
            req.respond(
                tiny_http::Response::from_string(json!({"error":"测试拒绝"}).to_string())
                    .with_status_code(400),
            )
            .unwrap();
        });
        let client = Client {
            url: &url,
            token,
            profile: None,
        };
        let error = client.json("POST", "", Some(&body), &result).unwrap_err();
        listener.join().unwrap();
        assert_eq!(error.to_string(), "测试拒绝");
        Ok(())
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires an isolated directory of three-card desktop ZIP fixtures"]
fn selected_integration_fixture() -> Result<()> {
    let dir = PathBuf::from(
        std::env::var_os("ATELIER_TEST_FIXTURES").context("missing fixture directory")?,
    );
    let keys = BTreeSet::from(["90001120".into(), "90001130".into(), "90001140".into()]);
    for n in [0, 5, 15] {
        selected_zip(
            &dir.join(format!("snow-{n}.zip")),
            &dir.join(format!("publish-{n}.zip")),
            &keys,
            None,
        )?;
    }
    Ok(())
}
