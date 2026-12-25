"""Map native home click lines onto the target's existing Wwise events."""
import json,re
from pathlib import Path
from banks import event_media,ordered_media,replace_media


def resources(w,identifier):
    pattern=re.compile(r'sound/Windows/d/([^/]+)/dx_home_'+str(int(identifier))+r'\.pck$')
    return {m.group(1):name for name in w.assets if (m:=pattern.fullmatch(name))}


def status(w,identifier):
    return any(w.assets[n][0].is_file() for n in resources(w,identifier).values())


def original(w,name):
    path=w.assets[name][0];path=w.prior_backup(path) or path
    if not path.is_file():raise ValueError('主界面语音资源未下载：'+name)
    return path.read_bytes()


def replacements(w,target,donor,scratch):
    targets=resources(w,target);sources=resources(w,donor);output={};count=0
    for language,name in targets.items():
        # Reset a previous voice swap if this donor has no corresponding bank.
        path=w.assets[name][0];backup=w.prior_backup(path)
        if language not in sources or not w.assets[sources[language]][0].is_file():
            if backup and path.is_file():output[name]=backup.read_bytes()
            continue
        base=original(w,name);source=original(w,sources[language])
        slots=ordered_media(base);donor_slots=ordered_media(source)
        target_names=[f'Play_dx_home_{target}_{n}' for n in range(1,33)]
        source_names=[f'Play_dx_home_{donor}_{n}' for n in range(1,33)]
        target_events=event_media(base,target_names);source_events=event_media(source,source_names)
        changes=[]
        for n,(tn,sn) in enumerate(zip(target_names,source_names)):
            if tn not in target_events or sn not in source_events:continue
            key,_=slots[int(target_events[tn])-1]
            _,audio=donor_slots[int(source_events[sn])-1]
            file=scratch/(language.replace('/','_')+str(n)+'.wem')
            file.with_suffix('.media.json').write_text(json.dumps(dict(bank=key[0],media=key[1])))
            changes.append((file,audio))
        if not changes:
            raise ValueError('主界面语音事件格式不兼容，已取消本次写入：'+language)
        output[name]=replace_media(base,changes,base);count+=len(changes)
    if count:return output,f'已同步 {count} 条主界面语音。'
    if not sources:return output,'此来源在本机索引中没有独立主界面语音包，未生成角色语音。'
    return output,'目标没有可映射的同语言主界面语音槽，未更改角色语音。'

def varint(value):
    result=bytearray()
    while value>127:
        result.append((value&127)|128);value>>=7
    result.append(value);return bytes(result)


def rebind_events(w,env,target,donor):
    # Spine posts the names embedded in its timelines. Wwise banks are loaded for
    # the selected target, so timeline names must address that same target bank.
    if not resources(w,target) or not resources(w,donor):return env
    source=str(int(donor)).encode();destination=str(int(target)).encode()
    pattern=re.compile(rb'(?:(?:1_JP|2_US|JP|US)/)?(?:Play_)?dx_home_'+source+rb'_[A-Za-z0-9_]+(?: ?\.mp3)?')
    changed=False
    for obj in env.objects:
        if obj.type.name!='TextAsset':continue
        tree=obj.read_typetree();name=tree['m_Name']
        if not name.endswith(('.skel','.json')):continue
        raw=tree['m_Script'].encode('utf8','surrogateescape')
        if name.endswith('.json'):
            document=json.loads(raw)
            def rewrite(value):
                if isinstance(value,str):return value.replace('dx_home_'+str(donor)+'_','dx_home_'+str(target)+'_')
                if isinstance(value,list):return [rewrite(v) for v in value]
                if isinstance(value,dict):return {rewrite(k):rewrite(v) for k,v in value.items()}
                return value
            value=json.dumps(rewrite(document),ensure_ascii=False,separators=(',',':')).encode()
        else:
            value=raw
            for match in reversed(list(pattern.finditer(raw))):
                before=match.group();after=before.replace(b'dx_home_'+source+b'_',b'dx_home_'+destination+b'_')
                length=varint(len(before)+1);start=match.start()-len(length)
                if start<0 or raw[start:match.start()]!=length:
                    raise ValueError('主界面 Spine 语音字符串格式不兼容，已取消写入')
                value=value[:start]+varint(len(after)+1)+after+value[match.end():]
        if value!=raw:
            tree['m_Script']=value.decode('utf8','surrogateescape');obj.save_typetree(tree);changed=True
    if changed:return w.UnityPy.load(env.file.save(packer='lz4'))
    return env
