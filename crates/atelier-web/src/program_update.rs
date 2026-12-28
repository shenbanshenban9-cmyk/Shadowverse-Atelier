use super::{fetch_json, program_release, version_numbers, ProgramUpdate, RELEASE_API};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub(super) const LIMIT: u64 = 512 << 20;
const REPO: &str = "https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/releases";
const PS_CORE: &str = include_str!("../../../installer/install-core.ps1");
const PS_APPLY: &str = include_str!("../../../installer/apply-in-app.ps1");

fn system_command(name: &str) -> Result<Command> {
    let root = std::env::var_os("SystemRoot").context("找不到 Windows 系统目录")?;
    let mut cmd = Command::new(PathBuf::from(root).join("System32").join(name));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    Ok(cmd)
}

fn https() -> Result<Command> {
    let mut curl = system_command("curl.exe")?;
    curl.args([
        "--disable",
        "--fail",
        "--silent",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "8",
        "--user-agent",
        concat!("Shadowverse-Atelier/", env!("ATELIER_VERSION")),
    ]);
    Ok(curl)
}

pub(super) fn digest(s: &str) -> Result<String> {
    ensure!(
        s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "无效的 SHA-256 校验值"
    );
    Ok(s.to_ascii_lowercase())
}

fn small(url: &str) -> Result<String> {
    let output = https()?
        .args(["--max-time", "10", "--max-filesize", "65536", url])
        .output()?;
    ensure!(
        output.status.success() && output.stdout.len() <= 65536,
        "无法获取 GitHub 版本信息"
    );
    Ok(String::from_utf8(output.stdout)?)
}

// Only accept a single, versioned Windows asset. Never take a URL or path from a response.
fn checksum_asset(body: &str) -> Result<(String, String)> {
    let mut matches = body
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let (sha, name) = line.split_once(char::is_whitespace)?;
            let version = name
                .trim()
                .strip_prefix("Shadowverse-Atelier-v")?
                .strip_suffix("-Windows.zip")?;
            Some((version, sha))
        });
    let (version, sha) = matches.next().context("校验清单缺少 Windows 安装包")?;
    ensure!(matches.next().is_none(), "校验清单包含多个 Windows 安装包");
    version_numbers(version)?;
    Ok((version.to_owned(), digest(sha)?))
}

fn fallback() -> Result<Option<ProgramUpdate>> {
    let text = small(&format!("{REPO}/latest/download/SHA256.txt"))?;
    let (version, sha) = checksum_asset(&text)?;
    if version_numbers(&version)? <= version_numbers(env!("ATELIER_VERSION"))? {
        return Ok(None);
    }
    let notes=small(&format!("https://raw.githubusercontent.com/shenbanshenban9-cmyk/Shadowverse-Atelier/v{version}/docs/release/v{version}.md")).unwrap_or_default();
    Ok(Some(ProgramUpdate {
        url: format!("{REPO}/download/v{version}/Shadowverse-Atelier-v{version}-Windows.zip"),
        notes: notes.chars().take(16384).collect(),
        version,
        size: 0,
        sha256: Some(sha),
    }))
}

pub(super) fn latest() -> Result<Option<ProgramUpdate>> {
    let mut update = match fetch_json(RELEASE_API) {
        Ok(doc) if !doc.is_null() => program_release(&doc)?,
        _ => return fallback(),
    };
    if let Some(release) = &mut update {
        if release.sha256.is_none() {
            let (version, sha) = checksum_asset(&small(&format!(
                "{REPO}/download/v{}/SHA256.txt",
                release.version
            ))?)?;
            ensure!(release.version == version, "版本与校验清单不符");
            release.sha256 = Some(sha);
        }
    }
    Ok(update)
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Downloading,
    Verifying,
    Ready(TempDir),
    Installing,
    Cancelled,
    Failed(String),
}

#[derive(Default)]
struct Job {
    phase: Phase,
    child: Option<Child>,
    received: u64,
    total: u64,
}

#[derive(Default)]
pub(super) struct Transfer(Arc<Mutex<Job>>);

fn lock(m: &Mutex<Job>) -> std::sync::MutexGuard<'_, Job> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Transfer {
    pub(super) fn pending(&self) -> bool {
        matches!(
            lock(&self.0).phase,
            Phase::Downloading | Phase::Verifying | Phase::Ready(_) | Phase::Installing
        )
    }
    pub(super) fn status(&self) -> Value {
        let j = lock(&self.0);
        let state = match &j.phase {
            Phase::Idle => "idle",
            Phase::Downloading => "downloading",
            Phase::Verifying => "verifying",
            Phase::Ready(_) => "ready",
            Phase::Installing => "installing",
            Phase::Cancelled => "cancelled",
            Phase::Failed(_) => "failed",
        };
        let error = if let Phase::Failed(err) = &j.phase {
            err.as_str()
        } else {
            ""
        };
        json!({"state":state,"received":j.received,"total":j.total,"error":error})
    }

    pub(super) fn start(&mut self, update: ProgramUpdate) -> Result<()> {
        ensure!(!self.pending(), "已在处理程序更新");
        ensure!(update.sha256.is_some(), "安装包缺少校验值，请重新检查");
        let state = Arc::new(Mutex::new(Job {
            phase: Phase::Downloading,
            total: update.size,
            ..Job::default()
        }));
        let worker = state.clone();
        thread::Builder::new()
            .name("program-download".into())
            .spawn(move || {
                let result = download(&worker, &update);
                let mut j = lock(&worker);
                if let Some(mut child) = j.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                if !matches!(j.phase, Phase::Cancelled) {
                    j.phase = match result {
                        Ok(dir) => Phase::Ready(dir),
                        Err(e) => Phase::Failed(e.to_string()),
                    };
                }
            })?;
        self.0 = state;
        Ok(())
    }

    pub(super) fn cancel(&self) -> Result<()> {
        let mut j = lock(&self.0);
        ensure!(!matches!(j.phase, Phase::Installing), "正在安装，无法取消");
        j.phase = Phase::Cancelled;
        if let Some(child) = &mut j.child {
            let _ = child.kill();
        }
        Ok(())
    }

    pub(super) fn install(&self, update: &ProgramUpdate) -> Result<()> {
        let mut j = lock(&self.0);
        let Phase::Ready(dir) = &j.phase else {
            bail!("请先下载并完成校验")
        };
        launch(dir.path(), update)?;
        if let Phase::Ready(dir) = std::mem::replace(&mut j.phase, Phase::Installing) {
            // The helper owns the directory only after its readiness handshake.
            let _ = dir.keep();
        }
        Ok(())
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        let _ = self.cancel();
    }
}

fn download(state: &Mutex<Job>, update: &ProgramUpdate) -> Result<TempDir> {
    let dir = tempfile::Builder::new()
        .prefix("AtelierUpdate-")
        .rand_bytes(14)
        .tempdir()?;
    let mut file = fs::File::create_new(dir.path().join("package.zip"))?;
    let cap = if update.size == 0 { LIMIT } else { update.size };
    let mut stream = {
        let mut j = lock(state);
        ensure!(matches!(j.phase, Phase::Downloading), "已取消");
        let mut child = https()?
            .args([
                "--max-time",
                "600",
                "--speed-time",
                "30",
                "--speed-limit",
                "1024",
                "--max-filesize",
                &cap.to_string(),
                &update.url,
            ])
            .stdout(Stdio::piped())
            .spawn()
            .context("无法启动系统下载组件")?;
        let stream = child.stdout.take().context("无法读取安装包")?;
        j.child = Some(child);
        stream
    };
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    let mut size = 0;
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= cap, "安装包超出预期大小");
        file.write_all(&buf[..n])
            .context("无法保存安装包，请检查磁盘空间")?;
        hash.update(&buf[..n]);
        let mut j = lock(state);
        ensure!(matches!(j.phase, Phase::Downloading), "已取消");
        j.received = size;
    }
    let mut child = lock(state).child.take().context("下载已停止")?;
    ensure!(child.wait()?.success(), "下载中断，请检查网络后重试");
    lock(state).begin_verify()?;
    file.sync_all()?;
    verify(update, size, &hex::encode(hash.finalize()))?;
    Ok(dir)
}

impl Job {
    fn begin_verify(&mut self) -> Result<()> {
        ensure!(matches!(self.phase, Phase::Downloading), "已取消");
        self.phase = Phase::Verifying;
        Ok(())
    }
}

fn verify(update: &ProgramUpdate, size: u64, hash: &str) -> Result<()> {
    ensure!(
        size > 0 && size <= LIMIT && (update.size == 0 || size == update.size),
        "安装包大小不一致，请重新下载"
    );
    ensure!(
        update.sha256.as_deref() == Some(hash),
        "安装包 SHA-256 校验失败，请重新下载"
    );
    Ok(())
}

fn launch(dir: &Path, update: &ProgramUpdate) -> Result<()> {
    let exe = std::env::current_exe()?;
    ensure!(
        exe.file_name().is_some_and(|s| s == "影之工坊.exe"),
        "请从影之工坊主程序安装更新"
    );
    let app = exe
        .parent()
        .context("无法识别程序目录")?
        .to_str()
        .context("程序路径无效")?;
    let app = app.strip_prefix(r"\\?\").unwrap_or(app);
    let core = PS_CORE.replace("__ATELIER_INSTALLER_VERSION__", env!("ATELIER_VERSION"));
    for (name, body) in [
        ("install-core.ps1", core.as_str()),
        ("apply-in-app.ps1", PS_APPLY),
    ] {
        let path = dir.join(name);
        let script = format!("\u{feff}{}", body.trim_start_matches('\u{feff}'));
        if path.exists() {
            ensure!(
                fs::read(&path)? == script.as_bytes(),
                "更新助手文件已变化，请重新下载"
            );
        } else {
            fs::File::create_new(path)?.write_all(script.as_bytes())?;
        }
    }
    let ready = dir.join("ready");
    ensure!(!ready.exists(), "另一个更新已开始");
    let mut child = system_command("WindowsPowerShell/v1.0/powershell.exe")?
        .current_dir(std::env::temp_dir())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "RemoteSigned",
            "-File",
        ])
        .arg(dir.join("apply-in-app.ps1"))
        .args([
            "-AppDirectory",
            app,
            "-ParentId",
            &std::process::id().to_string(),
            "-Version",
            &update.version,
            "-Sha256",
            update.sha256.as_deref().context("无法核对升级包")?,
        ])
        .stdout(Stdio::null())
        .spawn()
        .context("无法启动更新助手")?;
    let start = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            let msg = fs::read_to_string(dir.join("error.txt")).unwrap_or_default();
            let _ = fs::remove_file(dir.join("error.txt"));
            if msg.is_empty() {
                bail!("无法准备安装，请确认当前目录可写，或使用官方安装器更新");
            }
            bail!("{}", msg.chars().take(300).collect::<String>());
        }
        if ready.is_file() {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(40) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("准备更新超时，原程序未修改");
        }
        thread::sleep(Duration::from_millis(80));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_version_and_digest() {
        let hash = "b".repeat(64);
        let line = format!("{hash}  Shadowverse-Atelier-v2.0.1-Windows.zip");
        assert_eq!(
            checksum_asset(&format!("abc  other.exe\n{line}\r\n")).unwrap(),
            ("2.0.1".into(), hash.clone())
        );
        assert_eq!(
            checksum_asset(&line.replace("2.0.1", "1.3.3.1")).unwrap().0,
            "1.3.3.1"
        );
        for bad in [
            line.replace("2.0.1", "1.3.3.1.1"),
            line.replace("2.0.1", "../1"),
            line.replace(&hash, "abcd"),
            format!("{line}\n{line}"),
            line.replace("Atelier", "Other"),
        ] {
            assert!(checksum_asset(&bad).is_err());
        }
        let info = ProgramUpdate {
            version: "2.0.1".into(),
            url: String::new(),
            notes: String::new(),
            size: 54,
            sha256: Some(hash.clone()),
        };
        assert!(verify(&info, 54, &hash).is_ok());
        assert!(verify(&info, 55, &hash).is_err());
        assert!(verify(&info, 54, &"a".repeat(64)).is_err());
    }
    #[test]
    fn cancel_before_verify_cannot_install() {
        let transfer = Transfer::default();
        lock(&transfer.0).phase = Phase::Downloading;
        assert!(transfer.pending());
        transfer.cancel().unwrap();
        assert!(!transfer.pending());
        assert!(lock(&transfer.0).begin_verify().is_err());
        assert_eq!(transfer.status()["state"], "cancelled");
    }
}
