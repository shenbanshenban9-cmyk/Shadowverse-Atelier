# 一代本机预览库

用于 PC 预览和实验性本地替换，运行时不依赖 Python。资源不进入分发包。使用自有的本地怀旧服资源，工作目录为源码仓库的上一级目录。将 wizard1_d/a 内 master_class_chara_master.unity3d、master_classcharanametext.unity3d、ui_class_*.unity3d 放入 .work/v12/gen1。使用安装有 UnityPy 的 Python 依次运行 audit.py 和 export.py。请先备份现有 ClassicLeaders 目录。仅保留所有模型纹理均不低于 2048 的二维皮肤，缩略图仅用于列表。各职业的编号按一代职业表显示。同皮肤编号合并。缺图页的模型跳过。


配套资源离线生成
从本地资源准备 master_emotetext、master_emote_chara_*、ui_class_*_base、ui_btn_deck_* 的 unity3d 和对应 vo_*.acb 到 .work/v12/classic2。先运行 extras.py 再运行 prepare.py。

    python rewrite-v1.2/maintenance/classic-local/extras.py .work/v12/classic2 release-v1.2/ClassicLeaders
    python rewrite-v1.2/maintenance/classic-local/prepare.py release-v1.2/ClassicLeaders

仅在备份副本中测试。二代模板使用 1001，按已有目标资源写入。一代动作会复用，进化使用 extra 系列。专属粒子和进化点保持二代原资源。缺少配套语音或卡组图时只提供预览。整套 ClassicLeaders 留在本机，在程序同级或上级目录读取。不要将此目录打入发行包。
生成后执行 node rewrite-v1.2/maintenance/classic-local/fit.cjs release-v1.2/ClassicLeaders 校准局内待机眼位。未识别的模型保留原位置。
