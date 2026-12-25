"""Session QR transfer. A random key authenticates each bounded AES-GCM record."""
import socket, threading, tempfile, ipaddress, json, zipfile, re
from pathlib import Path
import subprocess
from rust_service import _exe
import android_transfer as usb

def addresses():
    try:candidates=socket.gethostbyname_ex(socket.gethostname())[2]
    except OSError:candidates=[]
    try:
        with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as s:
            s.connect(('192.0.2.1',9));candidates.insert(0,s.getsockname()[0])
    except OSError:pass
    # Android Inet4Address.isSiteLocalAddress accepts only these three ranges.
    nets=[ipaddress.ip_network(n) for n in ('192.168.0.0/16','10.0.0.0/8','172.16.0.0/12')]
    return list(dict.fromkeys(x for x in candidates if any(ipaddress.ip_address(x) in n for n in nets)))

def inbox(w):
    p=w.DATA/'待导入';p.mkdir(exist_ok=True);return p

def summary(path):
    with zipfile.ZipFile(path) as z:
        if z.getinfo('atelier-pc.json').file_size>4194304:raise ValueError('清单过大')
        m=json.loads(z.read('atelier-pc.json'))
        if m['schema']!=1 or not 1<=m['count']<=10000:raise ValueError('模组格式错误')
        return dict(id=path.stem,count=m['count'],size=path.stat().st_size,labels=m['labels'][:50],warnings=m['warnings'][:50])

def presentation(w,path):
    from rust_service import request
    result=request(w,'inbox-list-item',id=path.stem)
    if result is None:raise ValueError('无法读取待导入模组')
    return json.loads(result)

def preview(w,token,i):
    from rust_service import request
    result=request(w,'inbox-preview',id=token,item=i)
    if result is None:raise ValueError('无法读取待导入预览')
    return result

class Link:
    """Desktop bridge for the Rust transport. Package building still uses the existing converter."""

    def __init__(self,w,keys,ip,progress,serial=''):
        self.w=w
        self.lock=threading.RLock()
        self.temp=tempfile.TemporaryDirectory(dir=w.DATA)
        self.outgoing=Path(self.temp.name)/'outgoing.zip'
        self.stop=threading.Event()
        self.mode='get' if keys else 'put'
        self.reverse=None
        self.process=None
        self.warnings=[]
        self.last=dict(connected=False,done=False,message='等待扫码',completed=0)
        try:
            if keys:
                with w.lock:self.warnings=usb.build(w,keys,Path(self.temp.name)/'transfer.zip',progress)
            if serial:ip='127.0.0.1'
            elif ip not in addresses():raise ValueError('请选择已连接的局域网地址')
            self.process=subprocess.Popen([str(_exe),'--link',self.temp.name,str(inbox(w))],
                stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,
                creationflags=subprocess.CREATE_NO_WINDOW)
            port=self.request(ip=ip,mode=self.mode,usb=bool(serial))['port']
            if serial:
                run=usb.device(serial)
                local=run('reverse','tcp:0','tcp:'+str(port)).strip()
                if not local.isdigit():raise ValueError('无法建立 USB 连接')
                self.reverse=(run,'tcp:'+local)
                port=int(local)
            info=self.request(action='info',port=port)
            self.qr=info['qr']
            if serial:
                run('shell','am','start','-f','0x34000000','-n',usb.PACKAGE+'/.MainActivity',
                    '-a',usb.ACTION,'--es','link',info['code'].replace('|','_'))
        except BaseException:
            self.close()
            raise
        threading.Thread(target=self.monitor,daemon=True).start()

    def request(self,**request):
        with self.lock:
            if not self.process:raise ValueError('连接已关闭，请重新扫码')
            try:
                self.process.stdin.write(json.dumps(request).encode()+bytes([10]))
                self.process.stdin.flush()
                result=json.loads(self.process.stdout.readline())
            except (OSError,ValueError):
                raise ValueError('无法连接传输服务') from None
            if 'error' in result:raise ValueError(result['error'])
            return result

    def status(self):
        with self.lock:
            if self.process is not None:
                self.last=self.request(action='status')
            return self.last

    def decide(self,token,accept):
        return self.request(action='decide',token=token,accept=bool(accept))

    def queue(self,keys):
        if self.mode!='put' or not self.status()['connected'] or self.outgoing.exists():
            raise ValueError('请检查连接或等待安卓接收')
        with tempfile.TemporaryDirectory(dir=self.w.DATA) as temp:
            path=Path(temp)/'ready.zip'
            with self.w.lock:warnings=usb.build(self.w,keys,path,lambda *a:None)
            with self.lock:
                if self.status()['done'] or self.stop.is_set():
                    raise ValueError('连接已关闭，请重新扫码')
                path.replace(self.outgoing)
        return dict(warnings=warnings)

    def monitor(self):
        try:
            while not self.stop.wait(.5):
                if self.status()['done']:break
        except (ValueError,OSError) as error:
            self.last=dict(connected=False,done=True,message=str(error),completed=self.last.get('completed',0))
        finally:
            self.close()

    def close(self):
        with self.lock:
            self.stop.set()
            process,self.process=self.process,None
            if process:
                process.stdin.close()
                try:process.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                process.stdout.close()
            if self.reverse:
                try:self.reverse[0]('reverse','--remove',self.reverse[1])
                except (ValueError,OSError):pass
                self.reverse=None
            self.temp.cleanup()
            self.last=dict(self.last,connected=False,done=True)

def handle(w,token,action,chosen):
    from rust_service import commit
    if not re.fullmatch('[a-f0-9]{32}',token):raise ValueError('无效文件编号')
    if action=='delete':
        (inbox(w)/(token+'.zip')).unlink()
        return
    if action!='apply' or not w.P:raise ValueError('请先读取当前区服游戏')
    with w.lock:
        commit(w,'inbox-apply',dict(id=token,keys=chosen))
        w.refresh_card_names(w.assets[w.MASTER][0].read_bytes())
        w.card_resource_changed.cache_clear()
        w.material_png.cache_clear()
        import home_background
        with home_background._CACHE_LOCK:home_background._PREVIEWS.clear()
