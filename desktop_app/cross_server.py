"""Semantic, transactional imports into the other local client."""
import base64
import copy
import io
import json
import tempfile
import zipfile
from pathlib import Path

from config_pack import Transaction, allowed, differences, digest


def card_pending(w, card, request):
    slots = w.slots(card)
    groups = {}
    for index, value in request.get('changes', {}).items():
        _, name, file = slots[int(index)]
        groups.setdefault(name, []).append((file, base64.b64decode(value, validate=True)))
    from card_layers import expand
    expand(w,groups)
    for name, items in list(groups.items()):
        if not name.startswith('Card/IconCrest/CRT_'):
            continue
        emblem = 'utx_tex_em_'+name.rsplit('CRT_',1)[1]
        target = 'UI/Emblem/'+emblem
        if target not in w.assets or not w.assets[target][0].is_file():
            continue
        from PIL import Image
        with Image.open(io.BytesIO(w.original_png(target,Path(emblem+'.png')))) as template, Image.open(io.BytesIO(items[-1][1])) as image:
            out=io.BytesIO();image.convert('RGBA').resize(template.size,Image.Resampling.LANCZOS).save(out,'PNG')
        groups[target]=[(Path(emblem+'.png'),out.getvalue())]
    valid={face['art'] for face in w.variant_faces(card['art'],card['evo'])}
    for art, action in request.get('foils',{}).items():
        if art not in valid or action not in valid|w.foil.PRESETS.keys()|{'original'}:
            raise ValueError('无效的闪卡配置')
        groups[w.foil.name(art)]=w.foil.replacement(w,art,action)
    donors={slots[int(target)][1]:slots[int(source)][1] for target,source in request.get('sources',{}).items()}
    encoded={name:items if isinstance(items,bytes) else w.encode(name,w.assets[name][0].read_bytes(),items,donor_name=donors.get(name)) for name,items in groups.items()}
    if request.get('field') or request.get('variantFields'):
        if card['typ']!=1:raise ValueError('此卡牌没有战场取景')
        encoded[w.MASTER]=w.patch_card_fields(w.assets[w.MASTER][0].read_bytes(),card,dict(base=request.get('field'),variants=request.get('variantFields',{})))
    return encoded


def pack_material(w, name, encrypted):
    """Embed source textures, and describe shared shader references by name."""
    from client_index import open_index
    from contextlib import closing
    from home_bundle import flatten, pointers, validate_references
    env=w.UnityPy.load(w.wbtool.decrypt_bytes(encrypted,w.KEY,w.assets[name][1]))
    shader=w.load_original_bundle('shader')
    shader_files={file.name.lower():file for file in shader.file.files.values() if hasattr(file,'objects')}
    pool={}
    with closing(open_index(w.P,w.DATA/'cache')) as db:
        dependencies=[row[0] for row in db.execute('WITH RECURSIVE deps(i) AS (SELECT i FROM a WHERE n=? UNION SELECT r.t FROM r JOIN deps ON r.f=deps.i) SELECT a.n FROM a JOIN deps ON a.i=deps.i',(name,))]
    for dep in dependencies:
        if dep in (name,'shader') or dep not in w.assets:continue
        for key,file in w.load_original_bundle(dep).file.files.items():
            if hasattr(file,'objects'):pool[key.lower()]=(key,file)
    while True:
        internal={file.name.lower() for file in env.file.files.values() if hasattr(file,'objects')}
        missing={entry.path.rsplit('/',1)[-1].lower() for file in env.file.files.values() if hasattr(file,'objects') for entry in file.externals
                 if entry.path.lower() not in ('library/unity default resources','resources/unity_builtin_extra')}-internal-shader_files.keys()
        if not missing:break
        for key in missing:
            if key not in pool:raise ValueError('跨服材质缺少来源依赖：'+name)
            fname,file=pool[key];env.file.files[fname]=file
    # CN-exclusive home effects can use shaders absent in the global bundle.
    # Carry only reachable, verified Windows shader objects, rather than guessing
    # a similarly named target shader or copying the whole shared shader library.
    reachable={}
    queue=[]
    for obj in env.objects:
        for ptr in pointers(obj.read_typetree()):
            if ptr['m_FileID'] and ptr['m_PathID']:
                cab=obj.assets_file.externals[ptr['m_FileID']-1].path.rsplit('/',1)[-1].lower()
                if cab in shader_files:queue.append((cab,ptr['m_PathID']))
    while queue:
        cab,pid=queue.pop()
        if pid in reachable.setdefault(cab,set()):continue
        file=shader_files[cab]
        if pid not in file.objects:raise ValueError('来源着色器引用不完整')
        obj=file.objects[pid]
        if obj.type.name!='Shader':raise ValueError('来源公共资源不是着色器')
        reachable[cab].add(pid)
        for ptr in pointers(obj.read_typetree()):
            if not ptr['m_PathID']:continue
            linked=file.externals[ptr['m_FileID']-1].path.rsplit('/',1)[-1].lower() if ptr['m_FileID'] else cab
            if linked not in shader_files:raise ValueError('来源着色器包含未知外部依赖')
            queue.append((linked,ptr['m_PathID']))
    for cab,ids in reachable.items():
        file=copy.copy(shader_files[cab]);file.objects={pid:copy.copy(file.objects[pid]) for pid in ids}
        for obj in file.objects.values():obj.assets_file=file
        env.file.files[file.name]=file
    env=flatten(env)
    validate_references(env,shader)
    return env.file.save(packer='lz4'),{}


def rebind_material(w, raw, source_shaders):
    from home_bundle import pointers, validate_references
    env=w.UnityPy.load(raw);shader=w.load_original_bundle('shader')
    if not source_shaders:
        validate_references(env,shader)
        return raw
    choices={}
    for file in shader.file.files.values():
        if not hasattr(file,'objects'):continue
        for obj in file.objects.values():
            if obj.type.name!='Shader':continue
            tree=obj.read_typetree();label=tree.get('m_ParsedForm',{}).get('m_Name') or tree.get('m_Name')
            choices.setdefault(label,[]).append((file,obj.path_id))
    for obj in env.objects:
        tree=obj.read_typetree();dirty=False;file=obj.assets_file
        for ptr in pointers(tree):
            if not ptr['m_FileID'] or not ptr['m_PathID']:continue
            external=file.externals[ptr['m_FileID']-1]
            key=external.path.rsplit('/',1)[-1].lower()+':'+str(ptr['m_PathID'])
            if key not in source_shaders:continue
            matches=choices.get(source_shaders[key],[])
            if len(matches)!=1:raise ValueError('目标服着色器缺失或不唯一：'+str(source_shaders[key]))
            linked,pid=matches[0];path='archive:/'+linked.name+'/'+linked.name
            index=next((i for i,e in enumerate(file.externals,1) if e.path.lower()==path.lower()),None)
            if index is None:
                item=copy.copy(external);item.path=path;file.externals.append(item);index=len(file.externals)
            ptr['m_FileID'],ptr['m_PathID']=index,pid;dirty=True
        if dirty:obj.save_typetree(tree)
    raw=env.file.save(packer='lz4');validate_references(w.UnityPy.load(raw),shader)
    return raw


def export_card(w, identifier, request, archive):
    cards={str(c['id']):c for c in w.cards};owner=str(identifier)
    if owner not in cards:raise ValueError('来源服没有该卡牌')
    card=cards[owner];pending=card_pending(w,card,request)
    names=allowed(w,owner,cards)
    if pending.keys()-names:raise ValueError('跨服更改包含非当前卡牌资源')
    entries=[]
    faces={f['art'] for f in w.variant_faces(card['art'],card['evo'])}
    with zipfile.ZipFile(archive,'w',zipfile.ZIP_DEFLATED) as package:
        for name in sorted(names & w.assets.keys()):
            file=w.assets[name][0]
            if not file.is_file():continue
            base=w.prior_backup(file)
            original=(base or file).read_bytes();current=pending.get(name,file.read_bytes())
            for meta,value in differences(w,owner,name,original,current,cards):
                if meta['kind']=='resource':
                    is_face=name.startswith('Card/Materials/') and name.rsplit('/',1)[-1].removesuffix('_M') in faces
                    if name.startswith(('Assets/_Wizard2Resources/Card/Textures/','Card/Header/','Card/IconCrest/','UI/Emblem/')) or is_face:
                        env=w.UnityPy.load(w.wbtool.decrypt_bytes(current,w.KEY,w.assets[name][1]))
                        if is_face:
                            # Main textures may remain in an external source dependency.
                            image=w.main_texture(name,env).image
                        else:image=next(obj.read().image for obj in env.objects if obj.type.name=='Texture2D' and obj.read().m_Name==Path(name).name)
                        stream=io.BytesIO();image.save(stream,'PNG');entry='images/'+str(len(entries))+'.png'
                        package.writestr(entry,stream.getvalue());meta['image']=entry
                    else:
                        value,shaders=pack_material(w,name,current);meta=dict(kind='cross-material',shaders=shaders)
                package.writestr(str(len(entries)),value);entries.append(dict(owner=owner,name=name,**meta))
        if not entries:raise ValueError('此卡牌没有已写入或待写入的更改')
        package.writestr('manifest',json.dumps(entries))


def execute(w, request):
    source=w.SERVER;destination='global' if source=='cn' else 'cn'
    cfg=w.server_profiles.settings(w.BASE_DATA,destination)
    if not cfg.get('gamePath'):raise ValueError('请先切换到'+w.server_profiles.LABELS[destination]+'模式，在设置中保存游戏路径，再返回导入')
    kind=request.get('kind');identifier=int(request['id'])
    with tempfile.TemporaryDirectory(dir=w.BASE_DATA) as directory:
        scratch=Path(directory)
        if kind=='card':
            archive=scratch/'changes.zip';export_card(w,identifier,request,archive)
        elif kind=='stage':
            # Only the installed source files define this operation. A pending
            # image/crop sent by an old frontend must never become the source.
            stage=identifier
            file,target=w.stage_recipe(stage,0)
            recipe=json.loads(file.read_bytes()) if file.is_file() else {}
            if (recipe.get('stamp')!=str(target.stat().st_mtime_ns) and recipe.get('sceneHash')!=digest(target.read_bytes())) or not recipe.get('src','').startswith('data:image/png;base64,'):
                recipe=None
            stage_payloads={}
            if recipe is None:
                for suffix in ('_Reduction','_FullBake_Reduction'):
                    name=f'Scenes/BGb{stage:05}{suffix}'
                    stage_payloads[name]=pack_material(w,name,w.assets[name][0].read_bytes())
        elif kind=='home':
            from home_background import resource, load, preview
            from home_audio import resources
            from home_text import values
            name=resource(identifier)
            env,raw=load(w,identifier)
            preview_folder,info=preview(w,identifier)
            donor=info.get('source',identifier)
            # Carry a composed preview with the bundle. CN-exclusive illustrations
            # need not exist in the destination's artwork catalogue.
            item=next((obj for obj in env.objects if obj.type.name=='TextAsset' and obj.read().m_Name=='craft_home_preview.json'),None)
            if item is None:
                template=next(obj for obj in env.objects if obj.type.name=='TextAsset')
                item=copy.copy(template);file=template.assets_file
                item.path_id=max(file.objects)+1;file.objects[item.path_id]=item
            text=item.read();text.m_Name='craft_home_preview.json'
            text.m_Script=json.dumps(dict(source=int(donor),image=base64.b64encode((preview_folder/info['background']).read_bytes()).decode()))
            text.object_reader=item;text.save()
            encrypted=w.wbtool.decrypt_bytes(env.file.save(packer='lz4'),w.KEY,w.assets[name][1])
            home_raw,shader_names=pack_material(w,name,encrypted)
            voices=[]
            from banks import media_slots
            for sound in resources(w,identifier).values():
                path=w.assets[sound][0]
                if not path.is_file():continue
                voices.extend((sound,key,payload) for key,payload in media_slots(path.read_bytes()).items())
            subtitles=values(w,w.assets[w.MASTER][0].read_bytes(),identifier)
        else:raise ValueError('未知跨服导入类型')
        try:
            w.configure_profile(destination)
            if kind=='card':
                from config_pack import execute as import_pack
                message=import_pack(w,'import',['cards'],None,archive,lambda p,label:None,cross=True)
            elif kind=='stage':
                tx=Transaction(scratch)
                if recipe is not None:
                    names=w.stages.groups(stage,0,b'',recipe)
                    payloads={name:w.encode(name,(w.prior_backup(w.assets[name][0]) or w.assets[name][0]).read_bytes(),items,stage_options=recipe) for name,items in names.items()}
                else:
                    payloads={}
                    for name,(raw,shaders) in stage_payloads.items():
                        if name not in w.assets:raise ValueError('目标服没有对应场地')
                        plain=rebind_material(w,raw,shaders)
                        payloads[name]=w.wbtool.decrypt_bytes(plain,w.KEY,w.assets[name][1])
                for name,payload in payloads.items():
                    target=w.assets[name][0];original=w.prior_backup(target) or target
                    tx.backups[Path(w.settings()['path'])/('战场-'+str(stage))/target.name]=original
                    tx.put(target,payload)
                file,target=w.stage_recipe(stage,0);info=dict(recipe,sceneHash=digest(tx.current(target))) if recipe is not None else {};info.pop('stamp',None)
                tx.put(file,json.dumps(info).encode());tx.commit(lambda p:None);message='背景已转换'
            else:
                from home_background import resource,validate
                from home_text import apply,values
                from banks import media_slots,replace_media
                name=resource(identifier)
                if name not in w.assets:raise ValueError('目标服没有对应主界面，请选择两服共有的主界面作为替换目标')
                plain=rebind_material(w,home_raw,shader_names);validate(w,identifier,plain)
                tx=Transaction(scratch)
                def put(name,payload):
                    path=w.assets[name][0]
                    if not path.is_file():raise ValueError('请先在目标游戏中下载资源：'+name)
                    tx.backups[Path(w.settings()['path'])/('主界面-'+str(identifier))/path.name]=w.prior_backup(path) or path
                    tx.put(path,payload)
                put(name,w.wbtool.decrypt_bytes(plain,w.KEY,w.assets[name][1]))
                from home_audio import resources
                for sound in resources(w,identifier).values():
                    backup=w.prior_backup(w.assets[sound][0])
                    if backup:put(sound,backup.read_bytes())
                for index,(sound,key,payload) in enumerate(voices):
                    if sound not in w.assets:continue # Languages absent in this client.
                    path=w.assets[sound][0];original=(w.prior_backup(path) or path).read_bytes()
                    if key not in media_slots(original):raise ValueError('目标主界面语音事件版本不同，未写入更改')
                    ref=scratch/('home-voice-'+str(index)+'.wem')
                    ref.with_suffix('.media.json').write_text(json.dumps(dict(bank=key[0],media=key[1])))
                    put(sound,replace_media(tx.current(path),[(ref,payload)],original))
                current=tx.current(w.assets[w.MASTER][0]);labels=values(w,current,identifier)
                put(w.MASTER,apply(w,current,identifier,{key:subtitles.get(key,'') for key in labels}))
                tx.commit(lambda p:None);message='主界面、语音与台词已转换'
            return '已导入'+w.server_profiles.LABELS[destination]+'并自动备份、写入。请重启目标游戏查看。'+message
        finally:
            w.configure_profile(source)
