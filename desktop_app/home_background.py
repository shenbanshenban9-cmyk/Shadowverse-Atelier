"""Local main-menu artwork discovery, cached previews and portable replacement."""
from pathlib import Path
from contextlib import closing
import copy
import hashlib
import io
import json
import math
import os
import re
import struct
import sqlite3
import tempfile
import threading
import uuid

from PIL import Image

PREFIX = 'Prefabs/UI/HomeIllustration/hi_'
_CACHE_LOCK=threading.RLock()
_PREVIEWS={}
_COVERS={}
_ARTWORK={}

def cached_file(w,identifier,original):
    path=w.assets[resource(identifier)][0]
    path=(w.prior_backup(path) or path) if original else path
    stat=path.stat()
    return str(w.OUT),int(identifier),bool(original),str(path),stat.st_mtime_ns,stat.st_ctime_ns,stat.st_size

def cover(w,identifier):
    with _CACHE_LOCK:
        key=cached_file(w,identifier,True)
        if key not in _COVERS or not _COVERS[key].is_file():
            _COVERS[key]=_cover(w,identifier)
        return _COVERS[key]

def preview(w,identifier,original=False):
    with _CACHE_LOCK:
        key=cached_file(w,identifier,original)
        if key not in _PREVIEWS or not (_PREVIEWS[key][0]/'preview.json').is_file():
            _PREVIEWS[key]=_preview(w,identifier,original)
        folder,info=_PREVIEWS[key]
        return folder,dict(info,revision=hashlib.sha256(repr(key).encode()).hexdigest()[:16])



def resource(identifier):
    identifier = int(identifier)
    if identifier <= 0:
        raise ValueError('无效主界面编号')
    return PREFIX + str(identifier)


def entries(w):
    if w.P is None:
        return []
    master = w.assets[w.MASTER][0].read_bytes()
    labels = dict(w.game_data.table(master, 'MasterTextLabel'))
    from home_audio import status
    result = []
    for row in w.game_data.table(master, 'HomeIllustrationMaster'):
        identifier = row[0]
        name = resource(identifier)
        if name not in w.assets:
            continue
        file = w.assets[name][0]
        result.append(dict(id=identifier, name=labels.get('HomeIllustrationName_'+str(identifier), '主界面 '+str(identifier)),
                           available=file.is_file(), voice=status(w,identifier), modified=bool(w.prior_backup(file) and file.is_file() and
                           hashlib.sha256(file.read_bytes()).digest()!=hashlib.sha256(w.prior_backup(file).read_bytes()).digest())))
    return result


def load(w, identifier, original=False):
    name = resource(identifier)
    if name not in w.assets:
        raise ValueError('游戏资源索引中没有这个主界面')
    file, seed = w.assets[name]
    file = (w.prior_backup(file) or file) if original else file
    if not file.is_file():
        raise ValueError('请先在游戏中下载对应主界面资源')
    raw = w.wbtool.decrypt_bytes(file.read_bytes(), w.KEY, seed)
    return w.UnityPy.load(raw), raw


def references(env):
    return {entry.path.lower() for file in env.file.files.values() if hasattr(file, 'externals') for entry in file.externals}


def embed_dependencies(w, env, donor, target=None):
    shader=w.load_original_bundle('shader')
    allowed={'archive:/'+name.lower()+'/'+name.lower() for name,file in shader.file.files.items() if hasattr(file,'objects')}
    allowed=allowed|{'library/unity default resources','resources/unity_builtin_extra'}
    def missing():
        internal={name.lower() for name,file in env.file.files.items() if hasattr(file,'objects')}
        return {path.rsplit('/',1)[-1] for path in references(env)-allowed
                if path.rsplit('/',1)[-1] not in internal}
    if not missing():
        return
    from client_index import open_index
    with closing(open_index(w.P,w.DATA/'cache')) as db:
        names=[row[0] for row in db.execute(
            'WITH RECURSIVE deps(i) AS (SELECT i FROM a WHERE n=? UNION SELECT r.t FROM r JOIN deps ON r.f=deps.i) SELECT a.n FROM a JOIN deps ON a.i=deps.i',
            (resource(donor),))]
    pool=[]
    for name in names:
        if name in (resource(donor),'shader') or name not in w.assets:
            continue
        dependency=w.load_original_bundle(name)
        pool.append(dependency)
    while missing():
        needed=missing()
        selected=next((dependency for dependency in pool
                       if needed & {name.lower() for name,file in dependency.file.files.items() if hasattr(file,'objects')}),None)
        if selected is None:
            raise ValueError('主界面缺少已下载的模型或贴图依赖：'+', '.join(sorted(needed)))
        for name,file in selected.file.files.items():
            if name not in env.file.files:
                env.file.files[name]=file
        pool.remove(selected)


def validate(w, identifier, raw):
    target, _ = load(w, identifier, original=True)
    env = w.UnityPy.load(raw)
    internal={name.lower() for name,file in env.file.files.items() if hasattr(file,'objects')}
    unresolved={path for path in references(env)-references(target)-{'library/unity default resources','resources/unity_builtin_extra'}
                if path.rsplit('/',1)[-1] not in internal}
    if unresolved:
        raise ValueError('主界面的公共资源依赖不兼容，已中止替换')
    containers = [(key, value) for obj in env.objects if obj.type.name=='AssetBundle'
                  for key, value in obj.read().m_Container]
    if not containers or not any(key == resource(identifier) for key, value in containers):
        raise ValueError('主界面入口校验失败')
    if not any(obj.type.name=='GameObject' for obj in env.objects):
        raise ValueError('主界面缺少根对象')
    from home_bundle import validate_references
    validate_references(env,w.load_original_bundle('shader'))
    atlas_pages=set()
    texture_names=set()
    for obj in env.objects:
        if obj.type.name=='Texture2D':
            texture_names.add(obj.read().m_Name)
        elif obj.type.name=='TextAsset':
            item=obj.read()
            if item.m_Name.endswith('.atlas'):
                atlas_pages.update(Path(line.strip()).stem for line in item.m_Script.splitlines()
                                   if re.fullmatch(r'craft_video_\d+\.png',line.strip()))
    if not atlas_pages.issubset(texture_names):
        raise ValueError('视频图集页与纹理资源不一致')
    return env


def retarget(w, env, identifier):
    """Rename internal CAB identities to allow donor and target to coexist."""
    root_file=next(file for file in env.file.files.values() if hasattr(file,'objects'))
    mapping = {}
    salt = hashlib.sha256((str(identifier)+uuid.uuid4().hex).encode()).hexdigest()[:32]
    for name in env.file.files:
        if name.startswith('CAB-'):
            stem=name.removesuffix('.resS')
            mapping[name] = 'CAB-'+hashlib.sha256((salt+stem).encode()).hexdigest()[:32]+('.resS' if name.endswith('.resS') else '')
    for obj in list(env.objects):
        if obj.type.name=='AssetBundle' and obj.assets_file is root_file:
            tree=obj.read_typetree()
            tree['m_Name']=resource(identifier)+'.a'
            roots=[info for key,info in tree['m_Container'] if root_file.objects.get(info['asset']['m_PathID']) and root_file.objects[info['asset']['m_PathID']].type.name=='GameObject']
            if len(roots)!=1:raise ValueError('主界面根节点不唯一')
            tree['m_Container']=[(resource(identifier),roots[0])]
            # New references (video atlas pages) must be included in preload records.
            preload=tree['m_PreloadTable']
            known={(item['m_FileID'],item['m_PathID']) for item in preload}
            for other in obj.assets_file.objects.values():
                if (0,other.path_id) not in known:
                    preload.append(dict(m_FileID=0,m_PathID=other.path_id))
            for key,info in tree['m_Container']:
                info['preloadIndex']=0
                info['preloadSize']=len(preload)
            obj.save_typetree(tree)
        elif obj.type.name in ('Texture2D','Mesh'):
            tree=obj.read_typetree()
            stream=tree.get('m_StreamData')
            if stream and stream.get('path'):
                path=stream['path']
                for old,new in sorted(mapping.items(),key=lambda pair:-len(pair[0])):
                    path=path.replace(old,new)
                stream['path']=path
                obj.save_typetree(tree)
    for file in env.file.files.values():
        if hasattr(file,'externals'):
            for entry in file.externals:
                for old,new in sorted(mapping.items(),key=lambda pair:-len(pair[0])):
                    entry.path=entry.path.replace(old,new)
    renamed={}
    for name,file in env.file.files.items():
        new=mapping.get(name,name)
        if hasattr(file,'name'):
            file.name=new
        renamed[new]=file
    env.file.files=renamed
    raw=env.file.save(packer='lz4')
    validate(w,identifier,raw)
    return raw


def replacement(w, target, donor):
    # Read the original donor, so chained replacements remain predictable.
    env, _ = load(w, donor, original=True)
    target_env,_=load(w,target,original=True)
    embed_dependencies(w,env,donor,target_env)
    from home_bundle import flatten
    env=flatten(env)
    from home_audio import rebind_events
    env=rebind_events(w,env,target,donor)
    return retarget(w,env,target)


def commit(w, identifier, plain=None, donor=None):
    from config_pack import Transaction
    from error_report import record
    name=resource(identifier)
    file,seed=w.assets[name]
    with w.lock, tempfile.TemporaryDirectory(dir=w.DATA) as directory:
        tx=Transaction(Path(directory))
        backup=w.prior_backup(file)
        if plain is None:
            if backup is None:
                raise ValueError('此主界面没有原始备份')
            value=backup.read_bytes()
        else:
            validate(w,identifier,plain)
            value=w.wbtool.decrypt_bytes(plain,w.KEY,seed)
        tx.backups[Path(w.settings()['path'])/('主界面-'+str(identifier))/file.name]=backup or file
        tx.put(file,value)
        from home_audio import resources,replacements
        message=''
        if plain is not None and donor is not None:
            sounds,message=replacements(w,identifier,int(donor),Path(directory))
        else:
            sounds={name:w.prior_backup(w.assets[name][0]).read_bytes()
                    for name in resources(w,identifier).values() if w.prior_backup(w.assets[name][0])}
        for name,audio in sounds.items():
            target=w.assets[name][0];original=w.prior_backup(target) or target
            tx.backups[Path(w.settings()['path'])/('主界面-'+str(identifier))/target.name]=original
            tx.put(target,audio)
        from home_text import prepare
        text=prepare(w,identifier,donor,restore=plain is None)
        if text:
            master,payload,original=text
            tx.backups[Path(w.settings()['path'])/('主界面-'+str(identifier))/master.name]=original
            tx.put(master,payload)
        tx.commit(lambda progress:None)
        with _CACHE_LOCK:_PREVIEWS.clear()
    record(w.DATA,'主界面资源已写入','INFO','home-background','I_HOME_WRITE',
           dict(id=identifier,donor=donor,restore=plain is None,bytes=len(value),sha256=hashlib.sha256(value).hexdigest(),audio=message))
    return message


def artwork(w, identifier, full=False):
    prefix = ('UI/ArtCollection/Textures/BG/bg_artcollection_home_illustration_' if full
              else 'UI/Home/utx_pict_Illustration_')
    name = prefix + str(int(identifier))
    if name not in w.assets or not w.assets[name][0].is_file():
        raise ValueError('此主界面的完整预览图尚未下载，请先在游戏内下载资源')
    source=w.prior_backup(w.assets[name][0]) or w.assets[name][0]
    stat=source.stat();key=(str(w.OUT),str(source),stat.st_size,stat.st_mtime_ns,stat.st_ctime_ns,full)
    if key in _ARTWORK and _ARTWORK[key].is_file():return _ARTWORK[key]
    folder=w.OUT/'主界面'/'artwork-v4'/hashlib.sha256(repr(key).encode()).hexdigest()[:20]
    target=folder/('scene.webp' if full else 'cover.webp')
    if target.is_file():_ARTWORK[key]=target;return target
    env = w.load_original_bundle(name)
    texture = next((o.read() for o in env.objects if o.type.name == 'Texture2D'
                    and o.read().m_Name == name.rsplit('/', 1)[-1]), None)
    if texture is None:raise ValueError('未找到主界面的完整预览图')
    image=texture.image.convert('RGB');folder.mkdir(parents=True,exist_ok=True)
    temp=folder/(uuid.uuid4().hex+'.tmp')
    image.save(temp,'WEBP',quality=92);os.replace(temp,target)
    _ARTWORK[key]=target
    return target


def _cover(w, identifier):
    # Only the game's composed selection thumbnail is a cover. An animation atlas
    # is a collection of body parts and must never be used as a fallback image.
    return artwork(w, identifier)


def _preview(w,identifier,original=False):
    env,raw=load(w,identifier,original)
    texts=[obj.read() for obj in env.objects if obj.type.name=='TextAsset']
    embedded=next((text for text in texts if text.m_Name=='craft_home_preview.json'),None)
    if embedded:
        import base64
        saved=json.loads(embedded.m_Script)
        image=base64.b64decode(saved['image'],validate=True)
        if len(image)>8*1024*1024:raise ValueError('主界面预览数据过大')
        with Image.open(io.BytesIO(image)) as picture:picture.verify()
        folder=w.OUT/'主界面'/'cross-preview-v1'/hashlib.sha256(raw).hexdigest()[:20]
        folder.mkdir(parents=True,exist_ok=True)
        (folder/'scene.webp').write_bytes(image)
        result=dict(static=True,skeleton='',atlas='',background='scene.webp',pages=[],source=saved['source'])
        (folder/'preview.json').write_text(json.dumps(result),'utf8')
        return folder,result
    is_video=any(t.m_Name=='craft_video.json' for t in texts)
    if not is_video:
        # Retargeting preserves donor skeleton names. This identifies existing
        # replacements too, without depending on an optional sidecar recipe.
        sources=set()
        root_file=next(file for file in env.file.files.values() if hasattr(file,'objects'))
        for obj in root_file.objects.values():
            if obj.type.name=='AssetBundle':
                for _,value in obj.read().m_Container:
                    root=value.asset.read()
                    match=re.fullmatch(r'hi_(\d+)',getattr(root,'m_Name',''))
                    if match:sources.add(int(match.group(1)))
        if not sources:
            sources={int(match.group(1)) for t in texts
                     if (match:=re.fullmatch(r'spine_hi_(\d+)\.(?:skel|json|atlas)',t.m_Name))}
        if len(sources)!=1:
            raise ValueError('无法确认主界面预览来源，请恢复原资源后重试')
        image=artwork(w,next(iter(sources)),full=True)
        result=dict(static=True,skeleton='',atlas='',background=image.name,pages=[],source=next(iter(sources)))
        (image.parent/'preview.json').write_text(json.dumps(result),encoding='utf8')
        return image.parent,result
    folder=w.OUT/'主界面'/'preview-v3'/hashlib.sha256(raw).hexdigest()[:20]
    folder.mkdir(parents=True,exist_ok=True)
    info=folder/'preview.json'
    if info.is_file():
        saved=json.loads(info.read_text(encoding='utf8'))
        required=[saved['skeleton'],saved['atlas'],*saved['pages']]
        if saved.get('background'):required.append(saved['background'])
        if all((folder/Path(name).name).is_file() for name in required):
            return folder,saved
    texts=[obj.read() for obj in env.objects if obj.type.name=='TextAsset']
    skeleton=next((t for t in texts if t.m_Name.endswith(('.skel','.json'))),None)
    atlas=next((t for t in texts if t.m_Name.endswith('.atlas')),None)
    if skeleton is None or atlas is None:
        embed_dependencies(w,env,identifier)
        texts=[obj.read() for obj in env.objects if obj.type.name=='TextAsset']
        skeleton=next((t for t in texts if t.m_Name.endswith(('.skel','.json'))),None)
        atlas=next((t for t in texts if t.m_Name.endswith('.atlas')),None)
        if skeleton is None or atlas is None:
            image=cover(w,identifier)
            return image.parent,dict(static=True,skeleton='',atlas='',background='cover.webp',pages=[])
    skeleton_data=skeleton.m_Script.encode('utf8','surrogateescape')
    atlas_data=atlas.m_Script.encode('utf8','surrogateescape')
    # Export only atlas pages and static background, avoiding unrelated effect textures.
    pages=[]
    lines=atlas_data.decode('utf8').splitlines()
    for i,line in enumerate(lines[:-1]):
        if line.strip().endswith(('.png','.jpg')) and lines[i+1].startswith('size:'):
            pages.append(line.strip())
    def save_bytes(name,data):
        temp=folder/(uuid.uuid4().hex+'.tmp')
        try:
            temp.write_bytes(data);os.replace(temp,folder/Path(name).name)
        finally:temp.unlink(missing_ok=True)
    def save_image(name,image):
        temp=folder/(uuid.uuid4().hex+'.tmp')
        try:
            image.save(temp,'PNG');os.replace(temp,folder/name)
        finally:temp.unlink(missing_ok=True)
    save_bytes(Path(skeleton.m_Name).name,skeleton_data)
    save_bytes('home.atlas',atlas_data)
    background=None
    for obj in env.objects:
        if obj.type.name!='Texture2D':continue
        t=obj.read()
        page=next((p for p in pages if Path(p).stem==t.m_Name),None)
        if page:
            save_image(Path(page).name,t.image)
        elif background is None and t.m_Name.lower().startswith('bg_'):
            save_image('background.png',t.image);background='background.png'
    result=dict(skeleton=Path(skeleton.m_Name).name,atlas='home.atlas',background=background,
                pages=[Path(p).name for p in pages])
    save_bytes('preview.json',json.dumps(result).encode())
    return folder,result


def home_tile(w):
    # The native wide artwork is cropped around Lutia's face, with enough margin
    # for both the three-column desktop tile and the wider single-column layout.
    source=artwork(w,992512,full=True)
    target=source.parent/'home-tile-face-v1.webp'
    if not target.is_file():
        with Image.open(source) as image:
            width,height=image.size
            image=image.crop((round(width*.34),round(height*.01),round(width*.84),round(height*.58)))
            temp=target.with_name(uuid.uuid4().hex+'.tmp')
            image.save(temp,'WEBP',quality=92);os.replace(temp,target)
    return target
