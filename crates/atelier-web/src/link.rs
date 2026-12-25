use aes_gcm::{
    aead::{AeadInPlace, KeyInit},
    Aes256Gcm, Nonce, Tag,
};
use anyhow::{anyhow, ensure, Context, Result};
use atelier_tex::{write_png, RgbaImage};
use base64::{engine::general_purpose::STANDARD, Engine};
use qrcode::{types::Color, QrCode};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, BufRead, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

const BLOCK: usize = 262144;
const MAX_PACKAGE: u64 = 1 << 31;
const SESSION: Duration = Duration::from_secs(300);
const CONFIRM: Duration = Duration::from_secs(60);

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|error| anyhow!("{error}"))?;
    Ok(bytes)
}

fn nonce(challenge: &[u8; 8], sequence: u32) -> [u8; 12] {
    let mut value = [0; 12];
    value[..8].copy_from_slice(challenge);
    value[8..].copy_from_slice(&sequence.to_be_bytes());
    value
}

fn read_record(
    stream: &mut impl Read,
    cipher: &Aes256Gcm,
    challenge: &[u8; 8],
    sequence: u32,
) -> Result<Vec<u8>> {
    let mut size = [0; 4];
    stream.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size) as usize;
    ensure!(size <= BLOCK, "数据块过大");
    let mut data = vec![0; size];
    let mut tag = [0; 16];
    stream.read_exact(&mut data)?;
    stream.read_exact(&mut tag)?;
    cipher
        .decrypt_in_place_detached(
            Nonce::from_slice(&nonce(challenge, sequence)),
            b"",
            &mut data,
            Tag::from_slice(&tag),
        )
        .map_err(|_| anyhow!("记录校验失败"))?;
    Ok(data)
}

fn write_record(
    stream: &mut impl Write,
    cipher: &Aes256Gcm,
    challenge: &[u8; 8],
    sequence: u32,
    data: &[u8],
) -> Result<()> {
    ensure!(data.len() <= BLOCK, "数据块过大");
    let mut encrypted = data.to_vec();
    let tag = cipher
        .encrypt_in_place_detached(
            Nonce::from_slice(&nonce(challenge, sequence)),
            b"",
            &mut encrypted,
        )
        .map_err(|_| anyhow!("无法封装传输记录"))?;
    stream.write_all(&(data.len() as u32).to_be_bytes())?;
    stream.write_all(&encrypted)?;
    stream.write_all(&tag)?;
    stream.flush()?;
    Ok(())
}

struct Offer {
    token: String,
    count: u64,
    size: u64,
    labels: Vec<Value>,
    answer: Option<bool>,
}

struct State {
    stopped: bool,
    done: bool,
    transferring: bool,
    connected_at: Option<Instant>,
    completed: usize,
    message: String,
    offer: Option<Offer>,
    socket: Option<TcpStream>,
}

struct Link {
    mode: String,
    cipher: Aes256Gcm,
    ready: PathBuf,
    outgoing: PathBuf,
    inbox: PathBuf,
    state: Mutex<State>,
    reply: Condvar,
}

impl Link {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn stop(&self) {
        let mut state = self.lock();
        state.stopped = true;
        if let Some(socket) = &state.socket {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.reply.notify_all();
    }

    fn status(&self) -> Value {
        let state = self.lock();
        if let Some(offer) = &state.offer {
            return json!({"connected":true,"done":false,"message":"已连接安卓 · 等待确认接收",
                "offer":{"token":offer.token,"size":offer.size,"count":offer.count,"labels":offer.labels}});
        }
        let connected = !state.done
            && (state.transferring
                || state
                    .connected_at
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(14)));
        let message = if state.transferring || state.done || state.connected_at.is_none() {
            state.message.as_str()
        } else if !connected {
            "安卓连接已断开，请重新扫码"
        } else if self.mode == "put" && !self.outgoing.is_file() {
            "已连接安卓 · 等待安卓发送模组"
        } else {
            "已连接安卓 · 等待安卓确认接收"
        };
        json!({"completed":state.completed,"result":state.message,"message":message,"connected":connected,"done":state.done})
    }

    fn decide(&self, token: &str, accept: bool) -> Result<()> {
        let mut state = self.lock();
        let offer = state
            .offer
            .as_mut()
            .filter(|offer| offer.token == token && offer.answer.is_none())
            .context("接收请求已失效")?;
        offer.answer = Some(accept);
        self.reply.notify_all();
        Ok(())
    }

    fn receive_offer(&self, path: &Path) -> Result<bool> {
        let mut zip = zip::ZipArchive::new(File::open(path)?)?;
        let file = zip.by_name("atelier-pc.json")?;
        ensure!(file.size() <= 4 * 1024 * 1024, "清单过大");
        let data: Value = serde_json::from_reader(file.take(4 * 1024 * 1024 + 1))?;
        let count = data["count"].as_u64().context("无效模组数量")?;
        ensure!(
            data["schema"] == 1 && (1..=10000).contains(&count),
            "模组格式错误"
        );
        let labels = data["labels"]
            .as_array()
            .context("无效标题列表")?
            .iter()
            .take(3)
            .map(|item| {
                json!(item
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(160)
                    .collect::<String>())
            })
            .collect();
        let mut state = self.lock();
        state.offer = Some(Offer {
            token: hex::encode(random::<16>()?),
            count,
            size: fs::metadata(path)?.len(),
            labels,
            answer: None,
        });
        let (mut state, _) = self
            .reply
            .wait_timeout_while(state, CONFIRM, |state| {
                !state.stopped
                    && state
                        .offer
                        .as_ref()
                        .is_some_and(|offer| offer.answer.is_none())
            })
            .unwrap_or_else(|error| error.into_inner());
        let accepted = state
            .offer
            .take()
            .and_then(|offer| offer.answer)
            .unwrap_or(false);
        Ok(!state.stopped && accepted)
    }

    fn transfer(
        &self,
        stream: &mut TcpStream,
        challenge: &[u8; 8],
        get: bool,
    ) -> Result<&'static str> {
        stream.set_read_timeout(Some(Duration::from_secs(100)))?;
        stream.set_write_timeout(Some(Duration::from_secs(100)))?;
        let mut sequence = 1;
        if get {
            let mut file = File::open(if self.mode == "get" {
                &self.ready
            } else {
                &self.outgoing
            })?;
            let mut data = vec![0; BLOCK];
            loop {
                let len = file.read(&mut data)?;
                write_record(stream, &self.cipher, challenge, sequence, &data[..len])?;
                sequence += 1;
                if len == 0 {
                    break;
                }
            }
            ensure!(
                read_record(stream, &self.cipher, challenge, sequence)? == b"ok",
                "未收到回执"
            );
            if self.mode == "put" {
                fs::remove_file(&self.outgoing)?;
            }
            return Ok("已送达安卓「待导入」");
        }

        fs::create_dir_all(&self.inbox)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.inbox)?;
        let mut size = 0u64;
        loop {
            let data = read_record(stream, &self.cipher, challenge, sequence)?;
            sequence += 1;
            if data.is_empty() {
                break;
            }
            size += data.len() as u64;
            ensure!(size <= MAX_PACKAGE && sequence <= 20000, "模组过大");
            file.write_all(&data)?;
        }
        file.as_file().sync_all()?;
        if !self.receive_offer(file.path())? {
            write_record(stream, &self.cipher, challenge, sequence, b"declined")?;
            return Ok("未接收安卓模组");
        }
        let name = format!("{}.zip", hex::encode(random::<16>()?));
        file.persist_noclobber(self.inbox.join(name))?;
        write_record(stream, &self.cipher, challenge, sequence, b"ok")?;
        Ok("已收到安卓模组，请打开待导入")
    }

    fn connection(&self, stream: &mut TcpStream) -> Result<bool> {
        stream.set_read_timeout(Some(Duration::from_secs(8)))?;
        stream.set_write_timeout(Some(Duration::from_secs(8)))?;
        let challenge = random::<8>()?;
        let command = match stream
            .write_all(&challenge)
            .map_err(anyhow::Error::from)
            .and_then(|_| read_record(stream, &self.cipher, &challenge, 0))
        {
            Ok(command) => command,
            Err(_) => return Ok(false),
        };
        if command == format!("pair:{}", self.mode).as_bytes() {
            let reply = if self.outgoing.is_file() {
                b"offer".as_slice()
            } else {
                b"paired".as_slice()
            };
            if write_record(stream, &self.cipher, &challenge, 1, reply).is_ok() {
                self.lock().connected_at = Some(Instant::now());
            }
            return Ok(false);
        }
        let get = command == b"get";
        if command != self.mode.as_bytes() && !(get && self.outgoing.is_file()) {
            return Ok(false);
        }
        {
            let mut state = self.lock();
            state.transferring = true;
            state.message = "已连接安卓 · 正在传输".into();
        }
        let result = self.transfer(stream, &challenge, get);
        let mut state = self.lock();
        state.transferring = false;
        state.connected_at = Some(Instant::now());
        state.message = result?.into();
        state.completed += 1;
        Ok(self.mode == "get")
    }

    fn listen(&self, listener: TcpListener) -> Result<()> {
        let started = Instant::now();
        while !self.lock().stopped {
            if self.lock().connected_at.unwrap_or(started).elapsed() >= SESSION {
                self.lock().message = "连接已过期，请重新生成".into();
                break;
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false)?;
                    self.lock().socket = Some(stream.try_clone()?);
                    let result = self.connection(&mut stream);
                    self.lock().socket = None;
                    if result? {
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(50))
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

fn qr(code: &str) -> Result<String> {
    let matrix = QrCode::new(code.as_bytes())?;
    let modules = matrix.width();
    let scale = 4;
    let size = ((modules + 8) * scale) as u32;
    let image = RgbaImage::from_fn(size, size, |x, y| {
        let x = (x as usize / scale).checked_sub(4);
        let y = (y as usize / scale).checked_sub(4);
        let dark = x
            .zip(y)
            .is_some_and(|(x, y)| x < modules && y < modules && matrix[(x, y)] == Color::Dark);
        let level = if dark { 0 } else { 255 };
        image::Rgba([level, level, level, 255])
    });
    Ok(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(write_png(&image)?)
    ))
}

fn reply(output: &mut impl Write, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}

pub fn serve(root: &Path, inbox: &Path) -> Result<()> {
    let mut input = io::stdin().lock().lines();
    let mut output = io::stdout().lock();
    let settings: Value = serde_json::from_str(&input.next().context("缺少连接配置")??)?;
    let ip: Ipv4Addr = settings["ip"].as_str().context("缺少本机地址")?.parse()?;
    ensure!(
        ip.is_private() || (ip.is_loopback() && settings["usb"] == true),
        "请选择已连接的局域网地址"
    );
    let mode = settings["mode"].as_str().context("缺少连接方向")?;
    ensure!(matches!(mode, "get" | "put"), "未知连接方向");
    let listener = TcpListener::bind((ip, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let secret = random::<32>()?;
    let link = Arc::new(Link {
        mode: mode.into(),
        cipher: Aes256Gcm::new_from_slice(&secret).map_err(|_| anyhow!("无法创建会话"))?,
        ready: root.join("transfer.zip"),
        outgoing: root.join("outgoing.zip"),
        inbox: inbox.to_owned(),
        state: Mutex::new(State {
            stopped: false,
            done: false,
            transferring: false,
            connected_at: None,
            completed: 0,
            message: "等待扫码".into(),
            offer: None,
            socket: None,
        }),
        reply: Condvar::new(),
    });
    let network = Arc::clone(&link);
    let thread = thread::spawn(move || {
        let result = network.listen(listener);
        let mut state = network.lock();
        if let Err(error) = result {
            if !state.stopped {
                state.message = format!("传输失败 · {error}");
            }
        }
        state.done = true;
    });
    let run = (|| {
        reply(&mut output, &json!({"port":port}))?;
        for line in input {
            let request: Value = serde_json::from_str(&line?)?;
            let result = match request["action"].as_str() {
                Some("info") => {
                    let port = request["port"]
                        .as_u64()
                        .filter(|port| (1..=65535).contains(port))
                        .context("无效连接端口")?;
                    let code = format!("ATELIER1|{ip}|{port}|{mode}|{}", hex::encode(secret));
                    Ok(json!({"qr":qr(&code)?,"code":code}))
                }
                Some("status") => Ok(link.status()),
                Some("decide") => link
                    .decide(
                        request["token"].as_str().unwrap_or(""),
                        request["accept"] == true,
                    )
                    .map(|_| json!({})),
                Some("stop") => break,
                _ => Err(anyhow!("未知连接操作")),
            };
            reply(
                &mut output,
                &result.unwrap_or_else(|error| json!({"error":error.to_string()})),
            )?;
        }
        Ok(())
    })();
    link.stop();
    thread.join().map_err(|_| anyhow!("连接线程异常退出"))?;
    run
}

#[test]
fn record_roundtrip_checks_authentication_and_length() {
    let cipher = Aes256Gcm::new_from_slice(&[42; 32]).unwrap();
    let mut wire = vec![];
    let nonce = [10; 8];
    write_record(&mut wire, &cipher, &nonce, 1, b"paired").unwrap();
    assert_eq!(
        read_record(&mut wire.as_slice(), &cipher, &nonce, 1).unwrap(),
        b"paired"
    );
    assert!(read_record(&mut wire.as_slice(), &cipher, &nonce, 2).is_err());
    assert!(read_record(&mut u32::MAX.to_be_bytes().as_slice(), &cipher, &nonce, 1).is_err());
}
