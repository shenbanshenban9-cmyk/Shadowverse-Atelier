use crate::backend::{inbox, usb};
use anyhow::{ensure, Context, Result};
use atelier_core::{packs, AtelierContext};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, Write},
    net::{IpAddr, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::Duration,
};

const PACKAGE: &str = "com.atelier.android";
const ACTION: &str = "com.atelier.android.USB_IMPORT";

pub fn addresses() -> Vec<String> {
    let mut found = vec![];
    if let Ok(socket) = UdpSocket::bind(("0.0.0.0", 0)) {
        if socket.connect(("192.0.2.1", 9)).is_ok() {
            if let Ok(address) = socket.local_addr() {
                found.push(address.ip());
            }
        }
    }
    if let Ok(host) = std::env::var("COMPUTERNAME") {
        if let Ok(addresses) = (host.as_str(), 0).to_socket_addrs() {
            found.extend(addresses.map(|a| a.ip()));
        }
    }
    let mut result = vec![];
    for ip in found {
        if let IpAddr::V4(address) = ip {
            let text = address.to_string();
            if address.is_private() && !result.contains(&text) {
                result.push(text);
            }
        }
    }
    result
}

fn run(assets: &Path, serial: &str, args: &[&str], timeout: u64) -> Result<String> {
    ensure!(
        !serial.is_empty()
            && serial
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        "无效设备编号"
    );
    let mut command = vec!["-s".to_owned(), serial.to_owned()];
    command.extend(args.iter().map(|arg| arg.to_string()));
    usb::run(assets, &command, Duration::from_secs(timeout))
}

pub struct Session {
    process: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    work: tempfile::TempDir,
    reverse: Option<(PathBuf, String, String)>,
    pub qr: String,
    pub warnings: Vec<String>,
}

impl Session {
    fn call(&mut self, value: Value) -> Result<Value> {
        let input = self.input.as_mut().context("连接已关闭，请重新扫码")?;
        serde_json::to_writer(&mut *input, &value)?;
        writeln!(input)?;
        input.flush()?;
        let mut line = String::new();
        self.output.read_line(&mut line)?;
        let reply: Value = serde_json::from_str(&line)?;
        ensure!(
            reply.get("error").is_none(),
            "{}",
            reply["error"].as_str().unwrap_or("连接失败")
        );
        Ok(reply)
    }
    pub fn start(
        ctx: &AtelierContext,
        assets: &Path,
        keys: &BTreeSet<String>,
        ip: &str,
        serial: &str,
    ) -> Result<Self> {
        let work = tempfile::tempdir_in(&ctx.data_dir)?;
        let warnings = if keys.is_empty() {
            vec![]
        } else {
            packs::export_android(ctx, keys, &work.path().join("transfer.zip"))?
        };
        ensure!(
            !serial.is_empty() || addresses().contains(&ip.to_owned()),
            "请选择已连接的局域网地址"
        );
        let mut command = Command::new(std::env::current_exe()?.with_file_name("atelier-web.exe"));
        command
            .args(["--link"])
            .arg(work.path())
            .arg(ctx.data_dir.join("待导入"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut process = command.spawn()?;
        let input = process.stdin.take();
        let output = BufReader::new(process.stdout.take().context("无法连接传输服务")?);
        let mut session = Self {
            process,
            input,
            output,
            work,
            reverse: None,
            qr: String::new(),
            warnings,
        };
        let port = session.call(json!({"ip":if serial.is_empty(){ip}else{"127.0.0.1"},
            "mode":if keys.is_empty(){"put"}else{"get"},"usb":!serial.is_empty()}))?["port"]
            .as_u64()
            .context("无效连接端口")?;
        let port = if !serial.is_empty() {
            let target = format!("tcp:{port}");
            let local = run(assets, serial, &["reverse", "tcp:0", &target], 25)?
                .trim()
                .parse::<u16>()?;
            session.reverse = Some((assets.to_owned(), serial.to_owned(), format!("tcp:{local}")));
            u64::from(local)
        } else {
            port
        };
        let info = session.call(json!({"action":"info","port":port}))?;
        session.qr = info["qr"].as_str().context("二维码生成失败")?.into();
        if !serial.is_empty() {
            let link = info["code"]
                .as_str()
                .context("缺少连接信息")?
                .replace('|', "_");
            run(
                assets,
                serial,
                &[
                    "shell",
                    "am",
                    "start",
                    "-f",
                    "0x34000000",
                    "-n",
                    &format!("{PACKAGE}/.MainActivity"),
                    "-a",
                    ACTION,
                    "--es",
                    "link",
                    &link,
                ],
                25,
            )?;
        }
        Ok(session)
    }
    pub fn status(&mut self) -> Result<Value> {
        self.call(json!({"action":"status"}))
    }
    pub fn decide(&mut self, token: &str, accept: bool) -> Result<Value> {
        self.call(json!({"action":"decide","token":token,"accept":accept}))
    }
    pub fn queue(&mut self, ctx: &AtelierContext, keys: &BTreeSet<String>) -> Result<Value> {
        let status = self.status()?;
        let target = self.work.path().join("outgoing.zip");
        ensure!(
            status["connected"] == true && !target.exists(),
            "请检查连接或等待安卓接收"
        );
        let staged = self.work.path().join("ready.zip");
        let warnings = packs::export_android(ctx, keys, &staged)?;
        fs::rename(staged, target)?;
        Ok(json!({"warnings":warnings}))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.input.take();
        let start = std::time::Instant::now();
        while self.process.try_wait().ok().flatten().is_none() {
            if start.elapsed() > Duration::from_secs(4) {
                let _ = self.process.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = self.process.wait();
        if let Some((assets, serial, port)) = &self.reverse {
            let _ = run(assets, serial, &["reverse", "--remove", port], 10);
        }
    }
}

pub fn list(ctx: &AtelierContext, detailed: bool) -> Result<Value> {
    let directory = ctx.data_dir.join("待导入");
    fs::create_dir_all(&directory)?;
    let mut paths = fs::read_dir(directory)?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|e| e == "zip"))
        .collect::<Vec<_>>();
    paths.sort_by_key(|e| std::cmp::Reverse(e.metadata().ok().and_then(|m| m.modified().ok())));
    let mut rows = vec![];
    for path in paths {
        let token = path
            .path()
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let request = json!({"op":if detailed{"inbox-list-item"}else{"inbox-summary"},"id":token});
        if let Ok(bytes) = inbox::request(ctx, &request) {
            rows.push(serde_json::from_slice::<Value>(&bytes)?);
        }
    }
    Ok(json!({"ips":addresses(),"rows":rows}))
}

pub fn send_usb(
    ctx: &AtelierContext,
    assets: &Path,
    serial: &str,
    keys: &BTreeSet<String>,
) -> Result<Value> {
    let status = usb::run(
        assets,
        &["devices".into(), "-l".into()],
        Duration::from_secs(25),
    )?;
    ensure!(
        usb::devices(&status)
            .iter()
            .any(|d| d["serial"] == serial && d["state"] == "device"),
        "请连接 USB 并在设备上允许调试"
    );
    let supported = run(
        assets,
        serial,
        &[
            "shell",
            "cmd",
            "package",
            "resolve-activity",
            "--brief",
            "-a",
            ACTION,
            "-p",
            PACKAGE,
        ],
        25,
    )?;
    ensure!(
        supported.contains(&format!("{PACKAGE}/")),
        "请先安装支持 USB 导入的安卓版本"
    );
    let temporary = tempfile::tempdir_in(&ctx.data_dir)?;
    let path = temporary.path().join("android.zip");
    let warnings = packs::export_android(ctx, keys, &path)?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("{e}"))?;
    let token = hex::encode(random);
    let folder = format!("/sdcard/Android/data/{PACKAGE}/files/");
    let filename = format!("{folder}usb-{token}.zip");
    use sha2::{Digest, Sha256};
    let digest = hex::encode(Sha256::digest(fs::read(&path)?));
    run(assets, serial, &["shell", "mkdir", "-p", &folder], 25)?;
    run(
        assets,
        serial,
        &["push", path.to_str().context("文件路径无效")?, &filename],
        600,
    )?;
    let result = run(
        assets,
        serial,
        &[
            "shell",
            "am",
            "start",
            "-f",
            "0x34000000",
            "-n",
            &format!("{PACKAGE}/.MainActivity"),
            "-a",
            ACTION,
            "--es",
            "token",
            &token,
            "--es",
            "digest",
            &digest,
        ],
        25,
    )?;
    ensure!(!result.contains("Error:"), "{result}");
    Ok(json!({"token":token,"warnings":warnings}))
}

pub fn usb_status(assets: &Path, serial: &str, token: &str) -> Result<String> {
    ensure!(
        token.len() == 32 && token.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')),
        "无效传输编号"
    );
    let filename = format!("/sdcard/Android/data/{PACKAGE}/files/usb-{token}.txt");
    Ok(run(assets, serial, &["shell", "cat", &filename], 8)?
        .trim()
        .chars()
        .take(500)
        .collect())
}
