"""Discover split card artwork and keep its downloaded low quality copies in sync."""
import io
from pathlib import Path
from PIL import Image

PREFIX='Assets/_Wizard2Resources/Card/Textures/'


def layers(w, art):
    names={role:PREFIX+art+'_'+role for role in ('back','front')}
    if not all(name in w.assets for name in names.values()):return []
    return [(role,name) for role,name in names.items()]


def low_materials(w, name):
    if not name.startswith(PREFIX) or not name.endswith(('_front','_back')):return []
    # Match the actual high material dependency, not hard-coded material numbers.
    return ['Card/MaterialsLow/'+material.rsplit('/',1)[1]
            for material,dependencies in w.deps.items()
            if material.startswith('Card/Materials/') and name in dependencies
            and 'Card/MaterialsLow/'+material.rsplit('/',1)[1] in w.assets]


def allowed(w, art):
    return {n for _,name in layers(w,art) for n in [name,*low_materials(w,name)]}


def low_image(w, name, original, raw, texture_name):
    from card_texture import set_image
    seed=w.assets[name][1]
    env=w.UnityPy.load(w.wbtool.decrypt_bytes(original,w.KEY,seed))
    textures=[obj.read() for obj in env.objects if obj.type.name=='Texture2D'
              and obj.read().m_Name==texture_name]
    if len(textures)!=1:raise ValueError('分层卡图的低画质贴图无法唯一定位：'+name)
    texture=textures[0]
    with Image.open(io.BytesIO(raw)) as source:
        image=source.convert('RGBA').resize((texture.m_Width,texture.m_Height),Image.Resampling.LANCZOS)
    set_image(texture,image);texture.save()
    value=env.file.save(packer='lz4')
    check=w.UnityPy.load(value)
    next(o.read().image.load() for o in check.objects if o.type.name=='Texture2D' and o.read().m_Name==texture_name)
    return w.wbtool.decrypt_bytes(value,w.KEY,seed)


def expand(w, groups):
    for name,items in list(groups.items()):
        copies=low_materials(w,name)
        if not copies or not isinstance(items,list):continue
        raw=items[-1][1]
        for low in copies:
            path=w.assets[low][0]
            if path.is_file():groups[low]=low_image(w,low,path.read_bytes(),raw,Path(name).name)
    return groups


def sync_import(w, tx, manifest):
    """Older split-art packs may contain only the high resolution layers."""
    for item in manifest:
        name=item['name']
        copies=low_materials(w,name)
        if not copies:continue
        source=w.assets[name][0]
        if source not in tx.files:continue
        env=w.UnityPy.load(w.wbtool.decrypt_bytes(tx.current(source),w.KEY,w.assets[name][1]))
        texture=next(o.read() for o in env.objects if o.type.name=='Texture2D' and o.read().m_Name==Path(name).name)
        stream=io.BytesIO();texture.image.save(stream,'PNG')
        for low in copies:
            path=w.assets[low][0]
            if path in tx.files or not path.is_file():continue
            tx.put(path,low_image(w,low,tx.current(path),stream.getvalue(),Path(name).name))
            tx.backups[Path(w.settings()['path'])/item['owner']/path.name]=w.prior_backup(path) or path
