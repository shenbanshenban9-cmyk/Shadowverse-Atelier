# Windows 1.3.3.2 构建与测试

在 Windows x64 上打开 PowerShell，切到本仓库根目录。以下命令只在本地构建和校验客户端，不会发布 GitHub Release。

## 环境和范围

- 安装 Python 3.11 或更高版本、Windows PowerShell 5.1、Rustup 和 MinGW-w64。确保 `python`、`powershell.exe`、`gcc`、`ar`、`dlltool` 可从 PATH 调用。打包脚本使用 Python 标准库，客户端运行时无需 Python。
- 安装支持 C++20 的 Zig，用于编译旧纹理编码器。将 `zig.exe` 加入 PATH，或用环境变量 `ZIG` 指定其绝对路径。
- 客户端需要 WebView2 Runtime，联网功能使用 Windows 自带的 `curl.exe`。首次构建需下载 `Cargo.lock` 锁定的依赖。脚本从对应版本的 WebView2 SDK 取出 x64 加载器并校验哈希。

公开仓库包含客户端，未提供工坊服务端、审核后台或私测凭据。默认构建连接 `https://svatelier.hyw.mom`，运行后注册、投稿等操作会写入线上服务。开发测试请用下方的模拟环境。构建时不要设置 `ATELIER_TEST_CODE` 和 `ATELIER_WORKSHOP_CA`。

## 构建和校验

先安装 Windows GNU 工具链，在当前窗口选用它。未修改源码时可用 `--snapshot` 对照仓库根目录的源码清单。修改后可去掉该参数，只检查语法和文件布局。

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal --component rustfmt --component clippy
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
python -B -X utf8 tools/check-source.py --snapshot
```

首次构建建议指定一个新的空目录。不要选用正在使用的客户端、游戏目录或备份目录。

```powershell
$out = Join-Path $PWD '.work/windows-1.3.3.2'
python -B -X utf8 maintenance/build-native-release.py --output "$out"
python -B -X utf8 maintenance/verify-native-release.py --channel release --root "$out"
```

校验通过后，运行输出目录中的 `影之工坊.exe`。保持 `atelier-web.exe`、`legacy-bcn.dll`、`WebView2Loader.dll`、`assets/` 和 `编码器许可证/` 的相对位置。便携包为 `Shadowverse-Atelier-v1.3.3.2-Windows.zip`。输出目录的 `SOURCE-MANIFEST.json` 记录打包文件，`SHA256.txt` 列出四个程序文件和 ZIP 的哈希。校验命令可加 `--installed <解压目录>` 比对另一份解压结果。

省略 `--output` 和 `--root` 时，两脚本默认使用仓库上一级的 `release-v1.3/`。检测到已有安装、其他渠道或已建候选目录时会选用其中的 `candidate-v1.3.3.2/`。默认编译缓存位于 `../.work/v12/target/`，可用 `CARGO_TARGET_DIR` 更改。修改 Rust 或编码器源码后请完整重编，`--package-only` 会复用先前的二进制文件。

### 可选安装器

使用默认输出目录构建且校验通过后，可运行 `python -B -X utf8 installer/build_installer.py` 生成 BAT 安装器，再加 `--check` 校验。使用上面的自定义目录时，可单独运行 `python -B -X utf8 installer/build_installer.py --standalone .work/installer-1.3.3.2`。该模式只生成下载器和校验文件，不会嵌入本地 ZIP。验证尚未发布的版本请直接使用本地便携包。

## 开发测试

在同一个 PowerShell 窗口运行 Rust 检查和模拟包回归测试。

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --release --workspace --features atelier-web/native-host
python -B -X utf8 maintenance/test-native-release.py
```

前端测试需要 Node.js 18 或更高版本和 Chrome。Chrome 安装位置不标准时，将 `CHROME_BIN` 设为浏览器可执行文件的绝对路径。工坊入口测试还需要 Python 的 Playwright 包。

```powershell
python -m pip install playwright
Get-ChildItem -LiteralPath maintenance -Filter 'test-*.cjs' -File | ForEach-Object {
    node $_.FullName
    if ($LASTEXITCODE -ne 0) { throw $_.Name }
}
python -B -X utf8 maintenance/test-workshop-entry.py
```

只检出 Windows 仓库时，跨端脚本会显示 `SKIP Android` 并继续检查桌面端。要一起验证移动端界面，请将 `ATELIER_ANDROID_REPO` 设为 Android 源码仓库的根目录后重跑。模拟测试不能验证真实游戏内渲染、扫码传输或线上邮件送达。
