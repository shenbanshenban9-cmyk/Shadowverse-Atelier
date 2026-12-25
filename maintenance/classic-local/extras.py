"""Offline companion library builder. Run from Game with extracted ACB and UnityFS files."""
import pathlib,json,csv,sys,shutil,io
sys.path.insert(0,'desktop_app/lib')
import UnityPy
d=pathlib.Path(sys.argv[1])
lib=pathlib.Path(sys.argv[2])
def read(n,t='TextAsset'):
    return next(o.read() for o in UnityPy.load(str(d/(n+'.unity3d'))).objects if o.type.name==t)
texts=json.loads(read('master_emotetext').m_Script)['emotetext']['Chs']
keys={1: 'hello', 2: 'thanks', 3: 'sorry', 4: 'good', 5: 'shock', 6: 'think', 8: 'excite', 15: 'lose1', 16: 'lose2', 17: 'extra1', 18: 'extra2', 19: 'extra3'}
for row in json.loads((lib/'catalog.json').read_text('utf8')):
    i=row['id']
    out=lib/'Extras'/str(i)
    out.mkdir(parents=True,exist_ok=True)
    try:
        for n,k in [(f'ui_class_{i}_base','portrait'),(f'ui_btn_deck_{i}','deck')]:
            read(n,'Texture2D').image.save(out/(k+'.png'),compress_level=1)
        lines={}
        for r in csv.DictReader(io.StringIO(read(f'master_emote_chara_{i}').m_Script)):
            eid=int(r['emotion_id'])
            if eid==8:
                row['exciteMotion']={'11':'extra_2','12':'extra_3'}[r['motion_id']]
                (out/'excite.txt').write_text(row['exciteMotion'],'ascii')
            if eid>27:continue
            a=d/('vo_'+r['voice_id']+'.acb')
            if a.is_file():shutil.copyfile(a,out/f'{eid}.acb')
            k=r['text_id']
            if k in texts and eid in keys:lines[keys[eid]]=texts[k]
        (out/'lines.json').write_text(json.dumps(lines,ensure_ascii=False),'utf8')
    except Exception as e:print(i,e)
