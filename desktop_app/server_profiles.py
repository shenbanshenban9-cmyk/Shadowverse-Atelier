"""Two client profiles; existing installations remain the CN profile in place."""
import json
import os
import re
import uuid
from pathlib import Path

LABELS = {'cn': '国服', 'global': '国际服'}


def active(base):
    file = base/'server-mode.json'
    value = json.loads(file.read_text('utf8')).get('server', 'cn') if file.exists() else 'cn'
    return value if value in LABELS else 'cn'


def folder(base, server):
    if server not in LABELS:
        raise ValueError('未知服务器模式')
    return base if server == 'cn' else base/'profiles'/'global'


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name+'.'+uuid.uuid4().hex+'.tmp')
    try:
        tmp.write_text(json.dumps(value, ensure_ascii=False), 'utf8')
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)


def discover_global():
    roots = []
    try:
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r'Software\Valve\Steam') as key:
            roots.append(Path(winreg.QueryValueEx(key, 'SteamPath')[0]))
    except OSError:
        pass
    for root in list(roots):
        file = root/'steamapps/libraryfolders.vdf'
        if file.is_file():
            roots += [Path(p.replace('\\\\','\\')) for p in re.findall(r'"path"\s+"([^"\r\n]+)"', file.read_text('utf8'))]
    for root in roots:
        game = root/'steamapps/common/ShadowverseWB'
        if (game/'ShadowverseWB.exe').is_file():
            return str(game)
    return ''


def settings(base, server):
    data = folder(base, server)
    file = data/'settings.json'
    cfg = json.loads(file.read_text('utf8')) if file.exists() else {}
    cfg.setdefault('path', str(data/'备份'))
    cfg.setdefault('previous', [])
    cfg.setdefault('gamePath', discover_global() if server == 'global' else '')
    return cfg


def validate(base, server, game_path, backup_path):
    from game_data import find_persistent
    other = settings(base, 'global' if server == 'cn' else 'cn')
    backup = Path(backup_path).resolve()
    for root in [other['path'], *other['previous']]:
        root = Path(root).resolve()
        if backup.is_relative_to(root) or root.is_relative_to(backup):
            raise ValueError('双服备份目录必须独立，不能相同或互相包含')
    if game_path:
        persistent = find_persistent(game_path)
        if backup.is_relative_to(persistent.parents[1]):
            raise ValueError('请选择游戏安装目录以外的备份路径')
        international = (persistent.parent.parent/'ShadowverseWB.exe').is_file()
        if international != (server == 'global'):
            raise ValueError('所选游戏目录与当前服务器模式不匹配，请先切换服务器')
        if other.get('gamePath'):
            try:
                other_game=find_persistent(other['gamePath'])
            except ValueError:
                other_game=None
            if persistent == other_game:
                raise ValueError('两种服务器模式不能使用同一个游戏资源目录')
            if other_game and backup.is_relative_to(other_game.parents[1]):
                raise ValueError('备份目录不能放在另一服的游戏安装目录内')
