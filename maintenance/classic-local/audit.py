import sys,pathlib,collections
sys.path.insert(0,'desktop_app/lib')
import UnityPy
d=pathlib.Path('.work/v12/gen1')
import json,csv
def read(n):return next(o.read().m_Script for o in UnityPy.load(str(d/('master_'+n+'.unity3d'))).objects if o.type.name=='TextAsset')
r=list(csv.DictReader(read('class_chara_master').splitlines()))
names=json.loads(read('classcharanametext'))['classcharanametext']['Chs']
import gc
out=[]
for a in r:
 if a['is_usable']!='1':continue
 i=a['skin_id']
 rec=dict(id=a['class_chara_id'],skin=i,name=names.get(a['class_chara_name'],a['description']),job=a['clan'],is3D=a['is_3D'],textures=[],version='')
 out.append(rec)
 f=d/f'ui_class_{i}.unity3d'
 if not f.exists():continue
 try:
  env=UnityPy.load(str(f))
  for o in env.objects:
   if o.type.name=='Texture2D':
    v=o.read()
    rec['textures'].append([v.m_Name,v.m_Width,v.m_Height])
   elif o.type.name=='TextAsset':
    x=o.read().m_Script
    if x.startswith('{'):rec['version']=json.loads(x).get('skeleton',{}).get('spine')
 except Exception as ex:rec['error']=str(ex)[:80]
 if len(out)%12==0:gc.collect()
print(collections.Counter(x['version'] for x in out))
print(collections.Counter((w,h) for x in out for _,w,h in x['textures']))
print('HD',len([x for x in out if any(max(w,h)>=2048 for _,w,h in x['textures'])]))
print([x for x in out if any(max(w,h)>=2048 for _,w,h in x['textures'])][:2])
(d/'audit.json').write_text(json.dumps(out,ensure_ascii=False,indent=1),'utf8')
