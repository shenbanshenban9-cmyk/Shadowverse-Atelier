# 影之工坊 · Shadowverse Atelier

《影之诗：超凡世界》Windows 本地资源编辑工具。支持国服与国际服。两服的路径、配置、模组和备份分别保存。

[下载正式版](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/releases) · [反馈问题](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/issues)

## 下载与使用

**当前正式版为 v1.1.1**，主分支已包含开发中的 Windows 1.2 源码。[查看 v1.1.1 更新说明](docs/release/v1.1.1.md)。[Android 版已迁至独立仓库](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier-Android)。旧版 APK 仍保留在原发布页。

普通用户从 Releases 下载 `Shadowverse-Atelier-Installer.bat`，或下载 Windows 分发 ZIP 解压运行。更新前关闭工坊，保留原来的“影之工坊数据”和备份目录。

GitHub 自动生成的 **Source code** 是开发源码，不能直接当作安装包运行。

## 1.2 开发进度

- 桌面版接入 Rust 核心，保留原有 HTML 界面，使用 WebView2 显示。
- 新增主战者替换、自定义闪卡特效、模组管理器和电脑与安卓之间的模组互传。
- 主战者的一代资源库需单独导入。工坊不包含该资源库或玩家的备份。

## v1.1 功能

- 卡面、横幅、纹章、信仰、语音、自定义卡名和战场取景编辑；支持商店异画、分层卡图及闪卡效果。
- 背景替换、标准／兼容模式，及 04、05、101、108 场景修复。
- 主界面替换，同步画面依赖、点击反馈语音和字幕。
- 国服／国际服模式与模组转换；配置导入、全部／单卡导出、备份和还原。
- 更新后的文本与取景恢复、卡牌悬停预览、错误日志导出。

正式版说明见 [使用指南](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/blob/v1.1.1/初次使用指南.md) 和 [v1.1 更新日志](影之工坊v1.1更新日志.md)。资源替换以本地已下载的游戏资源为基础；游戏更新改变资源结构时仍需检查兼容性。

## 源码开发

Windows 1.2 的构建和校验步骤见 [构建说明](BUILD-1.2.md)，使用方法见 [使用指南](初次使用指南.md)。启动程序是 `atelier-host`，`atelier-web` 提供本地服务。`atelier-desktop` 是独立的原生参考界面。

如需复现旧版 Python 程序或安装器，请使用 [v1.1.1 对应的源码与构建步骤](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/tree/v1.1.1#源码开发)。

## 特别鸣谢

感谢 [@YoisakiKnd](https://github.com/YoisakiKnd) 在 [PR #4](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier/pull/4) 中贡献 Rust 核心、原生参考界面、差异测试和开发文档。Windows 1.2 在此基础上接入了工坊原有的前端。

## 目录

| 路径 | 内容 |
| --- | --- |
| `crates/` | Rust 核心、桌面宿主、本地服务、参考界面和命令行工具 |
| `desktop_app/` | 网页界面、运行素材和用于对照测试的旧版 Python 实现 |
| `tests/differential/` | Rust 与旧版实现的差异测试 |
| `desktop_app/audio/` | 程序调用的音频编码／解码工具及 DLL |
| `desktop_app/编码器许可证/` | 现有编码器许可证、说明和对应源码归档 |
| `installer/` | 独立 BAT 安装器的 PowerShell 源码与生成脚本 |
| `maintenance/` | 构建与分发校验入口 |
| `docs/` | 构建、发布、使用及来源核对说明 |
| `tools/` | 源码校验和复制到现有 Git 仓库的辅助脚本 |
| `licenses/` | Python 依赖的许可证副本与版本记录 |

安卓源码、构建脚本、依赖和取景测试见 [Shadowverse-Atelier-Android](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier-Android)，详见 [Android 构建与回归](https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier-Android/blob/main/docs/Android.md)。

第三方授权见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。本次整理没有为原创代码新增开源许可证。
