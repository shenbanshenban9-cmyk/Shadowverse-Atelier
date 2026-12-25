"""Prepare Spine JSON for the two local PC prefab roles without bundling game files."""
import json,sys,pathlib,copy,re
lib=pathlib.Path(sys.argv[1])
def adapt(o):
    if isinstance(o,list):
        for v in o:adapt(v)
    elif isinstance(o,dict):
        if isinstance(o.get('curve'),(float,int)):
            for k in ('curve','c2','c3','c4'):o.pop(k,None)
        for v in o.values():adapt(v)
def convert(s):
    def mix(f):
        for k,axes in {'rotateMix':['mixRotate'],'translateMix':['mixX','mixY'],'scaleMix':['mixScaleX','mixScaleY'],'shearMix':['mixShearY']}.items():
            if k in f:
                for axis in axes:f[axis]=f[k]
                del f[k]
    for b in s['bones']:
        if 'transform' in b:b['inherit']=b.pop('transform')
    for c in s.get('transform',[])+s.get('path',[]):mix(c)
    anim=s.pop('animations')
    s['skeleton']['spine']='4.2.38'
    for skin in ['JP','US','EN']:
        if not any(v['name']==skin for v in s['skins']):s['skins'].append(dict(name=skin,attachments={}))
    for a in anim.values():
        adapt(a)
        for frames in a.get('transform',{}).values():
            for f in frames:mix(f)
        for t in a.get('path',{}).values():
            for f in t.get('mix',[]):mix(f)
            for key in ('position','spacing'):
                for f in t.get(key,[]):f['value']=f.get(key,0)
        a.pop('events',None)
        for b in a.get('bones',{}).values():
            prev=None
            for f in b.get('rotate',[]):
                v=f.pop('angle',0)
                if prev is not None:
                    v-=360*int((v-prev)/360)
                    if v-prev>180:v-=360
                    if v-prev< -180:v+=360
                f['value']=prev=v
        for t in a.get('slots',{}).values():
            if 'color' in t:t['rgba']=t.pop('color')
        if 'deform' in a:a['attachments']={skin:{slot:{p:{'deform':fs} for p,fs in parts.items()} for slot,parts in slots.items()} for skin,slots in a.pop('deform').items()}
    return anim
def prepare(i):
    out=lib/'Extras'/str(i)
    s=json.loads((lib/f'{i}.json').read_text('utf8'))['skeleton']
    anim=convert(s)
    def save(role,actions,scale):
        obj=copy.deepcopy(s)
        root=obj['bones'][0]
        for k in ['scaleX','scaleY']:root[k]=root.get(k,1)*scale
        # Bones that discard parent scale still need the global unit conversion.
        for bone in obj['bones'][1:]:
            if bone.get('inherit','').lower() in ('noscale','noscaleorreflection','onlytranslation'):
                for k in ('scaleX','scaleY'):bone[k]=bone.get(k,1)*scale
        obj['animations']={}
        obj['events']={}
        for name,(motion,code) in actions.items():
            t=copy.deepcopy(anim.get(motion,anim['idle']))
            if code:
                t['events']=[]
                for lang,end in [('2_US','eng'),('1_JP','jpn')]:
                    key=f'{lang}/dx_btl_TARGETID_{code//100:02}_{code%100}_{end}'
                    obj['events'][key]={'audio':key+'.mp3'}
                    t['events'].append(dict(time=0,name=key))
            obj['animations'][name]=t
        (out/(role+'.json')).write_text(json.dumps(obj,separators=(',',':')),'utf8')
    act={'00_idle':('idle',0),'11_result_win':('positive',1101),'11_result_win_loop':('idle',0),'12_result_lose_loop':('idle',0)}
    for j in range(1,6):act[f'01_damage_{j}']=('damage',100+j)
    for j in (1,2):act[f'02_lose_{j}']=('negative' if j==1 else 'negative_2',200+j)
    for j,(name,k) in enumerate(zip('hello thanks good sorry shock think'.split(),'greet positive positive_2 negative shock think'.split()),3):act[f'{j:02}_{name}']=(k,j*100+1)
    motion=(out/'excite.txt').read_text('ascii').strip()
    if motion not in anim:raise ValueError(f'no excite motion {motion}')
    act['09_excite']=(motion,901)
    for j in (1,2,3):
        for c in 'ab':act[f'10_extra_{c}{j}']=('extra_2' if c=='b' and 'extra_2' in anim else next((k for k in ('extra','extra_1_'+'abc'[j-1],'extra_1_a','extra_2') if k in anim),'idle'),1000+j)
    scale=1450/max(s['skeleton']['height'],1)
    save('class',act,scale)
    save('vs',{k:('idle',0) for k in ['idle_1P','idle_2P','none']},scale*2)
for row in json.loads((lib/'catalog.json').read_text('utf8')):
    try:prepare(row['id'])
    except Exception as e:print(row['id'],repr(e))
