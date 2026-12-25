# 影之工坊 `rewrite` 交接指南

`rewrite` 把 v1.1.1 桌面版核心逻辑重写为纯 Rust Cargo Workspace。原版 `desktop_app/`、`android_app/`、`maintenance/`、`installer/`、`tools/`、`licenses/`、`SOURCE-MANIFEST.json` 和 `初次使用指南.md` 在分支提交中均保持原样。可以先审查底层格式和差分结果，再审查业务与界面，分步测试、合并。

想改界面，先在仓库根目录运行 `cargo run -p atelier-desktop -- --data-dir target/try-profile`，再看下文路线 A。`--data-dir` 隔离配置、缓存和默认备份。连接游戏后写入仍会修改所选安装目录，试写请使用副本并关闭游戏。

## 7 个 crate 的分工

新桌面端和 CLI 运行时均无需 Python、OpenCV、NumPy、UnityPy 或 PyWebView。旧模块只在差分测试中作为参照。下表按职责对应，部分旧模块的功能拆到了多个 crate。

| `crates/` 下的 crate | 职责 | 原版 `desktop_app/` 对应模块 |
| --- | --- | --- |
| `atelier-master` | 客户端只读索引、资源流、MasterMemory、卡库、改名与取景坐标 | `client_index.py`、`project_prefs_stream.py`、`wbtool.py`、`game_data.py`、`battle_field.py` |
| `atelier-audio` | Wwise PCK、事件与媒体槽、WAV 增益、外部转换工具、Spine 语音事件 | `banks.py`、`audio_encoder.py`、`home_audio.py` |
| `atelier-unity` | UnityFS、CAB、TypeTree、对象引用和依赖合并 | `card_texture.py`、`home_bundle.py`、`battle_stages.py` 中的 UnityPy 读写 |
| `atelier-tex` | 纹理编解码、缩放、mipmap、横幅配准、立方体投影 | `card_texture.py`、`header_render.py`、`reduced_stage.py` 的图像处理 |
| `atelier-core` | 无头业务库，组合以上四层，管理会话、事务、卡牌、闪卡、场景、配置包和诊断 | `workshop.py`、`server_profiles.py`、`backup_migration.py`、`master_edits.py`、`legacy_recovery.py`、`card_layers.py`、`foil*.py`、`battle_stages.py`、`home_background.py`、`home_text.py`、`config_pack.py`、`cross_server.py`、`error_report.py` |
| `atelier-cli` | 离线命令和差分入口，运行 `cargo run -p atelier-cli -- --help` 查看子命令 | 将 `wbtool.py`、`workshop.py` 等模块的操作暴露为命令 |
| `atelier-desktop` | eframe/egui 窗口、页面、交互、文件选择、播放和后台任务 | `desktop.py`、`index.html` 与配套 JS 的界面及桥接 |

## v1.1.1 功能对标

- **双服与恢复**　国服使用数据根目录，国际服使用 `profiles/global/`。两服独立保存路径、缓存和备份，支持跨服导入、旧备份迁移、写入前冲突检查、事务回滚、更新后 `master-edits` 重放及脱敏诊断导出。
- **卡库与编辑**　搜索、筛选、悬停预览、异画与关联层、裁切、横幅、纹章、卡名和召唤物改名、按槽还原。战场取景使用原版随从边框，分状态调整。Windows 可用 D3D11 运行原版闪卡着色器，不可用时由软件渲染兜底。
- **语音**　出牌、攻击、被破坏、进化、超进化五列，支持波形试听、增益、WEM/WAV/MP3 替换、异画联动和恢复。
- **战斗背景与主界面**　背景支持缩放、平移、白色叠加、曝光调整和恢复。主界面列表与来源选择用 440×268 封面，编辑页用 16:9 静态构图对比当前、原始和来源。替换时同步可用的点击语音与字幕。
- **配置包**　按范围导出、导入和还原，支持与旧版互读 `SVATELIER v2`，可跨服迁移卡牌、战斗背景和主界面。

## 前端接手

### 路线 A · 直接改 egui

以下路径相对 `crates/atelier-desktop/src/`。调整布局、配色和动效只需改桌面端。

| 文件 | 从哪里改 |
| --- | --- |
| `app.rs` | 全局状态、路由栈、确认框、事件分发和缓存清理 |
| `theme.rs` | 明暗配色、按钮、工具栏、卡片与间距 |
| `motion.rs` | 缓动、页面切换、弹层、分段控件与悬停效果 |
| `views/` | `home.rs` 是工坊首页，`homes.rs` 是游戏主界面编辑器。`gallery.rs` 管画廊与图片缓存，`library.rs`、`card_editor.rs`、`stages.rs`、`settings.rs` 分管卡库、卡牌编辑、战斗背景和设置 |
| `widgets/` | `crop_canvas.rs`、`field_editor.rs`、`foil_modal.rs`、`voice_panel.rs` 分管裁切、取景、闪卡和语音 |
| `worker.rs`、`worker/` | 命令、事件、后台会话、文件操作、图片解码与播放 |

UI 与后台按值传递消息。页面发 `WorkerCommand`，后台 `Session` 持有 `AtelierContext`，用 `WorkerEvent::State`、`TransferProgress`、`Finished` 回传快照、进度和结果。闪卡和波形预览另带回复通道。界面线程负责创建纹理，避免在绘制函数里做磁盘读写或直接修改核心状态。

以主界面为例，`HomeCover(id)` 和 `HomePreview { id, original }` 通过 `CoverKey::command()` 生成不同请求。`WorkerEvent::Cover(epoch, key, image)` 返回后按代次和完整键入缓存，切服或刷新时丢弃旧结果。新增预览类型时一并更新命令、解码和缓存测试。

### 路线 B · 自定义前端、WebView 或 HTML

`atelier-core` 是完全无头的 Rust 库。新宿主可用 `AtelierContext::open` 打开数据目录，再用 `connect_game` 连接客户端，按需调用 `cards`、`stages`、`home` 和 `packs`。串行处理写入，沿用核心的备份、事务和恢复流程。可参考 `atelier-cli/src/` 的调用方式。

复用 `desktop_app/index.html` 时，复制页面及配套静态资源到新前端，给原有 JS 调用补一层 WebView IPC 或本地 HTTP 适配，映射参数、结果、错误和进度。现有 Rust 通道类型仅用于进程内通信。HTTP 服务只监听回环地址，限制来源并校验会话令牌。

## 构建与验证

使用 Rust stable，安装 `rustup component add rustfmt clippy`。macOS 需要 Xcode Command Line Tools，Windows 原生构建可使用 MSVC 与 Windows SDK。Ubuntu 可执行 `sudo apt-get install build-essential pkg-config libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev`。

```sh
# macOS、Linux、Windows 原生构建，产物在 target/release/
cargo build --release -p atelier-desktop -p atelier-cli
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### 七项差分校验

在仓库根目录使用合成夹具运行，无需游戏安装目录。首次按 [差分环境说明](tests/differential/README.md) 建立 Python 3.13 `.venv`，包括纹理依赖。已有环境可直接运行以下命令。

```sh
for s in tests/differential/verify_*.py; do .venv/bin/python "$s" || exit 1; done
```

| `tests/differential/` 脚本 | 核对内容 |
| --- | --- |
| `verify_master.py` | 资源流、主表、卡库、取景和改名 |
| `verify_audio.py` | PCK 索引、事件、音轨替换和读回 |
| `verify_unity.py` | UnityFS 压缩、CAB、克隆与引用合并 |
| `verify_tex.py` | 纹理像素误差、mipmap、投影和横幅 |
| `verify_core_infra.py` | v2 配置包互读、篡改与截断拒绝 |
| `verify_cards.py` | 卡牌多槽写入、回滚、备份和还原 |
| `verify_phase2_full.py` | 闪卡、背景、主界面、双服与旧版配置包端到端互通 |

### Windows GNU 交叉编译与便携包

macOS 可用 `brew install mingw-w64`，Ubuntu 可用 `sudo apt-get install mingw-w64`。确保 `x86_64-w64-mingw32-gcc` 在 `PATH` 中。

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu -p atelier-desktop

# 在仓库根目录执行。原生 Windows 构建可在 Git Bash 中把 bin 改成 target/release
bin=target/x86_64-pc-windows-gnu/release
out=target/atelier-windows
mkdir -p "$out"
cp "$bin/atelier-desktop.exe" desktop_app/candidate.bin desktop_app/home_entry.webp 初次使用指南.md THIRD_PARTY_NOTICES.md "$out/"
cp -R desktop_app/hero1223 desktop_app/audio licenses "$out/"
(cd "$out" && zip -r ../atelier-windows.zip .)
```

- `candidate.bin` 用于连接游戏。`hero1223/` 与 `home_entry.webp` 提供首页资源。待机动画和指南有内置回退。`atelier-cli.exe` 可选。
- `audio/` 保留 `vgmstream-cli.exe`、`wav2wem.exe`、配套 DLL 和许可。其他平台需提供本机版工具，可放在 `audio/` 或 `PATH`。macOS 播放用 `afplay`，Linux 用 `aplay`。MP3 解码可选用 `ffmpeg`。
- 发行版默认写入程序旁的 `影之工坊数据/`，可用 `SZB_CRAFT_DATA` 或 `--data-dir` 指定可写位置。打包时不要混入用户数据。国际服加密索引首次生成缓存需要 Windows 客户端自带的 `libnative.dll`，由程序从游戏目录加载。
- 交叉编译和合成测试不覆盖真实 Windows 显卡、音频设备和网络共享。发布前建议在 Windows 上用独立数据目录检查双服连接、D3D11 闪卡、语音试听、主界面切换及还原。
