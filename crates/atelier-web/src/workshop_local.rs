//! Test builds only. A direct EXE launch and the development launcher share one store.
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const SCRIPTS: [(&str, &[u8]); 8] = [
    (
        "moderation.py",
        include_bytes!("../../../workshop_server/moderation.py"),
    ),
    (
        "staff_catalog.py",
        include_bytes!("../../../workshop_server/staff_catalog.py"),
    ),
    (
        "verification.py",
        include_bytes!("../../../workshop_server/verification.py"),
    ),
    (
        "tencent_mail.py",
        include_bytes!("../../../workshop_server/tencent_mail.py"),
    ),
    (
        "accounts.py",
        include_bytes!("../../../workshop_server/accounts.py"),
    ),
    (
        "sidecar.py",
        include_bytes!("../../../workshop_server/sidecar.py"),
    ),
    (
        "server.py",
        include_bytes!("../../../workshop_server/server.py"),
    ),
    (
        "packages.py",
        include_bytes!("../../../workshop_server/packages.py"),
    ),
];
static ORIGIN: Mutex<Option<Child>> = Mutex::new(None);

pub(super) fn ensure_running() -> Result<()> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().context("找不到测试版目录")?;
    let mut owned = ORIGIN.lock().unwrap_or_else(|e| e.into_inner());
    ensure_origin(&mut owned, base, 18790)
}

// Check a small public response before sending any device credentials to this port.
fn existing(port: u16) -> Result<bool> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(150)) else {
        return Ok(false);
    };
    let timeout = Some(Duration::from_secs(2));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    stream.write_all(
        b"GET /v1/mods?page=9999999 HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )?;
    let mut reply = Vec::new();
    stream.take(4096).read_to_end(&mut reply)?;
    let probe = reply
        .windows(4)
        .position(|p| p == b"\r\n\r\n")
        .and_then(|n| serde_json::from_slice::<Value>(&reply[n + 4..]).ok())
        .filter(|v| v["code"] == "session_expired" || v["moderation"] == 1)
        .with_context(|| format!("本机端口 {port} 已被其他程序占用，无法连接卡牌创意工坊"))?;
    ensure!(
        (reply.starts_with(b"HTTP/1.0 401 ") || reply.starts_with(b"HTTP/1.1 401 "))
            && probe["code"] == "session_expired",
        "当前作品库未启用登录验证，请关闭旧版服务后重试"
    );
    Ok(true)
}

fn ensure_origin(owned: &mut Option<Child>, base: &Path, port: u16) -> Result<()> {
    if let Some(child) = owned {
        if child.try_wait()?.is_none() {
            return Ok(());
        }
        *owned = None;
    }
    if existing(port)? {
        return Ok(());
    }
    let python = option_env!("ATELIER_LOCAL_PYTHON")
        .map(Path::new)
        .filter(|path| path.is_absolute() && path.is_file())
        .context("找不到测试版的 Python 环境，请先启动本地卡牌创意工坊服务")?;
    let folder = base.join("workshop_local");
    for (name, expected) in SCRIPTS {
        let path = folder.join(name);
        let bytes = fs::read(&path)
            .with_context(|| format!("缺少本地服务文件 {name}，请重新解压完整测试包"))?;
        ensure!(
            bytes == expected,
            "本地服务文件 {name} 与测试版不匹配，请重新解压完整测试包"
        );
    }
    // No shell, PATH lookup, WebView arguments or user-provided script location.
    // The pipe stays open in Child. Windows closes it on any host exit, even a crash.
    let mut child = Command::new(python)
        .args(["-I", "-B", "-X", "utf8"])
        .arg(folder.join("sidecar.py"))
        .arg(port.to_string())
        .current_dir(base)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("未能启动本地卡牌创意工坊服务")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait()? {
            match status.code() {
                Some(2) => bail!("测试环境缺少 Pillow 或服务组件，请检查本地卡牌创意工坊"),
                Some(3) if existing(port)? => return Ok(()),
                Some(3) => bail!("本地卡牌创意工坊端口 {port} 不可用"),
                Some(4) => bail!("无法打开卡牌创意工坊测试数据，请检查安装目录权限和作品库"),
                _ => bail!("本地卡牌创意工坊服务启动失败（{status}）"),
            }
        }
        if existing(port)? {
            *owned = Some(child);
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "本地卡牌创意工坊启动超时，请重试"
        );
        thread::sleep(Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn refuses_unrelated_listener_before_sending_credentials() -> Result<()> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let service = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let n = stream.read(&mut request).unwrap();
            assert!(!String::from_utf8_lossy(&request[..n]).contains("Authorization"));
            stream.write_all(b"HTTP/1.0 200 OK\r\n\r\n{}").unwrap();
        });
        assert!(existing(port).is_err());
        service.join().unwrap();
        Ok(())
    }

    #[test]
    fn sidecar_starts_once_and_exits_on_closed_pipe() -> Result<()> {
        if option_env!("ATELIER_LOCAL_PYTHON").is_none() {
            return Ok(());
        }
        let base = tempfile::tempdir()?;
        let folder = base.path().join("workshop_local");
        fs::create_dir(&folder)?;
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let mut child = None;
        assert!(ensure_origin(&mut child, base.path(), port).is_err());
        for (name, expected) in SCRIPTS {
            fs::write(folder.join(name), expected)?;
        }
        ensure_origin(&mut child, base.path(), port)?;
        let pid = child.as_ref().unwrap().id();
        ensure_origin(&mut child, base.path(), port)?;
        assert_eq!(pid, child.as_ref().unwrap().id());
        let mut other = None;
        ensure_origin(&mut other, base.path(), port)?;
        assert!(other.is_none());
        let client = super::super::Client {
            url: &format!("http://127.0.0.1:{port}"),
            token: "0".repeat(64),
            profile: None,
        };
        for q in [
            serde_json::json!({}),
            serde_json::json!({"cardIds":[]}),
            serde_json::json!({"cardIds":["10244110"]}),
        ] {
            assert!(client
                .list(&q, base.path(), &base.path().join("response"))
                .is_err());
        }
        let mut child = child.unwrap();
        drop(child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait()?.is_none() {
            ensure!(
                Instant::now() < deadline,
                "service survived parent pipe closure"
            );
            thread::sleep(Duration::from_millis(30));
        }
        assert!(!existing(port)?);
        Ok(())
    }
}
