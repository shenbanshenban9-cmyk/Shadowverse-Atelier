//! Per-context diagnostics. Nothing is written until explicitly requested.
use crate::{
    transaction::{atomic_write, sibling},
    Result, VERSION,
};
use anyhow::{ensure, Context};
use chrono::{DateTime, Duration, Local, SecondsFormat, Utc};
use regex::{Captures, Regex, RegexBuilder};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};
use zip::{write::SimpleFileOptions, ZipWriter};

const MAX_LOG: usize = 2 * 1024 * 1024;
pub const MAX_EXPORT: usize = 50 * 1024 * 1024;
pub(crate) fn now() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Millis, false)
}
fn identifier() -> Result<String> {
    let mut bytes = [0; 6];
    getrandom::fill(&mut bytes)?;
    Ok(hex::encode(bytes))
}

#[derive(Clone)]
pub struct Redactor {
    paths: Vec<(String, Regex, String)>,
    secret: Regex,
    fields: Regex,
    bearer: Regex,
    session: Regex,
    numbers: Regex,
    data_url: Regex,
}
impl Default for Redactor {
    fn default() -> Self {
        let secrets = r"password|passwd|pwd|token|access_token|refresh_token|authorization|cookie|api[._-]?key|secret|密码|密钥|令牌";
        let fields = format!(
            r#"(?i)(["']?(?:{secrets})["']?\s*[:=]\s*)(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^\s&,;}}\]]+)"#
        );
        let mut this = Self {
            paths: Vec::new(),
            secret: Regex::new(&format!("(?i){secrets}")).unwrap(),
            fields: Regex::new(&fields).unwrap(),
            bearer: Regex::new(r"(?i)(bearer\s+)[a-z0-9._~+/=-]+").unwrap(),
            session: Regex::new(r"(?i)\b[0-9a-f]{32}\b").unwrap(),
            // Match long numbers first, including those beginning with a phone prefix.
            numbers: Regex::new(r"[0-9]{17}[Xx]|[0-9]{16,19}|(?:\+?86[- ]?)?1[3-9][0-9]{9}")
                .unwrap(),
            data_url: Regex::new(r#"(?i)data:[^\s"'<>]*,[^\s"'<>]*"#).unwrap(),
        };
        if let Some(home) = std::env::home_dir() {
            this.add(&home, "<用户目录>".into());
        }
        this
    }
}
impl Redactor {
    fn add(&mut self, path: &Path, label: String) {
        let path = path.to_string_lossy().replace('\\', "/");
        if path.is_empty()
            || self
                .paths
                .iter()
                .any(|(p, _, _)| p.eq_ignore_ascii_case(&path))
        {
            return;
        }
        let pattern = path
            .split('/')
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"(?:/|\\{1,2})");
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(true)
            .build()
            .expect("escaped local path");
        self.paths.push((path, re, label));
        self.paths.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    }
    pub fn register_path(&mut self, path: &Path) {
        self.add(path, format!("<本地目录{}>", self.paths.len()));
    }
    pub fn redact(&self, text: &str) -> String {
        let mut s = text.to_owned();
        for (_, pattern, label) in &self.paths {
            if pattern.is_match(&s) {
                s = pattern.replace_all(&s, label.as_str()).into_owned();
            }
        }
        let s = self.data_url.replace_all(&s, "<data-url>");
        let s = self.session.replace_all(&s, "<会话令牌>");
        let s = self.bearer.replace_all(&s, "${1}<已隐藏>");
        let s = self.fields.replace_all(&s, "${1}<已隐藏>");
        self.numbers
            .replace_all(&s, |caps: &Captures<'_>| {
                let m = caps.get(0).unwrap();
                if s[..m.start()].ends_with(|c: char| c.is_ascii_digit())
                    || s[m.end()..].starts_with(|c: char| c.is_ascii_digit())
                {
                    return m.as_str().to_owned();
                }
                match m.len() {
                    18 => "<证件号码>",
                    16..=19 => "<长号码>",
                    _ => "<手机号>",
                }
                .to_owned()
            })
            .into_owned()
    }
    pub fn safe(&self, value: &Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| {
                        let v = if self.secret.is_match(k) {
                            json!("<已隐藏>")
                        } else {
                            self.safe(v)
                        };
                        (self.redact(k), v)
                    })
                    .collect(),
            ),
            Value::Array(values) => {
                Value::Array(values.iter().take(100).map(|v| self.safe(v)).collect())
            }
            Value::String(s) if s.starts_with("data:") => {
                json!({"type":"data-url","characters":s.chars().count()})
            }
            Value::String(s) => Value::String(self.redact(s)),
            Value::Number(n) if n.is_u64() => {
                let text = n.to_string();
                let clean = self.redact(&text);
                if text == clean {
                    value.clone()
                } else {
                    clean.into()
                }
            }
            _ => value.clone(),
        }
    }
}

pub struct DiagnosticStore {
    dir: PathBuf,
    session: String,
    redactor: Mutex<Redactor>,
}
fn level_index(level: &str) -> Option<usize> {
    ["DEBUG", "INFO", "WARN", "ERROR"]
        .iter()
        .position(|&l| l == level)
}
fn tail(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(limit)))?;
    let mut data = vec![];
    file.take(limit).read_to_end(&mut data)?;
    Ok(data)
}
impl DiagnosticStore {
    pub fn new(data_dir: &Path) -> Result<Self> {
        let mut redactor = Redactor::default();
        redactor.register_path(data_dir);
        Ok(Self {
            dir: data_dir.to_owned(),
            session: identifier()?,
            redactor: Mutex::new(redactor),
        })
    }
    pub(crate) fn for_directory(&self, dir: &Path) -> Self {
        let mut redactor = self.lock().clone();
        redactor.register_path(dir);
        Self {
            dir: dir.to_owned(),
            session: self.session.clone(),
            redactor: Mutex::new(redactor),
        }
    }
    fn lock(&self) -> MutexGuard<'_, Redactor> {
        self.redactor.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn register_path(&self, path: &Path) {
        self.lock().register_path(path);
    }
    fn log(&self, n: u8) -> PathBuf {
        self.dir.join(if n == 0 {
            "app.log".to_owned()
        } else {
            format!("app.log.{n}")
        })
    }
    pub fn record(
        &self,
        message: &str,
        level: &str,
        module: &str,
        code: &str,
        context: Value,
    ) -> Result<String> {
        ensure!(level_index(level).is_some(), "无效的日志级别");
        let id = identifier()?;
        let guard = self.lock();
        let entry = guard.safe(&json!({
            "time": now(), "level": level, "event_id": id, "session_id": self.session,
            "operation_id": "", "module": module, "thread": std::thread::current().name(),
            "code": code, "message": message, "context": context
        }));
        let mut bytes = serde_json::to_vec(&entry)?;
        bytes.push(b'\n');
        ensure!(bytes.len() <= MAX_LOG, "单条日志超过 2 MiB");
        fs::create_dir_all(&self.dir)?;
        let path = self.log(0);
        if path.is_file() && path.metadata()?.len() + bytes.len() as u64 > MAX_LOG as u64 {
            for n in (0..5).rev() {
                if self.log(n).is_file() {
                    fs::rename(self.log(n), self.log(n + 1))?;
                }
            }
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?
            .write_all(&bytes)?;
        Ok(id)
    }
    pub fn lifecycle(&self, clean: bool) -> Result<()> {
        let marker = self.dir.join("session-state.json");
        let previous: Value = fs::read(&marker)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if !clean {
            let unclean = previous["clean"] == false;
            self.record(
                "程序启动",
                if unclean { "WARN" } else { "INFO" },
                "lifecycle",
                if unclean { "W_UNCLEAN" } else { "I_STARTUP" },
                json!({"previous_session":previous}),
            )?;
        }
        let last = if clean {
            json!(now())
        } else {
            previous["last_clean_exit"].clone()
        };
        atomic_write(
            &marker,
            &serde_json::to_vec(
                &json!({"session_id":self.session,"time":now(),"clean":clean,"last_clean_exit":last}),
            )?,
        )
    }
    pub fn environment(&self, settings: &Value, game: &Value) -> Value {
        self.lock().safe(&json!({
            "app": "影之工坊", "version": VERSION, "session_id": self.session, "time": now(),
            "os": std::env::consts::OS, "architecture": std::env::consts::ARCH,
            "hardware": {"logical_cpus": std::thread::available_parallelism().ok().map(|n| n.get())},
            "server": game["server"], "settings": settings, "game": game
        }))
    }
    pub fn preview(&self, environment: &Value) -> Result<Value> {
        let r = self.lock();
        let mut records = vec![];
        let mut files = vec![];
        for n in 0..=5 {
            let path = self.log(n);
            if !path.is_file() {
                continue;
            }
            files.push(path.file_name().unwrap().to_string_lossy().into_owned());
            if n == 0 {
                for line in tail(&path, MAX_LOG as u64)?
                    .rsplit(|b| *b == b'\n')
                    .filter(|l| !l.is_empty())
                    .take(25)
                {
                    if let Ok(row) = serde_json::from_slice(line) {
                        records.push(r.safe(&row));
                    }
                }
            }
        }
        records.reverse();
        files.extend(
            [
                "env.json",
                "settings.json",
                "session-state.json",
                "问题描述.txt",
                "manifest.txt",
            ]
            .map(str::to_owned),
        );
        Ok(json!({
            "recent_records": records, "files": files, "environment": r.safe(environment),
            "note": "最近 7 天操作与错误、脱敏配置和运行环境。最多 50 MiB。"
        }))
    }
    fn recent(&self, r: &Redactor, minimum: usize) -> Result<Vec<u8>> {
        let cutoff = Utc::now() - Duration::days(7);
        let mut rows = vec![];
        let mut used = 0;
        for n in 0..=5 {
            let path = self.log(n);
            if !path.is_file() {
                continue;
            }
            for line in tail(&path, MAX_LOG as u64)?.rsplit(|b| *b == b'\n') {
                let Ok(row) = serde_json::from_slice::<Value>(line) else {
                    continue;
                };
                let Some(time) = row["time"]
                    .as_str()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                else {
                    continue;
                };
                if time < cutoff || row["level"].as_str().and_then(level_index) < Some(minimum) {
                    continue;
                }
                let mut data = serde_json::to_vec(&r.safe(&row))?;
                data.push(b'\n');
                used += data.len();
                if used <= 24 * 1024 * 1024 {
                    rows.push(data);
                }
            }
        }
        rows.reverse();
        Ok(rows.concat())
    }
    pub fn export(
        &self,
        target: &Path,
        description: &str,
        minimum: &str,
        environment: &Value,
    ) -> Result<()> {
        let level = level_index(minimum).context("无效的日志级别")?;
        let r = self.lock();
        let mut files = BTreeMap::new();
        files.insert("app.log", self.recent(&r, level)?);
        for (path, name) in [
            (
                self.dir.join("resource-errors.log"),
                "legacy/resource-errors.log",
            ),
            (
                self.dir.join("desktop-errors.log"),
                "legacy/desktop-errors.log",
            ),
            (
                std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .or_else(std::env::home_dir)
                    .unwrap_or_default()
                    .join("SZBCraft/startup-error.log"),
                "crash/startup-error.log",
            ),
        ] {
            if path.is_file() && !path.is_symlink() {
                files.insert(
                    name,
                    r.redact(&String::from_utf8_lossy(&tail(&path, 4_000_000)?))
                        .into_bytes(),
                );
            }
        }
        let env = r.safe(environment);
        files.insert("env.json", serde_json::to_vec_pretty(&env)?);
        files.insert(
            "settings.json",
            serde_json::to_vec_pretty(&env["settings"])?,
        );
        let marker = self.dir.join("session-state.json");
        if marker.is_file() {
            files.insert(
                "session-state.json",
                serde_json::to_vec(&r.safe(&serde_json::from_slice(&fs::read(marker)?)?))?,
            );
        }
        files.insert(
            "问题描述.txt",
            r.redact(&description.chars().take(8000).collect::<String>())
                .into_bytes(),
        );
        drop(r);
        let entries: Vec<_> = files.iter().map(|(name, b)| {
            json!({"name": name, "bytes": b.len(), "sha256": hex::encode(Sha256::digest(b))})
        }).collect();
        let manifest = json!({
            "app": "影之工坊", "version": VERSION, "time": now(), "session_id": self.session,
            "minimum_level": minimum, "retention_days": 7, "limit_bytes": MAX_EXPORT, "files": entries
        });
        files.insert("manifest.txt", serde_json::to_vec_pretty(&manifest)?);
        let error = "诊断报告超过 50 MiB，请提高最低日志级别后重试";
        ensure!(
            files.values().map(Vec::len).sum::<usize>() <= MAX_EXPORT,
            error
        );
        let mut tmp = sibling(target)?;
        let mut zip = ZipWriter::new(&mut tmp);
        for (name, bytes) in files {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )?;
            zip.write_all(&bytes)?;
        }
        zip.finish()?;
        ensure!(tmp.as_file().metadata()?.len() <= MAX_EXPORT as u64, error);
        tmp.persist(target)?;
        Ok(())
    }
}
