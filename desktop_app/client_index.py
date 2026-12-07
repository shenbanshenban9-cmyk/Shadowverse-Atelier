"""Read client manifests without modifying the game's database or journal."""
import ctypes
import hashlib
import os
import sqlite3
import struct
import threading
import uuid
import base64
import shutil
from contextlib import closing
from pathlib import Path

_lock = threading.RLock()


def preferences(data_dir):
    import clr
    from System import Array, Byte
    from System.Security.Cryptography import RijndaelManaged, CipherMode, PaddingMode
    # ProjectPrefs uses Rijndael with a 256-bit block, rather than AES.
    key = base64.b64decode('OnOFurwfBWIQHlCBf/2aHsQRvP2BGxGZcMfJf13Bcao=')
    iv = base64.b64decode('CNMAeKOLwe84toAHQcJBapYARVF4CZnbmk7aSsjIpHI=')
    from project_prefs_stream import project_prefs
    for raw in [project_prefs(data_dir/'data.unity3d')]:
        if len(raw) < 52 or raw[32:45] != b'_ProjectPrefs':
            continue
        count = struct.unpack_from('<I', raw, 48)[0]
        if not 0 < count < 1000:
            raise ValueError('国际服 ProjectPrefs 格式不受支持')
        pos = 52
        values = []
        for _ in range(count * 2):
            size = struct.unpack_from('<I', raw, pos)[0]
            pos += 4
            if size > len(raw)-pos:
                raise ValueError('国际服 ProjectPrefs 数据不完整')
            encrypted = base64.b64decode(raw[pos:pos+size], validate=True)
            pos = (pos+size+3)//4*4
            cipher = RijndaelManaged()
            try:
                cipher.BlockSize = cipher.KeySize = 256
                cipher.Mode, cipher.Padding = CipherMode.CBC, PaddingMode.PKCS7
                decoder = cipher.CreateDecryptor(Array[Byte](key), Array[Byte](iv))
                try:
                    values.append(bytes(decoder.TransformFinalBlock(Array[Byte](encrypted), 0, len(encrypted))).decode('utf8'))
                finally:
                    decoder.Dispose()
            finally:
                cipher.Dispose()
        return dict(zip(values[::2], values[1::2]))
    raise ValueError('未找到国际服 ProjectPrefs，请检查游戏安装是否完整')


def index_path(persistent, cache):
    source = persistent/'meta'
    with source.open('rb') as stream:
        if stream.read(16)==b'SQLite format 3\0':return source
        stream.seek(0);digest=hashlib.file_digest(stream,'sha256').hexdigest()
    target = cache/'indexes'/(digest+'.sqlite')
    with _lock:
        if target.is_file():
            return target
        prefs = preferences(persistent.parent)
        library = persistent.parent/'Plugins/x86_64/libnative.dll'
        if not library.is_file():
            raise ValueError('国际服缺少 libnative.dll，请验证游戏文件完整性')
        native = ctypes.CDLL(str(library))
        ptr = ctypes.c_void_p
        native.sqlite3_open.argtypes = [ctypes.c_char_p, ctypes.POINTER(ptr)]
        native.sqlite3_key.argtypes = native.sqlite3_rekey.argtypes = [ptr, ctypes.c_char_p, ctypes.c_int]
        native.sqlite3_close.argtypes = [ptr]
        native.sqlite3mc_config.argtypes = [ptr, ctypes.c_char_p, ctypes.c_int]
        target.parent.mkdir(parents=True, exist_ok=True)
        temporary = target.with_suffix('.'+uuid.uuid4().hex+'.tmp')
        handle = ptr()
        try:
            shutil.copyfile(source,temporary)
            with temporary.open('rb') as stream:
                if hashlib.file_digest(stream,'sha256').hexdigest()!=digest:raise ValueError('游戏资源索引正在更新，请完成游戏更新后重试')
            if native.sqlite3_open(str(temporary).encode('utf8'), ctypes.byref(handle)) != 0:
                raise ValueError('国际服资源索引副本无法打开')
            native.sqlite3mc_config(handle, b'cipher', int(prefs['sqlite3mcCipherType']))
            password = prefs['sqlite3mcKey'].encode('utf8')
            if native.sqlite3_key(handle, password, len(password)) or native.sqlite3_rekey(handle, None, 0):
                raise ValueError('国际服资源索引解码失败，请更新工坊')
            native.sqlite3_close(handle)
            handle = ptr()
            with closing(sqlite3.connect(temporary)) as db:
                if db.execute('pragma quick_check').fetchone()[0] != 'ok':
                    raise ValueError('国际服资源索引校验失败')
                db.execute('select n,h,e from a limit 1').fetchone()
            os.replace(temporary, target)
        finally:
            if handle:
                native.sqlite3_close(handle)
            temporary.unlink(missing_ok=True)
            temporary.with_name(temporary.name+'-journal').unlink(missing_ok=True)
    return target


def open_index(persistent, cache):
    return sqlite3.connect(index_path(persistent, cache).as_uri()+'?mode=ro&immutable=1', uri=True)
