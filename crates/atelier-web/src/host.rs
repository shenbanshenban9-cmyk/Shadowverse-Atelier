#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[allow(dead_code)] // The helper binary also uses the shared protocol modules.
#[path = "main.rs"]
mod backend;
mod host_instance;
mod host_link;
mod host_server;
mod workshop;

use anyhow::{Context, Result};
use std::{path::PathBuf, sync::Arc};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

fn run() -> Result<()> {
    let assets = std::env::var_os("ATELIER_ASSETS")
        .map(PathBuf::from)
        .unwrap_or(
            std::env::current_exe()?
                .parent()
                .context("缺少程序目录")?
                .join("assets"),
        );
    let data = std::env::var_os("SZB_CRAFT_DATA")
        .map(PathBuf::from)
        .unwrap_or(
            std::env::current_exe()?
                .parent()
                .context("缺少程序目录")?
                .join("影之工坊数据"),
        );
    std::fs::create_dir_all(&data)?;
    let Some(_instance) = host_instance::acquire(&data)? else {
        return Ok(());
    };
    let server = Arc::new(host_server::Server::open(assets, data)?);
    let url = server.url();
    if std::env::args().any(|arg| arg == "--serve-test") {
        std::fs::write(server.data().join("native-test-url"), &url)?;
        server.serve();
        return Ok(());
    }
    let smoke = std::env::args().any(|arg| arg == "--smoke-test");
    let event_loop = EventLoopBuilder::<String>::with_user_event().build();
    if !smoke {
        server.enable_install(event_loop.create_proxy());
    }
    let serving = Arc::clone(&server);
    std::thread::spawn(move || serving.serve());
    let proxy = event_loop.create_proxy();
    let deadline = event_loop.create_proxy();
    if smoke {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(45));
            let _ = deadline.send_event("timeout".into());
        });
    }
    let builder = WindowBuilder::new();
    #[cfg(windows)]
    let builder = {
        use tao::{
            platform::windows::{IconExtWindows, WindowBuilderExtWindows},
            window::Icon,
        };
        let icon = Icon::from_resource(1, None).context("无法加载工坊图标")?;
        let big = Icon::from_resource(1, Some(tao::dpi::PhysicalSize::new(64, 64)))
            .unwrap_or_else(|_| icon.clone());
        builder
            .with_window_icon(Some(icon))
            .with_taskbar_icon(Some(big))
    };
    let window = builder
        .with_title(if cfg!(workshop_cloud_test) {
            concat!("影之工坊 v", env!("CARGO_PKG_VERSION"), " 云端测试版")
        } else if option_env!("ATELIER_WORKSHOP_URL").is_none() {
            concat!("影之工坊 v", env!("CARGO_PKG_VERSION"), " 测试版")
        } else {
            concat!("影之工坊 v", env!("CARGO_PKG_VERSION"))
        })
        .with_inner_size(LogicalSize::new(1440.0, 960.0))
        .with_min_inner_size(LogicalSize::new(960.0, 640.0))
        .build(&event_loop)?;
    let probe = if smoke {
        r#"addEventListener('DOMContentLoaded',()=>{
            const started=Date.now();
            const timer=setInterval(()=>{
                if(document.querySelector('h1') && typeof cards!=='undefined' && window.heroReady===true){
                    clearInterval(timer);
                    window.ipc.postMessage(JSON.stringify({
                        title:document.title,
                        heading:document.querySelector('h1').innerText,
                        cards:cards.length,
                        heroMode:window.heroMode,
                        heroReady:window.heroReady===true
                    }));
                }
            },250);
        },{once:true});"#
    } else {
        ""
    };
    let report_path = server.data().join("native-smoke.json");
    let _webview = WebViewBuilder::new()
        .with_url(&url)
        .with_initialization_script(host_server::BRIDGE)
        .with_initialization_script(probe)
        .with_ipc_handler(move |request| {
            if smoke {
                let _ = proxy.send_event(request.body().clone());
            }
        })
        .with_navigation_handler({
            let origin = server.origin();
            move |url| url.starts_with(&format!("{origin}/"))
        })
        .build(&window)?;
    event_loop.run(move |event, _, control| {
        *control = ControlFlow::Wait;
        if let Event::UserEvent(ref report) = event {
            if !smoke {
                *control = ControlFlow::Exit;
                return;
            }
            let bytes = if report == "timeout" {
                b"{\"error\":\"timeout\"}".as_slice()
            } else {
                report.as_bytes()
            };
            let _ = std::fs::write(&report_path, bytes);
            *control = ControlFlow::Exit;
        }
        if matches!(
            event,
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
        ) {
            server.cancel_program_download();
            *control = ControlFlow::Exit;
        }
    })
}

fn main() {
    if let Err(error) = run() {
        rfd::MessageDialog::new()
            .set_title("影之工坊")
            .set_description(format!("启动失败\n{error:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
