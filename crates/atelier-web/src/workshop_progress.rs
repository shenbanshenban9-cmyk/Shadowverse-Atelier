//! Per-window, short-lived progress. Never hold this lock during network, file or game I/O.
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Copy)]
struct Snapshot {
    received: u64,
    total: u64,
    stage: &'static str,
}

#[derive(Default)]
pub(crate) struct Downloads(Mutex<BTreeMap<String, Snapshot>>);

pub(super) struct Transfer<'a> {
    id: &'a str,
    book: &'a Downloads,
    selected: bool,
    pub(super) header: OnceLock<(u64, String, String)>,
}

impl Downloads {
    pub(super) fn begin<'a>(
        &'a self,
        params: &'a Value,
        total: u64,
    ) -> Result<Option<Transfer<'a>>> {
        let Some(value) = params.get("progressId") else {
            return Ok(None);
        };
        let id = value.as_str().unwrap_or("");
        ensure!(
            (1..=96).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "下载进度编号无效"
        );
        let mut active = self.0.lock().unwrap_or_else(|err| err.into_inner());
        ensure!(!active.contains_key(id), "该下载任务正在进行中");
        active.insert(
            id.to_owned(),
            Snapshot {
                received: 0,
                total,
                stage: if total == 0 { "prepare" } else { "download" },
            },
        );
        Ok(Some(Transfer {
            id,
            book: self,
            selected: total == 0,
            header: OnceLock::new(),
        }))
    }

    pub(super) fn cancel(&self, params: &Value) -> Value {
        let mut active = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = active.get_mut(params["progressId"].as_str().unwrap_or("")) else {
            return json!({"missing":true});
        };
        if p.stage == "convert" {
            return json!({"cancelled":false});
        }
        p.stage = "cancelled";
        json!({"cancelled":true})
    }

    pub(super) fn query(&self, params: &Value) -> Value {
        let Some(id) = params["progressId"].as_str() else {
            return json!({});
        };
        let snap = self
            .0
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get(id)
            .copied();
        match snap {
            Some(p) => json!({"received":p.received,"total":p.total,"stage":p.stage}),
            None => json!({}),
        }
    }
}

impl Transfer<'_> {
    fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        let mut active = self.book.0.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(p) = active.get_mut(self.id).filter(|p| p.stage != "cancelled") {
            change(p);
        }
    }

    pub(super) fn cancelled(&self) -> bool {
        self.book
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(self.id)
            .is_some_and(|p| p.stage == "cancelled")
    }

    pub(super) fn stage(&self, name: &'static str) {
        self.update(|p| p.stage = name);
    }

    pub(super) fn receive(
        &self,
        mut input: impl Read,
        mut file: impl Write,
        limit: u64,
    ) -> Result<()> {
        let mut limit = limit;
        if self.selected {
            let mut header = [0; 110];
            input.read_exact(&mut header[..4])?;
            if &header[..4] != b"SV1 " {
                // Keep the JSON error intact for check_status, with a small hard bound.
                file.write_all(&header[..4])?;
                io::copy(&mut input.take(8192), &mut file)?;
                return Ok(());
            }
            input.read_exact(&mut header[4..])?;
            ensure!(header.is_ascii(), "选装下载信息无效");
            let h = std::str::from_utf8(&header)?;
            let total = h[4..14].parse::<u64>()?;
            ensure!(
                (1..=super::MAX_ZIP).contains(&total) && super::valid_hex(&h[14..], 96),
                "选装下载信息无效"
            );
            limit = total;
            let _ = self
                .header
                .set((total, h[14..78].to_owned(), h[78..].to_owned()));
            self.update(|p| {
                p.total = total;
                p.stage = "download";
            });
        }
        let mut buffer = vec![0; 64 * 1024];
        let mut received = 0;
        loop {
            let len = match input.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            ensure!(!self.cancelled(), "已取消下载");
            received += len as u64;
            ensure!(received <= limit, "卡牌创意工坊返回的数据过大");
            file.write_all(&buffer[..len])?;
            self.update(|p| p.received = received);
        }
    }
}

impl Drop for Transfer<'_> {
    fn drop(&mut self) {
        self.book
            .0
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subset_progress_and_cancellation_are_isolated() -> Result<()> {
        let downloads = Downloads::default();
        let params = json!({"progressId":"subset"});
        let task = downloads.begin(&params, 0)?.unwrap();
        let wire = format!("SV1 0000000003{}{}zip", "a".repeat(64), "b".repeat(32));
        let mut out = Vec::new();
        task.receive(wire.as_bytes(), &mut out, 113)?;
        assert_eq!(out, b"zip");
        assert_eq!(downloads.query(&params)["total"], 3);
        assert_eq!(downloads.cancel(&params)["cancelled"], true);
        task.stage("convert");
        assert!(task.cancelled());
        drop(task);
        let retry = downloads.begin(&params, 0)?.unwrap();
        retry.stage("convert");
        assert_eq!(downloads.cancel(&params)["cancelled"], false);
        assert!(!retry.cancelled());
        Ok(())
    }

    #[test]
    fn ids_are_window_local_and_cleanup_covers_errors() -> Result<()> {
        let downloads = Downloads::default();
        let other = Downloads::default();
        let a = json!({"progressId":"abc123"});
        let b = json!({"progressId":"def456"});
        assert!(downloads.begin(&json!({}), 25)?.is_none());
        assert!(downloads
            .begin(&json!({"progressId":"../other"}), 25)
            .is_err());
        assert_eq!(downloads.query(&a), json!({}));
        let first = downloads.begin(&a, 25)?.unwrap();
        let second = downloads.begin(&b, 90)?.unwrap();
        assert!(downloads.begin(&a, 50).is_err());
        assert_eq!(other.query(&a), json!({}));
        first.receive(&[1_u8; 25][..], io::sink(), 25)?;
        for stage in ["verify", "convert"] {
            first.stage(stage);
            assert_eq!(
                downloads.query(&a),
                json!({"received":25,"total":25,"stage":stage})
            );
        }
        assert_eq!(
            downloads.query(&b),
            json!({"received":0,"total":90,"stage":"download"})
        );
        drop(first);
        assert_eq!(downloads.query(&a), json!({}));
        assert!(second.receive(&[0_u8; 91][..], io::sink(), 90).is_err());
        drop(second);
        assert_eq!(downloads.query(&b), json!({}));
        assert!(downloads.begin(&a, 10)?.is_some());
        Ok(())
    }

    #[test]
    fn queries_while_converting_do_not_need_the_game_lock() -> Result<()> {
        use atelier_audio::codec::ExternalTools;
        use atelier_core::AtelierContext;
        use std::{sync::mpsc, time::Duration};

        let tmp = tempfile::tempdir()?;
        let tools = ExternalTools {
            wav2wem: "unused".into(),
            vgmstream: "unused".into(),
        };
        let game = Mutex::new(AtelierContext::open(tmp.path().into(), Vec::new())?);
        let book = Downloads::default();
        let args = json!(["download_progress", {"progressId":"q123"}]);
        let job = book.begin(&args[1], 9)?.unwrap();
        job.receive(&[0_u8; 9][..], io::sink(), 9)?;
        job.stage("convert");
        let (sender, receiver) = mpsc::channel();
        std::thread::scope(|scope| {
            let guard = game.lock().unwrap();
            scope.spawn(|| {
                let _ = sender.send(super::super::request(&game, &tools, &book, &args));
            });
            let snapshot = receiver.recv_timeout(Duration::from_secs(2));
            drop(guard);
            assert_eq!(
                snapshot.unwrap().unwrap(),
                json!({"received":9,"total":9,"stage":"convert"})
            );
        });
        Ok(())
    }

    #[cfg(all(windows, not(workshop_cloud_test)))]
    #[test]
    fn cancel_stalled_selection_interrupts_curl() -> Result<()> {
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}", listener.local_addr()?);
        let client = super::super::Client {
            url: &url,
            token: "a".repeat(64),
            profile: None,
        };
        let downloads = Downloads::default();
        let params = json!({"progressId":"slow"});
        let transfer = downloads.begin(&params, 0)?.unwrap();
        let dir = tempfile::tempdir()?;
        let body = dir.path().join("selection.json");
        let dest = dir.path().join("response");
        std::fs::write(&body, b"{}")?;
        std::thread::scope(|scope| -> Result<()> {
            let worker = scope.spawn(|| {
                client.exchange_with_progress(
                    "POST",
                    "/example/download",
                    Some(&body),
                    &dest,
                    super::super::MAX_ZIP + 110,
                    Some(&transfer),
                )
            });
            let (mut socket, _) = listener.accept()?;
            socket.set_read_timeout(Some(Duration::from_secs(5)))?;
            let mut request = BufReader::new(&socket);
            for line in request.by_ref().lines() {
                if line?.is_empty() {
                    break;
                }
            }
            let mut data = [0; 2];
            request.read_exact(&mut data)?;
            assert_eq!(data, *b"{}");
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: 999999\r\n\r\nSV1 0000999889{}{}",
                "a".repeat(64),
                "b".repeat(32)
            )?;
            socket.write_all(&[1; 65536])?;
            let start = Instant::now();
            while downloads.query(&params)["received"] == 0
                && start.elapsed() < Duration::from_secs(4)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(downloads.cancel(&params)["cancelled"], true);
            let cancelled = Instant::now();
            while !worker.is_finished() && cancelled.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let stopped = worker.is_finished();
            drop(socket);
            assert!(worker.join().unwrap().is_err());
            assert!(stopped && transfer.cancelled());
            assert!(dest.metadata()?.len() > 0);
            Ok(())
        })
    }

    #[test]
    fn curl_stream_reports_live_binary_bytes_without_sending_the_progress_id() -> Result<()> {
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
            sync::mpsc,
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}", listener.local_addr()?);
        let client = super::super::Client {
            url: &url,
            token: "a".repeat(64),
            profile: None,
        };
        let downloads = Downloads::default();
        let params = json!({"progressId":"PrivateJob42"});
        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join("reply");
        let body = [vec![0x80; 65536], b"PK\x00\xff200".to_vec()].concat();
        let total = body.len() as u64;
        let transfer = downloads.begin(&params, total)?.unwrap();
        let (resume, paused) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        std::thread::scope(|scope| -> Result<()> {
            let data = &body;
            let server = scope.spawn(move || -> Result<()> {
                listener.set_nonblocking(true)?;
                let start = Instant::now();
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e)
                            if e.kind() == io::ErrorKind::WouldBlock
                                && start.elapsed() < timeout =>
                        {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        Err(e) => return Err(e.into()),
                    }
                };
                socket.set_nonblocking(false)?;
                socket.set_read_timeout(Some(timeout))?;
                for line in BufReader::new(&socket).lines() {
                    let line = line?;
                    assert!(!line.contains("PrivateJob42"));
                    if line.is_empty() {
                        break;
                    }
                }
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                )?;
                socket.write_all(&data[..65536])?;
                paused.recv_timeout(timeout)?;
                socket.write_all(&data[65536..])?;
                Ok(())
            });
            let downloader = scope.spawn(|| {
                client.exchange_with_progress(
                    "GET",
                    "/example/download",
                    None,
                    &dest,
                    total,
                    Some(&transfer),
                )
            });
            let start = Instant::now();
            let bytes = loop {
                let bytes = downloads.query(&params)["received"].as_u64().unwrap();
                if bytes > 0 || start.elapsed() > timeout || downloader.is_finished() {
                    break bytes;
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            let _ = resume.send(());
            downloader.join().unwrap()?;
            server.join().unwrap()?;
            assert!((1..total).contains(&bytes));
            Ok(())
        })?;
        assert_eq!(downloads.query(&params)["received"], total);
        assert_eq!(std::fs::read(dest)?, body);
        Ok(())
    }
}
