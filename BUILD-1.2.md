# Windows 1.2 构建

在 Windows x64 上从仓库根目录执行以下命令。Windows 1.2 采用 [PR #4](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/pull/4) 的 Rust 核心，使用 WebView2 加载本地界面。Python 仅用于构建和校验。

## 环境

- 使用 Rust 的稳定版 `x86_64-pc-windows-gnu` 工具链，安装可供 Cargo 使用的 MinGW-w64 C 编译器、归档器和资源工具。
- 安装 Python 3.10 或更高版本、Windows PowerShell 和 Zig。旧纹理编码兼容模块使用 Zig 0.13.0 验证。可将 Zig 加入 PATH，或用环境变量 `ZIG` 指定 zig.exe 的绝对路径。
- 运行桌面程序需要 WebView2。首次构建需要下载 Cargo.lock 中列出的依赖。

## 构建和校验

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
python maintenance/build-native-release.py
python maintenance/verify-native-release.py
```

默认输出在仓库**上一级目录**的 `release-v1.2` 中。首次验证请使用独立目录，避免覆盖已有的同名程序和压缩包。构建缓存默认为上一级目录的 `.work/v12/target`，支持指定 `CARGO_TARGET_DIR`。

构建脚本生成 `影之工坊.exe`、`atelier-web.exe`、`legacy-bcn.dll` 和配套资源，并按白名单打包。校验脚本对照 ZIP、散装文件、前端源文件和 SHA-256 清单。可以附加 `--installed 解压目录` 检查已解压的程序。不会打包用户数据、游戏目录和备份。

## 开发检查

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --release --workspace --features atelier-web/native-host
python tools/check-source.py --snapshot
```

测试夹具位于 `shared/fixtures`。需要本机游戏样本的测试请使用隔离副本。扫码传输和游戏内渲染需另外验证。
