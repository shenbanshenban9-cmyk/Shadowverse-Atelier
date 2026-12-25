use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    env,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) fn adb_path(install: &Path) -> Result<PathBuf> {
    let sdk_paths = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|root| PathBuf::from(root).join("platform-tools/adb.exe"));
    let path_dirs = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    std::iter::once(install.join("platform-tools/adb.exe"))
        .chain(sdk_paths)
        .chain(std::iter::once(PathBuf::from(
            "D:/AndroidSdk/platform-tools/adb.exe",
        )))
        .chain(path_dirs.into_iter().map(|path| path.join("adb.exe")))
        .find(|p| p.is_file())
        .context(
            "未找到 ADB，请安装 Android SDK Platform-Tools，或将 platform-tools 放在工坊 EXE 旁",
        )
}

pub(crate) fn run(install: &Path, args: &[String], timeout: Duration) -> Result<String> {
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut command = Command::new(adb_path(install)?);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn()?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("ADB 操作超时");
        }
        thread::sleep(Duration::from_millis(40));
    };
    let mut bytes = Vec::new();
    stdout.rewind()?;
    stderr.rewind()?;
    stdout.take(65536).read_to_end(&mut bytes)?;
    stderr.take(65536).read_to_end(&mut bytes)?;
    let output = String::from_utf8_lossy(&bytes);
    if !status.success() {
        anyhow::bail!(
            "{}",
            if output.trim().is_empty() {
                "ADB 连接失败"
            } else {
                output.trim()
            }
        );
    }
    Ok(output.into_owned())
}

pub(crate) fn devices(output: &str) -> Vec<Value> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let serial = fields.next()?;
            let state = fields.next()?;
            if serial.starts_with("emulator-")
                || !serial
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || !matches!(state, "device" | "unauthorized" | "offline")
            {
                return None;
            }
            let model = fields
                .find_map(|field| field.strip_prefix("model:"))
                .unwrap_or(serial);
            Some(json!({"serial":serial,"state":state,"model":model}))
        })
        .collect()
}

pub fn invoke(install: &Path) -> Result<()> {
    let request: Value = serde_json::from_reader(std::io::stdin().lock())?;
    let response = (|| {
        if request["action"] == "devices" {
            let result = run(
                install,
                &["devices".into(), "-l".into()],
                Duration::from_secs(25),
            )?;
            return Ok(json!(devices(&result)));
        }
        ensure!(request["action"] == "run", "未知 USB 操作");
        let args: Vec<String> = serde_json::from_value(request["args"].clone())?;
        // Only the desktop coordinator calls this private stdio command.
        ensure!(
            !args.is_empty() && args.len() <= 24 && args.iter().all(|a| a.len() <= 8192),
            "无效 ADB 参数"
        );
        let timeout = request["timeout"].as_u64().unwrap_or(25).clamp(1, 600);
        Ok(json!(run(install, &args, Duration::from_secs(timeout))?))
    })()
    .unwrap_or_else(|err: anyhow::Error| json!({"error":err.to_string()}));
    serde_json::to_writer(std::io::stdout().lock(), &response)?;
    Ok(())
}

#[test]
fn device_listing_excludes_advertised_network_and_emulators() {
    let result = devices("List of devices attached\nABC-32 device model:Tablet\nlocalhost:5555 device\nemulator-5554 device\nabc123 unauthorized\n");
    assert_eq!(result.len(), 2);
    assert_eq!(result[0]["model"], "Tablet");
    assert_eq!(result[1]["state"], "unauthorized");
}
