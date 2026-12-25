import sys,pathlib,collections
sys.path.insert(0,'desktop_app/lib')
import UnityPy
d=pathlib.Path('.work/v12/gen1')

import json,re,struct
out=pathlib.Path('release-v1.2/ClassicLeaders')
out.mkdir(exist_ok=True)
catalog=[]
for a in json.loads((d/'audit.json').read_text('utf8')):
 if not a['textures'] or min(min(t[1:]) for t in a['textures'])<2048:continue
 i=a['skin']
 if not i.isdigit():continue
 try:
  tx={};atl=[];sk=None
  for o in UnityPy.load(str(d/f'ui_class_{i}.unity3d')).objects:
   if o.type.name=='TextAsset':
    x=o.read().m_Script
    if x.startswith('{'):
     if sk is None or o.read().m_Name==f'class_{i}':sk=json.loads(x)
    else:atl.append(x.strip())
   if o.type.name=='Texture2D':
    v=o.read();tx[v.m_Name]=v
  atlas='\n\n'.join(atl)
  pages=re.findall(r'^([^\r\n]+)\.png\s*$',atlas,re.M)
  assert sk and pages and 'idle' in sk['animations']
  assert all(page in tx for page in pages)
  for j,page in enumerate(pages):
   v=tx[page];alpha=tx.get(page+'_A')
   assert v.m_TextureFormat in (4,34,47,48,49,50,51,52,53),v.m_TextureFormat
   if v.m_TextureFormat==34:assert alpha and alpha.m_TextureFormat==34 and alpha.m_Width==v.m_Width
   blob=struct.pack('<III',v.m_Width,v.m_Height,v.m_TextureFormat)+v.get_image_data()
   if alpha and v.m_TextureFormat==4:
    from PIL import ImageOps
    raw=bytearray(blob)
    raw[15::4]=ImageOps.flip(alpha.image).getchannel(0).resize((v.m_Width,v.m_Height)).tobytes()
    blob=raw
   elif alpha:blob+=alpha.get_image_data()
   (out/f'{i}-{j}.tex').write_bytes(blob)
  (out/f'{i}.json').write_text(json.dumps(dict(skeleton=sk,atlas=atlas,pages=pages),separators=(',',':')),'utf8')
  th=d/f'ui_class_select_thumbnail_{i}.unity3d'
  if not th.exists():th=d/f'ui_class_{i.zfill(2)}_base.unity3d'
  if th.exists():
   im=next(o.read().image for o in UnityPy.load(str(th)).objects if o.type.name=='Texture2D');im.thumbnail((144,144));im.save(out/f'{i}.png')
  assert (out/f'{i}.png').is_file()
  catalog.append(dict(id=int(i),name=a['name'],job=int(a['job']),resolution=min(t[1] for t in a['textures']),classic=True))
 except Exception as e:print(i,repr(e))
catalog=list({x['id']:x for x in catalog}.values())
(out/'catalog.json').write_text(json.dumps(catalog,ensure_ascii=False),'utf8')
print(len(catalog))
