# 影之工坊安装器

双击 `Shadowverse-Atelier-Installer.bat`（中文名副本为 `影之工坊安装器.bat`），打开 Windows 图形界面。BAT 内嵌全部 PowerShell 代码，不依赖旁边的源码文件，也不需要安装 Python、Git、7-Zip 或 PowerShell 7。

## 使用

1. 选择安装目录。更新时选择已有 `影之工坊.exe` 的原目录。
2. 选择「GitHub 直连」或「GitHub 镜像」。默认镜像为 `https://gh-proxy.com/`。支持自定义 HTTPS 前缀，镜像下载或校验失败时会切回 GitHub 直连。
3. 勾选或取消「创建桌面快捷方式」。取消勾选表示不创建、不修改快捷方式，不会删除原有的快捷方式。
4. 点击「一键安装」或「一键更新」。同版本也可以选择原目录并点击「一键更新」补齐缺失的文件。可先点击「检查最新版」。

默认安装到当前用户的 `%LOCALAPPDATA%\Programs\影之工坊`，无需管理员权限。若目标目录不可写，请改选当前用户有权限的目录。更新前先保存操作并关闭工坊，安装器不会强制结束进程。

## 保留与校验

- 保留「影之工坊数据」、双服配置、缓存、备份和未被安装包列出的额外文件；不会清空安装目录。
- 包体先下载到临时目录，检查 SHA-256（发布方提供时）、ZIP 路径和可解压性、EXE 文件头，再覆盖安装。
- 写入前检查目标文件是否被占用；覆盖失败或取消操作时回滚程序文件。若文件因外部占用无法恢复，会明确显示恢复文件所在目录。
- 连接中断会自动重新下载一次；仍失败时可切换直连或更改镜像后重试。
- 同一目录只允许一个安装任务。相同版本可以重新覆盖安装，以获取同版本修订包；能够识别版本号时会阻止降级。
- 日志和上次安装目录保存于 `%LOCALAPPDATA%\ShadowverseAtelier-Installer`，界面提供「查看安装日志」按钮。不会自动上传日志。
- 支持 Windows 10 / 11 自带 Windows PowerShell 5.1。运行环境受企业策略限制时，请联系设备管理员。

## 发布到 GitHub Release

目标仓库：`shenbanshenban9-cmyk/Shadowverse-Atelier`。

在同一个最新正式 Release 中上传：

| 文件 | 用途 |
| --- | --- |
| Windows 分发 ZIP（保持原文件名） | 实际程序包体 |
| `Shadowverse-Atelier-Installer.bat` | 用户下载并双击的独立安装器 |
| `SHA256.txt`（可选） | 提供额外文件校验；安装器优先使用 GitHub API 返回的 SHA-256 |

将该 Release 标记为最新正式版本。安装器不跟随草稿或预发布版本。

新版安装器直接查询最新正式 Release 的附件列表，自动识别 Windows 分发 ZIP。**不读取、不依赖 `installer-release.json`，无需生成或上传这个文件。** 旧 Release 中已有的同名文件可以保留，新安装器会忽略它。

优先查询 GitHub API；匿名 API 限流或不可用时，回退到官方 Release 页面及动态附件列表。镜像模式下也会尝试所选镜像的 API / 页面。部分镜像只支持包体下载，若官方页面和镜像元数据接口都不可访问，版本查询仍会失败，此时需要切换网络或镜像。

发布时上传实际 Windows 分发 ZIP 和 `Shadowverse-Atelier-Installer.bat`，并将 Release 标记为最新正式版本即可。一个 Release 建议只保留一个 Windows 分发 ZIP；ZIP 名称可变，保持名称包含 `Shadowverse-Atelier` 或 `影之工坊`，以及 `Windows` / `Win64` / `x64` / `PC` 标识。安装器忽略 Android、源码、调试符号等压缩包，不会下载 GitHub 自动生成的 Source code。

GitHub API 提供资产 SHA-256 时会自动校验。如果另外发布了 `SHA256.txt`，请保持其中的包名和哈希与 ZIP 一致；哈希不匹配会停止安装。发布方没有提供可用校验值时，会检查下载大小、ZIP 结构、解压路径与 EXE 格式，并在完成后提示缺少发布方哈希。

在仓库工作目录执行：

```powershell
python installer/build_installer.py
```

输出均位于 `release-v1.1-fix`。此命令不修改 EXE、不重新压缩程序包，只生成独立 BAT 与本地 SHA256.txt。以后发布新版 ZIP，安装器会查询实际发布的最新附件，无需修改安装器里的版本号或包名。

## 源码与验证

- `install-core.ps1`：版本解析、下载、校验、解压、保留用户文件、事务式覆盖、快捷方式。
- `install-ui.ps1`：Windows Forms 界面与后台任务，不阻塞窗口交互。
- `build_installer.py`：生成单文件 BAT 与文件校验值。

已在 Windows PowerShell 5.1 验证：新安装、更新、数据保留、文件占用、失败回滚、错误哈希、路径穿越拒绝、版本比较，以及包含中文、空格、`&`、`!` 的 BAT 路径。已通过 GHFast 完整下载安装当前公开的 Windows Release，并在隔离目录验证快捷方式。

发布附件统一使用生成后的文件名；当前包体为 `Shadowverse-Atelier-v1.1-Windows.zip`。 安装器遇到已查询的包体地址返回 404 时，会重新查询实际附件。
