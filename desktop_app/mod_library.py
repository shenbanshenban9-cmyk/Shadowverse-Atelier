"""Index installed changes by the same owners used by portable ZIP export."""
from collections import OrderedDict
from config_pack import differences, records
import master_edits
import json
import re

_cache = OrderedDict()
LABELS = {'home-text':'台词', 'card-name':'卡名', 'summon-name':'召唤物',
          'field':'战场取景', 'voice':'语音', 'home-bundle':'主界面画面'}


def changed(w, owner, name, path, backup, cards, tracked, tables):
    stat, old = path.stat(), backup.stat()
    stamp = (owner, name, path, stat.st_size, stat.st_mtime_ns,
             backup, old.st_size, old.st_mtime_ns)
    if stamp in _cache:
        return _cache[stamp], stat.st_mtime
    if name == w.MASTER and owner in tracked:
        kinds = tracked[owner]
    elif name == w.MASTER and owner in cards:
        # Read each shared table once, comparing the same UV columns as battle_field.fields.
        def values(file):
            if file not in tables:
                raw=file.read_bytes()
                tables[file]=(dict(w.game_data.table(raw,'MasterTextLabel')),
                              {r[0]:r[26:38] for r in w.game_data.table(raw,'CardResourceMaster')})
            return tables[file]
        before,old_fields=values(backup)
        after,new_fields=values(path)
        card=cards[owner]
        kinds=set()
        if before.get('CN_'+owner)!=after.get('CN_'+owner):kinds.add('card-name')
        if owner=='10734120' and before.get('ENT_107341200')!=after.get('ENT_107341200'):kinds.add('summon-name')
        if card['typ']==1:
            ids={w.game_cards[card['id']][2]}
            ids.update(w.variant_resource(card,f['variant']) for f in w.variant_faces(card['art'],card['evo']) if f['variant'] and not f['state'])
            if any(old_fields.get(i)!=new_fields.get(i) for i in ids):kinds.add('field')
    elif name == w.MASTER or name.endswith('.pck'):
        kinds = {meta['kind'] for meta, _ in differences(
            w, owner, name, backup.read_bytes(), path.read_bytes(), cards)}
    else:
        kinds = {'resource'} if stat.st_size != old.st_size or path.read_bytes()!=backup.read_bytes() else set()
    _cache[stamp] = kinds
    if len(_cache)>4096:
        _cache.popitem(last=False)
    return kinds, stat.st_mtime


def tag(w, owner, name, kind, card):
    if kind in LABELS:return LABELS[kind]
    if owner.startswith('战场-'):return '战斗背景'
    if owner.startswith('主界面-'):return '主界面画面'
    if 'Header/' in name:return '横幅'
    if 'IconCrest/' in name or 'Emblem/' in name:return '纹章与信仰'
    if any(name==w.foil.name(f['art']) for f in w.variant_faces(card['art'],card['evo'])):return '闪卡'
    return '卡面'


def inventory(w,key=None):
    if key is not None and not re.fullmatch(r'(?:主界面-|战场-)?[1-9][0-9]{0,10}',key):
        raise ValueError('模组编号无效')
    if not w.P:
        return dict(connected=False,items=[],server=w.SERVER)
    cards={str(c['id']):c for c in w.cards}
    indices={str(c['id']):i for i,c in enumerate(w.cards)}
    raw=w.assets[w.MASTER][0].read_bytes()
    labels=dict(w.game_data.table(raw,'MasterTextLabel')) if key is None or key.startswith('主界面-') else {}
    state=master_edits.read(w)
    tracked={}
    if state.get('applied_sha')==master_edits.digest(raw):
        for record in state['entries'].values():
            tracked.setdefault(record['owner'],set()).add(record['kind'])
    items={};tables={}
    owners=None if key is None else [key]
    for owner,name,path,backup in records(w,{'cards','stages','homes'},owners,cards,inventory=True):
        kinds,stamp=changed(w,owner,name,path,backup,cards,tracked,tables)
        if not kinds:continue
        if owner not in items:
            card=cards.get(owner)
            identifier=int(owner.split('-')[-1])
            if card:
                group='cards'
                title=card['name']
            elif owner.startswith('战场-'):
                group='stages'
                title=f'场地 {identifier:02}'
            else:
                group='homes'
                title=labels.get('HomeIllustrationName_'+str(identifier)) or '主界面 '+str(identifier)
            items[owner]=dict(key=owner,id=identifier,index=indices.get(owner),group=group,
                              name=title,alias=card.get('originalName','') if card else '',art=card['art'] if card else '',
                              tags=[],modified=0)
        item=items[owner]
        item['modified']=max(item['modified'],int(stamp))
        item['tags']=sorted(set(item['tags'])|{tag(w,owner,name,k,cards.get(owner)) for k in kinds})
    if key is not None:
        return dict(connected=True,items=list(items.values()),server=w.SERVER)
    try:
        favorites=json.loads((w.DATA/'mod-favorites.json').read_bytes())
        if not isinstance(favorites,list):favorites=[]
    except (OSError,ValueError):
        favorites=[]
    return dict(connected=True,items=list(items.values()),server=w.SERVER,favorites=favorites)
