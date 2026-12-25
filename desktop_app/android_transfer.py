"""Portable recipes for Android. Never copy PC Unity bundles to the device."""
import hashlib, json, re, subprocess, sys, tempfile, uuid
from pathlib import Path

PACKAGE='com.atelier.android'
ACTION=PACKAGE+'.USB_IMPORT'
ROOT='/sdcard/Android/data/'+PACKAGE+'/files/'

def usb_request(request, timeout):
    from rust_service import _exe
    result=subprocess.run([str(_exe),'--usb',str(Path(sys.executable).parent)],
        input=json.dumps(request).encode('utf8'),capture_output=True,check=True,
        timeout=timeout+5,creationflags=subprocess.CREATE_NO_WINDOW)
    response=json.loads(result.stdout)
    if isinstance(response,dict) and 'error' in response:raise ValueError(response['error'])
    return response

def adb(*args, timeout=25):
    return usb_request(dict(action='run',args=args,timeout=timeout),timeout)

def devices():
    return usb_request(dict(action='devices'),25)

def device(serial):
    if not any(d['serial']==serial and d['state']=='device' for d in devices()):
        raise ValueError('请连接 USB 数据线，启用 USB 调试，并在安卓设备上允许调试。')
    def run(*args,**kw):return adb('-s',serial,*args,**kw)
    result=run('shell','cmd','package','resolve-activity','--brief','-a',ACTION,'-p',PACKAGE)
    if PACKAGE+'/' not in result:raise ValueError('请先在设备上安装支持 USB 导入的新版影之工坊。')
    return run

def build(w, keys, path, progress):
    from rust_service import commit
    if not isinstance(keys,list) or not keys or not all(isinstance(k,str) for k in keys):
        raise ValueError('请选择模组')
    progress(5,'正在转换安卓模组')
    result=json.loads(commit(w,'android-export',dict(path=str(path),keys=keys)))
    progress(75,'安卓模组转换完成')
    return result

def send(w,serial,keys,progress):
    run=device(serial)
    token=uuid.uuid4().hex
    filename=ROOT+'usb-'+token+'.zip'
    with tempfile.TemporaryDirectory(dir=w.DATA) as tmp:
        package=Path(tmp)/'android.zip'
        with w.lock:warnings=build(w,keys,package,progress)
        with package.open('rb') as f:digest=hashlib.file_digest(f,'sha256').hexdigest()
        progress(80,'正在通过 USB 传输')
        run('shell','mkdir','-p',ROOT)
        run('push',str(package),filename,timeout=600)
        result=run('shell','am','start','-f','0x34000000','-n',PACKAGE+'/.MainActivity','-a',ACTION,'--es','token',token,'--es','digest',digest)
        if 'Error:' in result:raise ValueError(result[-300:])
        return dict(token=token,warnings=warnings)

def status(serial,token):
    if not re.fullmatch('[0-9a-f]{32}',token) or not re.fullmatch('[a-zA-Z0-9_-]+',serial):raise ValueError('无效传输编号')
    msg=adb('-s',serial,'shell','cat',ROOT+'usb-'+token+'.txt',timeout=8).strip()
    return msg[:500]
