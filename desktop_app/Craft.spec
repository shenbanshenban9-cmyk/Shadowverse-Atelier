# -*- mode: python ; coding: utf-8 -*-
from pathlib import Path
import sys, os
lib=Path(os.environ.get("ATELIER_LIB",str(Path(SPECPATH)/"lib")))
sys.path.insert(0,str(lib))
from PyInstaller.utils.hooks import collect_all
root=Path(SPECPATH)
public_assets=os.environ.get('ATELIER_PUBLIC_ASSETS')
assets=Path(public_assets) if public_assets else root
datas=[(str(root/name),'.') for name in ['background.js','card_hover.js','home_background.js','server_profiles.js','field.js','voice.js','foil.js','candidate.bin']]
datas += [(str(root/name),'.') for name in ['mods.js','mods.css']]
datas += [(str(assets/name),'.') for name in ['index.html','icon.ico']]
datas.append((str(root/'home_entry.webp'),'.'))
datas += [(str(root/'hero1223'/name),'hero1223') for name in ['spine-player.min.js','spine-player.min.css','LICENSE']]
datas += [(str(root/name),name) for name in ['audio','编码器许可证']]
datas.append((str(root.parent/'初次使用指南.md'),'.'))
datas.append((str(lib/'msgpack/COPYING'),'msgpack'))
native=Path(os.environ.get("CARGO_TARGET_DIR",root.parent/"target"))/"release"/"atelier_preview.dll"
binaries=[(str(native),'.'),(str(native.with_name('atelier-web.exe')),'.')]
hidden=['webview.platforms.edgechromium','webview.platforms.winforms','pip._vendor.msgpack','reduced_stage','audio_encoder','header_render']
for package in ['UnityPy','texture2ddecoder','etcpak','astc_encoder','archspec','fmod_toolkit','pyfmodex','lz4','webview','Cryptodome']:
    d,b,h=collect_all(package)
    datas+=d;binaries+=b;hidden+=h
a=Analysis([str(root/'desktop.py')],pathex=[str(root),str(lib)],binaries=binaries,datas=datas,hiddenimports=hidden,
    excludes=['tkinter','matplotlib','pandas','scipy','IPython','pytest','PyQt5','PyQt6','PySide2','PySide6'])
pyz=PYZ(a.pure)
exe=EXE(pyz,a.scripts,a.binaries,a.datas,[],name='影之工坊',debug=False,bootloader_ignore_signals=False,strip=False,upx=False,console=False,icon=str(assets/'icon.ico'))
