# 构建与校验

## Windows 1.3.2

请先按 [Windows 1.3 构建与测试](../BUILD-1.3.md) 配好 Rust GNU 工具链、MinGW-w64、Zig 和 Python 3.11+。在仓库根目录用 PowerShell 执行以下命令，输出到独立目录。

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
python -B -X utf8 maintenance/build-native-release.py --output .work/windows-1.3.2
python -B -X utf8 maintenance/verify-native-release.py --channel release --root .work/windows-1.3.2
```

`test-native-release.py` 用模拟包检查分发渠道，`test-*.cjs` 和 `test-workshop-entry.py` 用于界面回归。工具依赖、安装器和完整命令见上方指南。

## 旧版 1.2

[Windows 1.2 构建](../BUILD-1.2.md) 保留供维护历史版本时查阅。

## 旧版 1.1.1

以下步骤用于 [1.1.1 版本的源码](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/tree/v1.1.1)。

在项目根目录执行 `python maintenance/build-release.py`，再执行 `python maintenance/verify-release.py`。

构建脚本会从 `docs/release` 补齐说明文件，从 `desktop_app/编码器许可证` 补齐现有许可证，再生成 EXE、Windows ZIP、安装器和 SHA256.txt。输出目录为本项目的 `release-v1.1-fix`，缓存为 `.work/build`。

打包采用明确文件清单，不会把输出目录中的用户数据或本次源码交付夹再次放进程序 ZIP。更新现有安装时保留用户数据；不要用删除整个安装目录的方式更新。

`--package-only` 仅在 `.work/build/staged/影之工坊.exe` 已经生成时可用，不代表重新编译源码。
