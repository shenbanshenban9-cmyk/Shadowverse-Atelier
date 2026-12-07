# Git 上传与发布流程

本次源码交付位置：`D:/GPT/Game/release-v1.1-fix/源码/项目源码`。

**上传“项目源码”目录内的内容到仓库根目录**，不要上传外层完整分发目录，也不要把 EXE、用户数据或游戏目录一起提交。

## 一、推荐：克隆现有仓库后提交

电脑需要安装 Git。以下命令在 PowerShell 执行。`$repo` 请改为一个尚不存在的目录；已有克隆仓库时跳过 `git clone`，直接把 `$repo` 改为其根目录。

```powershell
$source = 'D:/GPT/Game/release-v1.1-fix/源码/项目源码'
$repo = Join-Path $env:USERPROFILE 'source/Shadowverse-Atelier'
New-Item -ItemType Directory -Force -Path (Split-Path $repo) | Out-Null
git clone https://github.com/shenbanshenban9-cmyk/Shadowverse-Atelier.git $repo
powershell -NoProfile -ExecutionPolicy Bypass -File "$source/tools/sync-to-repo.ps1" -Repository $repo
Set-Location $repo
git status --short
git diff --stat
```

复制脚本只复制本次清单内的源码文件，不删除原仓库文件，不复制 `.git` 或本机配置，也不会自动提交／上传。如果目标仓库存在未提交更改，会先停止。请先提交，或使用 `git stash -u` 保存；完成本次操作后再自行处理暂存的更改。

确认改动包含 `desktop_app`、`installer`、`maintenance`、`tools`、依赖清单及文档后：

```powershell
git add --all
git diff --cached --stat
git diff --cached --check
git commit -m "Publish Shadowverse Atelier v1.1 PC source"
git push origin main
```

若推送要求登录，使用 Git 提示的 GitHub 登录流程。不要把访问令牌写进源码、远程地址或截图。

出现 `rejected` / `non-fast-forward` 时，先看原因；通常先执行 `git pull --rebase origin main`，处理冲突后再推送。**不要直接执行 `git push --force`，不要删除远程仓库来解决。**

## 二、使用 GitHub Desktop

1. 克隆 `shenbanshenban9-cmyk/Shadowverse-Atelier`，或打开已有的本地仓库。
2. 保证工作区没有未保存的改动，再运行上一节的复制脚本；也可手动把“项目源码”内的文件覆盖到仓库根，保留原来的 `.git`。
3. 在 Changes 中核对文件，确认没有“影之工坊数据”、备份、游戏资源、`.venv` 或依赖 `lib` 目录。
4. 填写提交说明，提交到 `main`，再执行 Push origin。

`.gitignore` 不能自动取消已经跟踪的文件。如果旧仓库曾提交用户数据，请先用 `git ls-files` 检查并单独处理，不要误删自己的本地数据。

## 三、本地运行和构建

以下命令在**源码项目根目录**执行。已经创建虚拟环境时不必重复创建。

```powershell
py -3.13 -m venv .venv
./.venv/Scripts/python.exe -m pip install -r requirements-dev.txt
./.venv/Scripts/python.exe tools/check-source.py --snapshot --imports
./.venv/Scripts/python.exe desktop_app/desktop.py
```

开发环境为 Windows x64、Python 3.13；已核对的解释器版本为 3.13.2。图形界面需要 WebView2。第一次没有游戏路径时列表为空，在设置中选择游戏目录。

`--snapshot` 只用于检查这份原始交付。后续修改源码导致清单摘要变化是正常的，修改后可改用 `tools/check-source.py --imports` 检查，不要为了通过旧快照校验而撤销自己的修改。

构建前关闭对应输出目录中正在运行的工坊：

```powershell
./.venv/Scripts/python.exe maintenance/build-release.py
./.venv/Scripts/python.exe maintenance/verify-release.py
```

成品位于该项目的 `release-v1.1-fix`，包含 EXE、Windows ZIP、安装器和校验文件；中间产物位于 `.work/build`。如果源码项目仍放在本次交付目录中，实际输出为 `源码/项目源码/release-v1.1-fix`，不会直接覆盖外层现有分发版。

不要把开发时生成的 `desktop_app/用户数据`、新输出目录或 `.venv` 上传。音频目录内随源码提供的两个 EXE 与配套 DLL 是运行依赖，应当保留；它们与生成的“影之工坊.exe”不是一回事。

## 四、上传 Release 附件

在目标 Release 中上传：

| 附件 | 用途 |
| --- | --- |
| `Shadowverse-Atelier-v1.1-Windows.zip` | 用户实际下载的 Windows 程序包 |
| `Shadowverse-Atelier-Installer.bat` | 独立一键安装／更新器 |
| `SHA256.txt` | Windows 程序和安装器的校验值，可选 |
| `Shadowverse-Atelier-v1.1-source.zip` | 本次另外整理的源码包，可选 |

安装器不依赖 `installer-release.json`，也不会把名称含 `source` / “源码”的 ZIP 当作 Windows 包。更新包体时同步更新相应 SHA256.txt；本次“源码”目录中的 SHA256.txt 只校验源码 ZIP，不要拿它覆盖 Windows 分发目录的 SHA256.txt。

### 关于现有 v1.1.0 标签

提交到 `main` **不会改变已经存在的 `v1.1.0` 标签**。GitHub 自动提供的 Source code ZIP 取决于标签指向的提交，不能仅靠更新 Release 正文使其包含新源码。

本次不重写现有标签。想把源码放到原来的 v1.1 Release，可以直接附加本交付中的 `Shadowverse-Atelier-v1.1-source.zip`，并在发布说明中注明源码所在的 `main` 提交。

以后正式发布一个新版本时，先提交、推送并验证源码，再为该提交创建**新的**版本标签。例如未来确实决定发布 v1.1.1 时，才运行 `git tag -a v1.1.1 -m "Shadowverse Atelier v1.1.1"` 与 `git push origin v1.1.1`，然后按新标签创建 Release。本次整理不要求改版本号，也不自动创建标签。

## 五、提交前核对

- 根目录能直接看到 README、依赖清单和 `desktop_app`，没有多套一层分发包目录。
- 没有用户配置、账号信息、游戏 meta/dat、个人 MOD、备份、测试日志、签名密钥。
- 保留音频工具、Spine Player 及对应许可证、编码器源码归档。
- 新克隆环境完成源码检查；发布新 EXE 前完成构建、分发校验，并在自己使用的游戏版本测试。
- 发布时使用实际构建产物，不把 GitHub 自动的 Source code 当作 Windows 安装包。
