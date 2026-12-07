# 构建与校验

在项目根目录执行 `python maintenance/build-release.py`，再执行 `python maintenance/verify-release.py`。

构建脚本会从 `docs/release` 补齐说明文件，从 `desktop_app/编码器许可证` 补齐现有许可证，再生成 EXE、Windows ZIP、安装器和 SHA256.txt。输出目录为本项目的 `release-v1.1-fix`，缓存为 `.work/build`。

打包采用明确文件清单，不会把输出目录中的用户数据或本次源码交付夹再次放进程序 ZIP。更新现有安装时保留用户数据；不要用删除整个安装目录的方式更新。

`--package-only` 仅在 `.work/build/staged/影之工坊.exe` 已经生成时可用，不代表重新编译源码。
