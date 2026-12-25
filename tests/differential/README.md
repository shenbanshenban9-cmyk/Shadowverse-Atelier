# Phase 1–2 差分测试

在仓库根目录运行。`verify_master.py` 使用 Cargo 构建并定位当前的 `atelier-cli`，将 Rust 输出交给 `desktop_app/` 反读，与旧版写入结果和 `golden.json` 比较。全程使用合成输入，无需游戏安装目录。

## 复现基线

以下是已验证的 Python 3.13 环境。旧模块直接导入 `UnityPy` 和 `pip._vendor.msgpack`，生成器另用独立的 `msgpack` 编码。

```sh
python3.13 -m venv .venv
.venv/bin/python -m pip install pip==24.3.1
.venv/bin/python -m pip install lz4==4.4.5 msgpack==1.2.4 pycryptodomex==3.24.2 UnityPy==1.25.4
.venv/bin/python shared/fixtures/generate_fixtures.py --verify
cargo build --locked -p atelier-cli
.venv/bin/python tests/differential/verify_master.py
```

安装依赖后可离线运行。`--verify` 在内存和临时目录中重建并自检，逐字节比较 `shared/fixtures/generated/` 中的全部预期文件，差异会导致非零退出。仅在有意更新向量时运行 `--generate`，同时审阅脚本、产物和 `golden.json` 的变化。固定的 salt 和 nonce 仅用于该测试向量。

## Phase 1 验证范围

脚本自动禁用 Python 字节码缓存。正负 seed 均检查双向 XOR 和 SHA-256。MasterMemory 验证七张表、五个卡牌状态、聚合卡库、取景联动和纹章隔离，以及卡名和召唤物改名涉及的八条标签。允许目标表 LZ4 压缩结果不同，解压后的字节和其他表的原始压缩块必须完全一致。临时输出在成功时删除，失败时打印保留目录。

## 纹理差分

```sh
.venv/bin/python -m pip install numpy==2.5.5 opencv-python-headless==5.1.0.95 pillow==13.0.0 etcpak==0.9.15 astc-encoder-py==0.1.12
.venv/bin/python tests/differential/verify_tex.py
```

`verify_tex.py` 生成带透明度的合成图，逐层对照 Pillow Lanczos 和 UnityPy 编解码，按面比较 `reduced_stage.project_faces`，并对照已知裁剪位置和 `header_render.make_header` 检查横幅配准、回退与原始 alpha。图像指标使用 8 位通道的 MAE 和 PSNR，BC1 编码只计 RGB，另验 alpha 全不透明。OpenCV 仅供 Python 参考实现使用。

## 接入后续 CLI 子命令

1. 在 `tests/differential/` 添加驱动脚本，先运行 `--verify`。使用 `subprocess.run` 调用 `target/debug/atelier-cli`，传入相同的合成输入和 `golden.json` 中的参数。所有写入都使用临时副本，保留原夹具和旧源码。Python 端用 `-B` 禁用字节码缓存。
2. **Phase 1** 对拍二进制读取。将两种 seed 按有符号 i64 读取，和 `wbtool.decrypt_bytes` 逐字节比较，检查 `0x100` 边界。用 `game_data.table` 对照七张表。用 `banks.entries`、`labels`、`media_slots` 对照索引、事件标签及各槽的 SHA-256。旧代码对小写事件名先乘再异或，使用 FNV-1。
3. **Phase 2** 对拍写入。用 `battle_field.fields` 读回 12 个 float32，核对 `linked_cards` 和未变的 `crest`。依次调用 `rename_card`、`rename_summon` 并核对 `renamed_labels`。比较解压后的表内容，允许 LZ4 压缩字节不同。用 `banks.replace_media` 替换外置和内嵌媒体，核对重排后的索引、槽内容和标签。用 `config_pack.crypt_file` 解密固定配置包，与 `sample_pack.zip` 逐字节比较。
4. 失败时报告输入名、参数、退出码、首个不同的字节偏移或表名与行键。保留失败输出供排查，避免用重新生成覆盖差异。
