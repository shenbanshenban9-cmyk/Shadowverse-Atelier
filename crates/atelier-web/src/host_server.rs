use crate::backend;
use anyhow::{anyhow, bail, ensure, Context, Result};
use atelier_audio::codec::ExternalTools;
use atelier_core::{context::AtelierContext, profiles};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{fs, io::Read, path::PathBuf, sync::Mutex};
use tiny_http::{Header, Method, Response, StatusCode};

pub const BRIDGE: &str = r#"
(() => {
  const api = new Proxy({}, {get: (_, method) => (...args) =>
    fetch(new URL(method === 'workshop' ? 'workshop' : 'bridge', location.href), {
      method:'POST',
      headers:{'Content-Type':'application/json'},
      body:JSON.stringify({method,args})
    }).then(async response => {
      const result=await response.json();
      if(!response.ok || result?.error)throw Error(result?.error || '操作失败');
      return result;
    })
  });
  window.pywebview={api};
  addEventListener('DOMContentLoaded',()=>dispatchEvent(new Event('pywebviewready')),{once:true});
})();
"#;

pub struct Server {
    http: tiny_http::Server,
    context: Mutex<AtelierContext>,
    assets: PathBuf,
    token: String,
    startup_error: Option<String>,
    tools: ExternalTools,
    downloads: crate::workshop::Downloads,
    updates: Mutex<backend::updates::Updates>,
    update_exit: Mutex<Option<tao::event_loop::EventLoopProxy<String>>>,
    link: Mutex<Option<crate::host_link::Session>>,
}

fn header(key: &str, value: &str) -> Header {
    Header::from_bytes(key, value).expect("fixed valid HTTP header")
}

fn unescape(input: &str) -> Result<String> {
    let bytes = input.as_bytes();
    let mut out = vec![];
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            ensure!(index + 2 < bytes.len(), "请求参数错误");
            out.push(u8::from_str_radix(&input[index + 1..index + 3], 16)?);
            index += 3;
        } else {
            out.push(if bytes[index] == b'+' {
                b' '
            } else {
                bytes[index]
            });
            index += 1;
        }
    }
    Ok(String::from_utf8(out)?)
}

// A customized Windows ephemeral port range can include ports that WebView2
// refuses to navigate to, even for loopback origins.
fn ui_port_allowed(port: u16) -> bool {
    !matches!(
        port,
        0..=1023 | 2049 | 3659 | 4045 | 5060 | 5061 | 6000 | 6566 | 6665..=6669 | 6697 | 10080
    )
}

fn bind_ui() -> Result<tiny_http::Server> {
    let mut skipped = Vec::new();
    for _ in 0..16 {
        let socket = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        if ui_port_allowed(socket.local_addr()?.port()) {
            return tiny_http::Server::from_listener(socket, None).map_err(|e| anyhow!("{e}"));
        }
        // Keep skipped ports occupied until the next allocation has succeeded.
        skipped.push(socket);
    }
    bail!("无法为工坊窗口分配可用的本地端口，请重试")
}

#[test]
fn ui_avoids_blocked_ephemeral_ports() {
    for port in [2049, 6000, 6665, 6669, 6697, 10080] {
        assert!(!ui_port_allowed(port));
    }
    for port in [6664, 6670, 8122, 14353, 49152, 65535] {
        assert!(ui_port_allowed(port));
    }
}

impl Server {
    pub fn open(assets: PathBuf, data: PathBuf) -> Result<Self> {
        fs::create_dir_all(&data)?;
        let updates = Mutex::new(backend::updates::Updates::open(&data));
        let mut context = AtelierContext::open(data, fs::read(assets.join("candidate.bin"))?)?;
        context.prompt_recovery = true;
        let path = context.settings.game_path.clone();
        let startup_error = context
            .connect_game(path.as_deref())
            .err()
            .map(|e| format!("{e:#}"));
        if context.persistent.is_some() {
            backend::catalog::order_links(&mut context)?;
        }
        let http = bind_ui()?;
        let mut token = [0; 24];
        getrandom::fill(&mut token).map_err(|e| anyhow!("{e}"))?;
        let tools = ExternalTools {
            wav2wem: assets.join("audio/wav2wem.exe"),
            vgmstream: assets.join("audio/vgmstream-cli.exe"),
        };
        Ok(Self {
            http,
            context: Mutex::new(context),
            assets,
            token: hex::encode(token),
            startup_error,
            tools,
            downloads: Default::default(),
            updates,
            update_exit: Mutex::new(None),
            link: Mutex::new(None),
        })
    }
    pub fn enable_install(&self, exit: tao::event_loop::EventLoopProxy<String>) {
        *self.update_exit.lock().unwrap_or_else(|e| e.into_inner()) = Some(exit);
    }

    pub fn cancel_program_download(&self) {
        let _ = backend::updates::Updates::request(&self.updates, json!({"action":"shutdown"}));
    }

    pub fn data(&self) -> PathBuf {
        self.context
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .base_data
            .clone()
    }
    pub fn origin(&self) -> String {
        format!("http://{}", self.http.server_addr())
    }
    pub fn url(&self) -> String {
        format!("{}/{}/", self.origin(), self.token)
    }
    pub fn serve(self: &std::sync::Arc<Self>) {
        let update_path = format!("/{}/pc-update", self.token);
        let workshop_path = format!("/{}/workshop", self.token);
        for incoming in self.http.incoming_requests() {
            if (incoming.url() == update_path || incoming.url() == workshop_path)
                && incoming.method() == &Method::Post
            {
                let server = self.clone();
                std::thread::spawn(move || server.reply(incoming));
            } else {
                self.reply(incoming);
            }
        }
    }

    fn reply(&self, mut incoming: tiny_http::Request) {
        let result = self.respond(&mut incoming);
        let (status, mime, body) = match result {
            Ok((mime, body)) => (StatusCode(200), mime, body),
            Err(error) => (
                StatusCode(400),
                "application/json",
                serde_json::to_vec(&json!({"error":format!("{error:#}")})).unwrap_or_default(),
            ),
        };
        let response = Response::from_data(body)
            .with_status_code(status)
            .with_header(header("Content-Type", mime))
            .with_header(header("Cache-Control", "no-store"))
            .with_header(header("X-Content-Type-Options", "nosniff"));
        let _ = incoming.respond(response);
    }

    fn respond(&self, http: &mut tiny_http::Request) -> Result<(&'static str, Vec<u8>)> {
        let prefix = format!("/{}/", self.token);
        let url = http.url().strip_prefix(&prefix).context("无效请求")?;
        let (endpoint, query) = url.split_once('?').unwrap_or((url, ""));
        let endpoint = endpoint.to_owned();
        ensure!(
            !endpoint.contains('/') && !endpoint.contains(char::from(92)),
            "无效请求"
        );
        let mut request = json!({"op":endpoint,"variant":0});
        for part in query.split('&').filter(|part| !part.is_empty()) {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let key = unescape(key)?;
            let value = unescape(value)?;
            request[key.as_str()] = if key == "id" && endpoint == "mod-inbox" {
                json!(value)
            } else {
                match key.as_str() {
                    "i" | "s" | "stage" | "layer" | "id" | "group" | "variant" | "slot"
                    | "item" => json!(value.parse::<u32>()?),
                    "original" | "large" | "detail" => json!(value == "1"),
                    _ => json!(value),
                }
            };
        }
        if http.method() == &Method::Post {
            ensure!(
                http.headers()
                    .iter()
                    .any(|h| h.field.equiv("Origin") && h.value.as_str() == self.origin()),
                "请求来源错误"
            );
            let limit = if endpoint == "workshop" {
                2 << 20
            } else {
                100_000_000
            };
            ensure!(
                http.body_length().is_none_or(|size| size <= limit),
                "单批文件过大"
            );
            let mut bytes = vec![];
            http.as_reader()
                .take((limit + 1) as u64)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= limit, "单批文件过大");
            let body: Value = serde_json::from_slice(&bytes)?;
            if endpoint == "workshop" {
                ensure!(body["method"] == "workshop", "无效卡牌创意工坊请求");
                let reply = crate::workshop::request(
                    &self.context,
                    &self.tools,
                    &self.downloads,
                    &body["args"],
                )?;
                return Ok(("application/json", serde_json::to_vec(&reply)?));
            }
            if endpoint == "workshop-appearance" {
                ensure!(bytes.len() <= 12 * 1024 * 1024, "壁纸过大");
                let motion_only = body.as_object().is_some_and(|obj| obj.len() == 1)
                    && body["homeMotion"].is_boolean();
                if body != Value::Null && !motion_only {
                    let img = body["image"].as_str().context("缺少壁纸")?;
                    let raw = STANDARD.decode(img)?;
                    ensure!(
                        raw.len() >= 20 && raw.starts_with(b"RIFF") && &raw[8..12] == b"WEBP",
                        "壁纸格式无效"
                    );
                    ensure!(body["style"].is_object(), "缺少壁纸设置");
                }
                let ctx = self.context.lock().unwrap_or_else(|e| e.into_inner());
                let path = ctx.base_data.join("appearance-v1.json");
                let mut tx = atelier_core::transaction::Transaction::new(&ctx.base_data);
                tx.put(path, serde_json::to_vec(&body)?)?;
                tx.commit(|_| {})?;
                return Ok(("application/json", b"{}".to_vec()));
            }
            if endpoint == "pc-update" {
                ensure!(bytes.len() <= 6 * 1024 * 1024 + 32768, "资源包过大");
                let install = body["action"] == "install";
                let _idle = if install {
                    ensure!(
                        self.update_exit
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .is_some(),
                        "此模式不能安装更新"
                    );
                    Some(
                        self.context
                            .try_lock()
                            .map_err(|_| anyhow!("正在处理游戏数据，请完成后再安装"))?,
                    )
                } else {
                    None
                };
                let result = match backend::updates::Updates::request(&self.updates, body) {
                    Ok(result) => result["status"].clone(),
                    Err(error) => json!({"error":error.to_string()}),
                };
                if install && result["transfer"]["state"] == "installing" {
                    if let Some(exit) = self
                        .update_exit
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take()
                    {
                        // Give the webview the response before normal event-loop shutdown.
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            let _ = exit.send_event("install".into());
                        });
                    }
                }
                return Ok(("application/json", serde_json::to_vec(&result)?));
            }
            let mut ctx = self.context.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(server) = http
                .headers()
                .iter()
                .find(|header| header.field.equiv("X-Craft-Server"))
            {
                ensure!(
                    serde_json::to_value(ctx.server)? == server.value.as_str(),
                    "服务器模式已切换，请刷新界面后重试"
                );
            }
            if endpoint == "backup-duplicates" {
                ensure!(
                    body["server"] == serde_json::to_value(ctx.server)?
                        && body["path"] == serde_json::to_value(&ctx.settings.path)?,
                    "请先保存备份路径并重新打开设置"
                );
                let ticket = match body["action"].as_str() {
                    Some("scan") => None,
                    Some("merge") => Some(body["ticket"].as_str().context("请先扫描备份")?),
                    _ => bail!("无效备份操作"),
                };
                return Ok((
                    "application/json",
                    serde_json::to_vec(&atelier_core::backup::duplicates(
                        &ctx.settings.path,
                        ticket,
                    )?)?,
                ));
            }
            if endpoint == "bridge" {
                return Ok((
                    "application/json",
                    serde_json::to_vec(&self.bridge(&mut ctx, body)?)?,
                ));
            }
            if endpoint == "settings" {
                let action = body["action"].as_str().unwrap_or("");
                if action == "read" {
                    let path = ctx.settings.game_path.clone();
                    ensure!(path.is_some(), "请先保存游戏路径");
                    ctx.connect_game(path.as_deref())?;
                    backend::catalog::order_links(&mut ctx)?;
                    return Ok(("application/json", b"{}".to_vec()));
                }
                let server = body.get("server").cloned().unwrap_or(json!(ctx.server));
                let server = serde_json::from_value(server)?;
                let game = body["gamePath"].as_str().unwrap_or("").trim();
                let game = (!game.is_empty()).then(|| std::path::Path::new(game));
                let path = std::path::Path::new(body["path"].as_str().context("备份路径不能为空")?);
                let changed = server != ctx.server || ctx.settings.game_path.as_deref() != game;
                let settings = profiles::save_paths(
                    &ctx.base_data,
                    server,
                    game,
                    path,
                    ctx.persistent.as_deref(),
                )?;
                if action == "save" {
                    if changed {
                        profiles::save_active_server(&ctx.base_data, server)?;
                        *ctx = AtelierContext::open(ctx.base_data.clone(), ctx.base_key.clone())?;
                        ctx.prompt_recovery = true;
                    } else {
                        ctx.settings = settings;
                    }
                    return Ok((
                        "application/json",
                        serde_json::to_vec(&json!({"path":ctx.settings.path,
                        "gamePath":ctx.settings.game_path,"server":ctx.server,"connected":ctx.persistent.is_some()}))?,
                    ));
                }
                if server != ctx.server {
                    ctx.switch_server(server, true)?;
                } else {
                    ctx.settings = settings;
                }
                let path = ctx.settings.game_path.clone();
                ctx.connect_game(path.as_deref())?;
                backend::catalog::order_links(&mut ctx)?;
                return Ok((
                    "text/plain;charset=utf-8",
                    ctx.settings.path.to_string_lossy().as_bytes().to_vec(),
                ));
            }
            if endpoint == "server-switch" {
                ctx.switch_server(serde_json::from_value(body["server"].clone())?, true)?;
                backend::catalog::order_links(&mut ctx)?;
                return Ok((
                    "application/json",
                    serde_json::to_vec(&json!({"server":ctx.server}))?,
                ));
            }
            if matches!(
                endpoint.as_str(),
                "foil-native" | "audio-preview" | "audio-convert" | "header"
            ) {
                let mut request = body;
                request["op"] = json!(endpoint);
                let mime = match endpoint.as_str() {
                    "foil-native" => "image/webp",
                    "audio-preview" => "audio/wav",
                    "header" => "image/png",
                    _ => "application/json",
                };
                return Ok((mime, backend::request(&ctx, &self.tools, &request)?));
            }
            let i = body["i"]
                .as_u64()
                .and_then(|i| ctx.cards.get(i as usize))
                .map(|c| c.id);
            let call = json!({"op":endpoint,"params":body,"server":ctx.server,"backup":ctx.settings.path,"id":i});
            let mime = if matches!(
                endpoint.as_str(),
                "card-rename" | "master-replay" | "mod-library"
            ) {
                "application/json"
            } else {
                "text/plain;charset=utf-8"
            };
            return Ok((mime, backend::commit::commit(&mut ctx, &call)?));
        }
        ensure!(http.method() == &Method::Get, "请求方法无效");
        // User-local preview library. Never treat classic IDs as game asset IDs.
        if endpoint.starts_with("classic-") {
            let ctx = self.context.lock().unwrap_or_else(|e| e.into_inner());
            let dir = atelier_core::leaders::classic::library(&ctx)?;
            if endpoint == "classic-list" {
                let rows = atelier_core::leaders::classic::catalog(&dir)?;
                return Ok(("application/json", serde_json::to_vec(&rows)?));
            }
            ensure!(
                atelier_core::leaders::classic::installed(&dir),
                "请先导入一代主战者资源库"
            );
            let id = request["id"].as_u64().context("缺少一代编号")?;
            match endpoint.as_str() {
                "classic-wav" => {
                    let slot = request["slot"].as_u64().context("缺少动作编号")?;
                    let src = dir
                        .join("Extras")
                        .join(id.to_string())
                        .join(format!("{slot}.acb"));
                    return Ok(("audio/wav", self.tools.decode_acb(&src)?));
                }
                "classic-deck" => {
                    return Ok((
                        "image/png",
                        fs::read(dir.join("Extras").join(id.to_string()).join("deck.png"))?,
                    ))
                }
                "classic-model" => {
                    return Ok((
                        "application/json",
                        fs::read(dir.join(format!("{id}.json")))?,
                    ))
                }
                "classic-thumb" => {
                    return Ok(("image/png", fs::read(dir.join(format!("{id}.png")))?))
                }
                "classic-page" => {
                    use atelier_tex::write_png;
                    let page = request["slot"].as_u64().context("缺少图集页")?;
                    let img = atelier_core::leaders::classic::page(&dir, id.try_into()?, page)?;
                    return Ok(("image/png", write_png(&img)?));
                }
                _ => bail!("未知一代资源"),
            }
        }
        if endpoint.is_empty() {
            // A partial game download may contain the catalog but no home animation.
            // Check the same path (including backups) as hero-asset before starting Spine.
            let hero_available = {
                let ctx = self.context.lock().unwrap_or_else(|e| e.into_inner());
                atelier_core::texture_io::original_path(&ctx, "Prefabs/LeaderSkin/class_1223")
                    .is_ok_and(|path| path.is_file())
            };
            let updates = self.updates.lock().unwrap_or_else(|e| e.into_inner());
            let tint = updates.active["tint"].as_str().unwrap_or("#e8edf6");
            let mut page = fs::read_to_string(self.assets.join("index.html"))?
                .replace("--editor-tint:#e8edf6", &format!("--editor-tint:{tint}"));
            if !hero_available {
                page = page.replacen("<html ", "<html data-hero-missing ", 1);
            }
            return Ok(("text/html;charset=utf-8", page.into_bytes()));
        }
        {
            let updates = self.updates.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cover) = updates.active["covers"][&endpoint].as_str() {
                return Ok(("image/webp", STANDARD.decode(cover)?));
            }
        }
        if [
            "leaders.js",
            "mods.js",
            "mods.css",
            "workshop.js",
            "workshop.css",
            "motion.js",
            "motion.css",
            "background.js",
            "stage-preview.js",
            "stage-preview.css",
            "home_background.js",
            "foil.js",
            "foil-studio.js",
            "foil-studio.css",
            "wallpaper.js",
            "wallpaper.css",
            "voice.js",
            "field-guide.js",
            "field.js",
            "card_hover.js",
            "server_profiles.js",
        ]
        .contains(&endpoint.as_str())
        {
            return Ok((
                if endpoint.ends_with(".css") {
                    "text/css"
                } else {
                    "text/javascript"
                },
                fs::read(self.assets.join(endpoint))?,
            ));
        }
        if endpoint == "leader_entry.png" {
            return Ok(("image/png", fs::read(self.assets.join("leader_entry.png"))?));
        }
        if ["spine-player.min.js", "spine-player.min.css"].contains(&endpoint.as_str()) {
            return Ok((
                if endpoint.ends_with(".css") {
                    "text/css"
                } else {
                    "text/javascript"
                },
                fs::read(self.assets.join("hero1223").join(endpoint))?,
            ));
        }
        let ctx = self.context.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(
            endpoint.as_str(),
            "hero.png" | "hero.atlas" | "class_1223.skel"
        ) {
            let call = json!({"op":"hero-asset","file":endpoint});
            return Ok((
                if endpoint == "hero.png" {
                    "image/png"
                } else {
                    "application/octet-stream"
                },
                backend::request(&ctx, &self.tools, &call)?,
            ));
        }
        if matches!(endpoint.as_str(), "tile0.webp" | "tile1.webp") {
            return Ok((
                "image/png",
                backend::request(
                    &ctx,
                    &self.tools,
                    &json!({"op":"home-tile","file":endpoint}),
                )?,
            ));
        }
        if endpoint == "tile2.webp" {
            let payload = if ctx.persistent.is_some() {
                backend::request(
                    &ctx,
                    &self.tools,
                    &json!({"op":"home-still","id":992512,"original":false}),
                )
                .ok()
            } else {
                None
            };
            return Ok((
                "image/png",
                payload.unwrap_or(fs::read(self.assets.join("home_entry.webp"))?),
            ));
        }
        match endpoint.as_str() {
            "settings" => {
                let server = request
                    .get("profile")
                    .map(|profile| serde_json::from_value(profile.clone()))
                    .transpose()?
                    .unwrap_or(ctx.server);
                let settings = profiles::ProfileSettings::load(&ctx.base_data, server)?;
                return Ok((
                    "application/json",
                    serde_json::to_vec(&json!({
                        "path":settings.path,"gamePath":settings.game_path,
                        "connected":ctx.persistent.is_some() && server==ctx.server,"server":server,"serverName":server.label()
                    }))?,
                ));
            }
            "app-status" => {
                return Ok((
                    "application/json",
                    serde_json::to_vec(&json!({
                        "connected":ctx.persistent.is_some(),"error":self.startup_error,
                        "masterRecovery":ctx.master_recovery,
                        "changedMods":atelier_core::resource_watch::changed(&ctx)
                    }))?,
                ))
            }
            "stage-capabilities" => {
                return Ok(("application/json", b"{\"restore\":true}".to_vec()))
            }
            "wall-layout" => {
                return Ok((
                    "application/json",
                    serde_json::to_vec(
                        &ctx.settings
                            .wall_layout
                            .clone()
                            .unwrap_or(json!({"x":50,"y":50,"transparency":90})),
                    )?,
                ))
            }
            "workshop-appearance" => {
                let path = ctx.base_data.join("appearance-v1.json");
                let value = if path.is_file() {
                    ensure!(
                        fs::metadata(&path)?.len() <= 12 * 1024 * 1024,
                        "壁纸文件过大"
                    );
                    fs::read(path)?
                } else {
                    b"null".to_vec()
                };
                return Ok(("application/json", value));
            }
            "wallpaper" => {
                if let Some(encoded) = ctx.settings.extra.get("wallpaper").and_then(Value::as_str) {
                    return Ok(("image/jpeg", STANDARD.decode(encoded)?));
                }
                return Ok(("image/gif",hex::decode("47494638396101000100800000000000ffffff21f90401000000002c00000000010001000002024401003b")?));
            }
            "cards" => {
                if ctx.persistent.is_none() {
                    return Ok(("application/json", b"[]".to_vec()));
                }
                let labels = {
                    let updates = self.updates.lock().unwrap_or_else(|e| e.into_inner());
                    let packs = &updates.active["packs"];
                    if serde_json::to_value(ctx.server)? == "global" {
                        packs.get("global").unwrap_or(&packs["intl"]).clone()
                    } else {
                        packs["cn"].clone()
                    }
                };
                return Ok((
                    "application/json",
                    backend::catalog::catalog_with_labels(&ctx, &labels)?,
                ));
            }
            "workshop-faith" => {
                let i = request["i"].as_u64().context("卡牌编号无效")? as usize;
                let art = request["art"].as_str().context("信仰图标编号无效")?;
                let asset =
                    crate::workshop::faith_asset(&ctx, i, art).context("缺少关联信仰图标")?;
                let pic = if request["original"] == true {
                    atelier_core::texture_io::original_rgba(&ctx, &asset)?
                } else {
                    atelier_core::texture_io::current_rgba(&ctx, &asset)?
                };
                return Ok(("image/png", atelier_tex::write_png(&pic)?));
            }
            "current" | "image" => {
                let i = request["i"].as_u64().context("卡牌编号无效")? as usize;
                let card = ctx.cards.get(i).context("卡牌编号无效")?;
                let slots = atelier_core::cards::visual_slots(&ctx, card)?;
                let slot = slots
                    .get(request["s"].as_u64().context("卡面编号无效")? as usize)
                    .context("卡面编号无效")?;
                request["op"] = json!("texture");
                request["asset"] = json!(slot.asset);
                request["name"] = json!(slot.asset.rsplit('/').next());
                request["original"] = json!(endpoint == "image");
            }
            "mod-inbox" => {
                let id = query
                    .split('&')
                    .find_map(|part| part.strip_prefix("id="))
                    .context("缺少文件编号")?;
                request["op"] = json!("inbox-preview");
                request["id"] = json!(id);
            }
            "listen" | "voice-original" | "alignment" => {
                request["slot"] = request["s"].clone();
            }
            _ => {}
        }
        let mime = if matches!(
            endpoint.as_str(),
            "current"
                | "image"
                | "art"
                | "fieldpic"
                | "card-frame"
                | "card-hover-image"
                | "stage-cover"
                | "stage-image"
                | "home-cover"
                | "leader-picture"
                | "foil-texture"
                | "mod-disabled"
                | "mod-version-cover"
                | "mod-inbox"
                | "mod-stage"
                | "mod-home"
        ) {
            "image/png"
        } else if endpoint == "home-file" {
            "application/octet-stream"
        } else if endpoint == "listen" || endpoint == "leader-wav" {
            "audio/wav"
        } else {
            "application/json"
        };
        Ok((mime, backend::request(&ctx, &self.tools, &request)?))
    }
    fn bridge(&self, ctx: &mut AtelierContext, request: Value) -> Result<Value> {
        let args = request["args"].as_array().context("无效桌面调用")?;
        Ok(match request["method"].as_str().context("未知桌面调用")? {
            "ready" => Value::Null,
            "transfer_progress" => json!({"percent":0,"label":"正在处理"}),
            "guide" => {
                json!({"text":fs::read_to_string(self.assets.join("初次使用指南.md")).or_else(|_| fs::read_to_string(self.assets.parent().unwrap_or(&self.assets).join("初次使用指南.md")))?,"hidden":ctx.data_dir.join("guide-hidden").is_file()})
            }
            "set_guide_hidden" => {
                let path = ctx.data_dir.join("guide-hidden");
                if args.first() == Some(&Value::Bool(true)) {
                    fs::write(path, b"1")?;
                } else if path.is_file() {
                    fs::remove_file(path)?;
                }
                Value::Null
            }
            "choose_directory" => rfd::FileDialog::new()
                .pick_folder()
                .map(|path| json!(path))
                .unwrap_or(Value::Null),
            "message_box" => {
                let confirm = args.get(1) == Some(&Value::Bool(true));
                let result = rfd::MessageDialog::new()
                    .set_title("影之工坊")
                    .set_description(args.first().and_then(Value::as_str).unwrap_or(""))
                    .set_buttons(if confirm {
                        rfd::MessageButtons::OkCancel
                    } else {
                        rfd::MessageButtons::Ok
                    })
                    .show();
                json!(result == rfd::MessageDialogResult::Ok)
            }
            "record_error" => json!(ctx.diagnostics.record(
                args.first().and_then(Value::as_str).unwrap_or(""),
                "ERROR",
                "frontend",
                "E_FRONTEND",
                json!({})
            )?),
            "diagnostic_event" => {
                ctx.diagnostics.record(
                    args.get(1).and_then(Value::as_str).unwrap_or(""),
                    args.first().and_then(Value::as_str).unwrap_or("INFO"),
                    "frontend",
                    "I_FRONTEND",
                    args.get(2).cloned().unwrap_or(json!({})),
                )?;
                Value::Null
            }
            "diagnostic_preview" => ctx.diagnostics.preview(&ctx.environment())?,
            "export_errors" => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("影之工坊-错误日志.zip")
                    .save_file()
                {
                    ctx.diagnostics.export(
                        &path,
                        args.first().and_then(Value::as_str).unwrap_or(""),
                        args.get(1).and_then(Value::as_str).unwrap_or("DEBUG"),
                        &ctx.environment(),
                    )?;
                    json!({"path":path})
                } else {
                    json!({"cancelled":true})
                }
            }
            "import_classic_library" => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("导入一代主战者资源库")
                    .add_filter("一代主战者资源库", &["zip"])
                    .pick_file()
                {
                    let count =
                        atelier_core::leaders::classic::archive::install(&ctx.base_data, &path)?;
                    json!({"count":count})
                } else {
                    json!({"cancelled":true})
                }
            }
            "transfer" => {
                let action = args.first().and_then(Value::as_str).context("缺少操作")?;
                let path = match action {
                    "export" => rfd::FileDialog::new()
                        .set_file_name("影之工坊模组.zip")
                        .save_file(),
                    "import" => rfd::FileDialog::new()
                        .add_filter("影之工坊配置", &["zip", "svatelier"])
                        .pick_file(),
                    "restore" => None,
                    _ => bail!("无效模组操作"),
                };
                if action != "restore" && path.is_none() {
                    return Ok(json!({"cancelled":true}));
                }
                let single = args.get(2).cloned().unwrap_or(Value::Null);
                let single = if single.is_string() {
                    json!(single.as_str().unwrap().parse::<i64>()?)
                } else {
                    single
                };
                if action == "import" {
                    let chosen = |name: &str| {
                        args.get(1)
                            .and_then(Value::as_array)
                            .is_some_and(|v| v.iter().any(|entry| entry == name))
                    };
                    let scope = atelier_core::packs::PackScope {
                        cards: chosen("cards"),
                        stages: chosen("stages"),
                        homes: chosen("homes"),
                    };
                    let conflicts = atelier_core::packs::import_conflicts(
                        ctx,
                        path.as_deref().context("缺少配置包")?,
                        scope,
                        single.as_i64(),
                    )?;
                    for (n, page) in conflicts.chunks(12).enumerate() {
                        let summary = format!(
                            "以下项目会覆盖本地修改（第 {} / {} 页）\n\n{}\n\n{}",
                            n + 1,
                            conflicts.len().div_ceil(12),
                            page.join("\n"),
                            if (n + 1) * 12 >= conflicts.len() {
                                "确认继续导入？"
                            } else {
                                "确定查看下一页，取消退出导入。"
                            }
                        );
                        if rfd::MessageDialog::new()
                            .set_title("影之工坊 · 导入冲突")
                            .set_description(summary)
                            .set_level(rfd::MessageLevel::Warning)
                            .set_buttons(rfd::MessageButtons::OkCancel)
                            .show()
                            != rfd::MessageDialogResult::Ok
                        {
                            return Ok(json!({"cancelled":true}));
                        }
                    }
                }
                let call = json!({"op":"mod-transfer","params":{"action":action,"groups":args.get(1),
                    "single":single,"path":path},"server":ctx.server,"backup":ctx.settings.path});
                let message: Value = serde_json::from_slice(&backend::commit::commit(ctx, &call)?)?;
                json!({"message":message})
            }
            "usb_send" => {
                let serial = args
                    .first()
                    .and_then(Value::as_str)
                    .context("缺少设备编号")?;
                let keys = serde_json::from_value(args.get(1).cloned().context("请选择模组")?)?;
                crate::host_link::send_usb(ctx, &self.assets, serial, &keys)?
            }
            "usb_status" => {
                let serial = args
                    .first()
                    .and_then(Value::as_str)
                    .context("缺少设备编号")?;
                let token = args
                    .get(1)
                    .and_then(Value::as_str)
                    .context("缺少传输编号")?;
                json!(crate::host_link::usb_status(&self.assets, serial, token).unwrap_or_default())
            }
            "usb_devices" => {
                let output = backend::usb::run(
                    &self.assets,
                    &["devices".into(), "-l".into()],
                    std::time::Duration::from_secs(25),
                )?;
                json!({"devices":backend::usb::devices(&output)})
            }
            "mod_link" => {
                let op = args
                    .first()
                    .and_then(Value::as_str)
                    .context("无效连接操作")?;
                let token = args.get(2).and_then(Value::as_str).unwrap_or("");
                if matches!(op, "list" | "inbox") {
                    return crate::host_link::list(ctx, op == "inbox");
                }
                let mut link = self.link.lock().unwrap_or_else(|e| e.into_inner());
                match op {
                    "close" => {
                        link.take();
                        json!({})
                    }
                    "poll" => link.as_mut().context("请先连接安卓")?.status()?,
                    "accept" | "decline" => link
                        .as_mut()
                        .context("请先连接安卓")?
                        .decide(token, op == "accept")?,
                    "start" => {
                        let keys =
                            serde_json::from_value(args.get(1).cloned().unwrap_or(json!([])))?;
                        let serial = args.get(3).and_then(Value::as_str).unwrap_or("");
                        link.take();
                        let session = crate::host_link::Session::start(
                            ctx,
                            &self.assets,
                            &keys,
                            token,
                            serial,
                        )?;
                        let reply = json!({"qr":session.qr,"warnings":session.warnings});
                        *link = Some(session);
                        reply
                    }
                    "queue" => {
                        let keys =
                            serde_json::from_value(args.get(1).cloned().unwrap_or(json!([])))?;
                        link.as_mut().context("请先连接安卓")?.queue(ctx, &keys)?
                    }
                    "apply" => {
                        let keys =
                            serde_json::from_value(args.get(1).cloned().context("请选择模组")?)?;
                        atelier_core::packs::apply_android_inbox(ctx, token, &keys)?;
                        backend::catalog::order_links(ctx)?;
                        json!({})
                    }
                    "delete" => {
                        ensure!(
                            token.len() == 32
                                && token.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')),
                            "无效模组编号"
                        );
                        std::fs::remove_file(
                            ctx.data_dir.join("待导入").join(format!("{token}.zip")),
                        )?;
                        json!({})
                    }
                    _ => bail!("未知连接操作"),
                }
            }
            "mod_favorites" => {
                ensure!(args.first() == Some(&json!(ctx.server)), "服务器模式已切换");
                let keys: Vec<String> =
                    serde_json::from_value(args.get(1).cloned().context("缺少收藏项")?)?;
                atelier_core::packs::save_favorites(ctx, &keys)?;
                json!(true)
            }
            method => bail!("桌面入口尚未迁移 {method}"),
        })
    }
}
