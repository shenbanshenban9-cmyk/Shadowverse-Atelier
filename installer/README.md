# 影之工坊安装器

双击 `Shadowverse-Atelier-Installer.bat`（中文名副本为 `影之工坊安装器.bat`），打开 Windows 图形界面。BAT 内嵌全部 PowerShell 代码，不依赖旁边的源码文件，也不需要安装 Python、Git、7-Zip 或 PowerShell 7。

## 使用

1. 正式版更新时选择已有 `影之工坊.exe` 的原目录。**从云测版切换**时，请先导出需要的本机配置，保留整个旧目录和原始备份，另选空目录点击「一键安装」。重新选择游戏和备份路径后可按需导入。安装器会在下载前拦截测试目录，提供重新选择目录的入口。云测账号、作品和收藏不会迁移。
2. 选择「GitHub 直连」或「GitHub 镜像」。默认镜像为 `https://gh-proxy.com/`。支持自定义 HTTPS 前缀，镜像下载或校验失败时会切回 GitHub 直连。
3. 勾选或取消「创建桌面快捷方式」。取消勾选表示不创建、不修改快捷方式，不会删除原有的快捷方式。
4. 点击「一键安装」或「一键更新」。同版本也可以选择原目录并点击「一键更新」补齐缺失的文件。可先点击「检查最新版」。

默认安装到当前用户的 `%LOCALAPPDATA%\Programs\影之工坊`，无需管理员权限。若目标目录不可写，请改选当前用户有权限的目录。更新前先保存操作并关闭工坊，安装器不会强制结束进程。

## 保留与校验

- 保留「影之工坊数据」、双服配置、缓存、备份和未被安装包列出的额外文件。更新旧版请选择程序目录。请给正式版和测试版分别选择独立目录。
- 包体先下载到临时目录，检查 SHA-256（发布方提供时）、ZIP 路径和可解压性、EXE 文件头。1.3 起还会检查正式渠道、版本、运行时、文件列表和各文件哈希，通过后才开始安装。
- 写入前检查目标文件是否被占用；覆盖失败或取消操作时回滚程序文件。若文件因外部占用无法恢复，会明确显示恢复文件所在目录。
- 连接中断会自动重新下载一次；仍失败时可切换直连或更改镜像后重试。
- 同一目录只允许一个安装任务。相同版本可重新安装。安装器检查程序版本、安装记录和原生包清单，阻止下载低于安装器自身版本的包，阻止降级到低于已识别本地版本的包。
- 日志和上次安装目录保存于 `%LOCALAPPDATA%\ShadowverseAtelier-Installer`，界面提供「查看安装日志」按钮。不会自动上传日志。
- 支持 Windows 10 / 11 自带 Windows PowerShell 5.1。运行环境受企业策略限制时，请联系设备管理员。

## 发布到 GitHub Release

目标仓库为 `shenbanshenban9-cmyk/Shadowverse-Atelier`。正式发布以 Windows ZIP 为主，BAT 可单独分发。安装器运行时会联网查询最新正式 Release 并下载程序。

| 文件 | 用途 |
| --- | --- |
| `Shadowverse-Atelier-vX.Y.Z-Windows.zip` | 正式程序包，版本应与 Release 标签一致 |
| `Shadowverse-Atelier-Installer.bat`（可选） | 独立安装器，中文副本内容相同 |
| `SHA256.txt`（可选） | 程序包校验，安装器优先使用 GitHub API 返回的 SHA-256 |
| `SHA256-Installer.txt`（可选） | 两个安装器的校验值 |

将该 Release 标记为最新正式版本。安装器不跟随草稿或预发布版本。

新版安装器直接查询最新正式 Release 的附件列表，自动识别 Windows 分发 ZIP。**不读取、不依赖 `installer-release.json`，无需生成或上传这个文件。** 旧 Release 中已有的同名文件可以保留，新安装器会忽略它。

优先查询 GitHub API；匿名 API 限流或不可用时，回退到官方 Release 页面及动态附件列表。镜像模式下也会尝试所选镜像的 API / 页面。部分镜像只支持包体下载，若官方页面和镜像元数据接口都不可访问，版本查询仍会失败，此时需要切换网络或镜像。

从 1.3 开始按版本精确匹配 Windows ZIP 和下载路径。不会把云端测试包、本地测试包、服务端补丁或其他版本的附件当作正式包。

GitHub API 提供资产 SHA-256 时会自动校验。如果另外发布了 `SHA256.txt`，请保持其中的包名和哈希与 ZIP 一致；哈希不匹配会停止安装。发布方没有提供可用校验值时，会检查下载大小、ZIP 结构、解压路径与 EXE 格式，并在完成后提示缺少发布方哈希。

## 构建安装器

构建使用 Python 3.11 或更高版本。在项目根目录执行以下命令。第一条只读核验正式包与安装器模板。如目录中已有任一安装器产物，还会核对全部三个文件。第二条用于正式包已就绪且尚未生成安装器时。

```powershell
python installer/build_installer.py --check
python installer/build_installer.py
```

版本取自 `Cargo.toml` 的 `workspace.package.version`。原生校验器检查 `release-vX.Y` 下的正式包、解压文件及 `SHA256.txt`，通过后在同一目录生成两份 BAT 与 `SHA256-Installer.txt`。不改动 EXE、ZIP 或主包校验文件。目标文件已存在时停止，先备份旧产物再重新构建。

单独构建下载器时，可指定分发目录以外的独立文件夹。此方式不核验本地正式包，运行 BAT 时仍需对应或更高版本的 GitHub 正式包。

```powershell
python installer/build_installer.py --standalone .work/installer-preview
```

## 源码与验证

- `install-core.ps1` 负责版本解析、下载、校验、解压、用户文件保留、覆盖回滚和快捷方式。
- `install-ui.ps1` 包含 Windows Forms 界面与后台任务。
- `build_installer.py` 生成独立 BAT 和校验文件。
- `python -B installer/test_installer.py -v` 在 `.work` 临时目录中测试版本、正式包检查、文件冲突和模拟附件。Windows PowerShell 可用时还会解析内嵌脚本并解压模拟包。测试结束自动清理，无需联网，也不会启动安装程序。
