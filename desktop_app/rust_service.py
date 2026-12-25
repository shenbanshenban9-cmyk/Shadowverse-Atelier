"""Transport to the Rust resource service. Only internally constructed requests are accepted."""
from pathlib import Path
import atexit,json,os,subprocess,sys,threading

_lock=threading.RLock()
_proc=None
_identity=None
_root=Path(__file__).resolve().parent
_exe=_root/'atelier-web.exe' if getattr(sys,'frozen',False) else Path(os.environ.get('CARGO_TARGET_DIR',_root.parent/'target'))/'release'/'atelier-web.exe'

def stop():
    global _proc,_identity
    with _lock:
        child,_proc,_identity=_proc,None,None
        if child is not None:
            child.stdin.close()
            try:child.wait(timeout=2)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            child.stdout.close()

atexit.register(stop)

def request(w,op,**kw):
    global _proc,_identity
    if w.P is None:
        if 'params' in kw:raise ValueError('请先读取游戏')
        return None
    with _lock:
        try:
            stat=w.assets[w.MASTER][0].stat()
            identity=(w.SERVER,w.P,id(w.assets),stat.st_size,stat.st_mtime_ns)
            if 'params' in kw or _identity!=identity or _proc is None or _proc.poll() is not None:
                stop()
                _proc=subprocess.Popen([str(_exe),str(w.BASE_DATA),str(_root/'candidate.bin'),str(w.P)],
                    stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,creationflags=subprocess.CREATE_NO_WINDOW)
                _identity=identity
            payload=json.dumps(dict(op=op,**kw),ensure_ascii=False).encode()+b'\n'
            if len(payload)>128*1024*1024:raise ValueError('请求过大')
            _proc.stdin.write(payload)
            _proc.stdin.flush()
            status,size=map(int,_proc.stdout.readline(64).split())
            if not 0<=size<=384*1024*1024:raise ValueError('响应长度错误')
            data=_proc.stdout.read(size)
            if len(data)!=size:raise EOFError('资源服务已退出')
            if status:raise RuntimeError(data.decode('utf8','replace'))
            return data
        except (OSError,ValueError,EOFError,RuntimeError) as exc:
            if not isinstance(exc,RuntimeError):stop()
            if 'params' in kw or os.environ.get('ATELIER_STRICT_RUST')=='1':raise
            from error_report import record
            record(w.DATA,str(exc),'WARN','native','W_NATIVE_READ',dict(op=op))
            return None

def route(w,op,q):
    if w.P is None:return None
    data={}
    if op in ('alignment','field','field-default','variant-field','art','card-hover-image','card-frame','variant-voice','slots','foil-check','voice-original','listen','variant-audio'):
        index=int(q['i'][0])
        if not 0<=index<len(w.cards):raise ValueError('卡牌编号无效')
        data['i']=index
        if op=='card-hover-image':data.update(art=q['art'][0],large=q.get('large')==['1'])
        if op=='card-frame':data['style']=q['style'][0]
        if op in ('field','field-default','variant-field'):data['variant']=int(q.get('variant',['0'])[0])
        if op=='foil-check':data.update(art=q['art'][0],action=q['action'][0])
        if op in ('alignment','voice-original','listen'):data['slot']=int(q['s'][0])
        if op=='variant-audio':data['slot']=int(q['slot'][0])
        if op in ('variant-voice','variant-audio'):data['group']=int(q['group'][0])
    elif op=='home-cover':data['id']=int(q['id'][0])
    elif op=='fieldpic':data['file']=q['file'][0]
    elif op in ('stage-cover','stage-image','stage-layers','stage-recipe'):
        data['stage']=int(q['stage'][0])
        if op in ('stage-image','stage-recipe'):data['layer']=int(q['layer'][0])
        if op=='stage-layers':data['detail']=q.get('detail')==['1']
    elif op=='mod-list' and 'key' in q:data['key']=q['key'][0]
    elif op not in ('stages','home-list','modified-cards','mod-list'):return None
    raw=request(w,op,**data)
    if raw is None:return None
    if op=='listen':return raw,'audio/wav'
    if op in ('voice-original','variant-audio'):return raw,'application/octet-stream'
    return raw,'image/png' if op in ('stage-cover','stage-image','card-frame','art','card-hover-image','home-cover','fieldpic') else 'application/json'


def commit(w, op, params):
    args=dict(params=params,server=w.SERVER,backup=w.settings()['path'])
    for key in ('target','donor','stage','layer','i'):
        if key in params and params[key] is not None:params[key]=int(params[key])
    if op in ('apply','card-rename'):
        args['id']=w.cards[params['i']]['id']
    try:
        return request(w,op,**args)
    finally:
        stop()


def save_paths(w, value, game_path, server):
    request=dict(path=value,gamePath=game_path,server=server,openGame=str(w.P) if w.P else None)
    result=subprocess.run([str(_exe),'--settings',str(w.BASE_DATA)],
        input=json.dumps(request).encode('utf8'),capture_output=True,
        creationflags=subprocess.CREATE_NO_WINDOW,check=True)
    data=json.loads(result.stdout)
    if 'error' in data:raise ValueError(data['error'])
    return data['path']
