"""Read ProjectPrefs from UnityFS without expanding the whole player bundle."""
import bisect
import io

from UnityPy.streams import EndianBinaryReader
from UnityPy.helpers.CompressionHelper import DECOMPRESSION_MAP

LIMIT=64*1024*1024


class Bundle:
    def __init__(self,path):
        self.file=open(path,'rb');self.cached=None;self.cache=b'';self.blocks_read=0
        try:
            reader=EndianBinaryReader(self.file)
            if reader.read_string_to_null(20)!='UnityFS':raise ValueError('国际服配置资源不是 UnityFS')
            version=reader.read_u_int();reader.read_string_to_null(100);reader.read_string_to_null(100)
            if version<7:raise ValueError('国际服配置 UnityFS 版本不受支持')
            declared=reader.read_long();compressed=reader.read_u_int();uncompressed=reader.read_u_int();flags=reader.read_u_int()
            if not 0<compressed<=LIMIT or not 0<uncompressed<=LIMIT or declared!=reader.Length:raise ValueError('国际服配置资源目录大小异常')
            if flags&0x1400:raise ValueError('国际服配置使用了不支持的额外加密')
            reader.align_stream(16);start=reader.Position
            reader.Position=reader.Length-compressed if flags&0x80 else start
            directory=self.unpack(reader.read_bytes(compressed),uncompressed,flags)
            self.data_start=start if flags&0x80 else start+compressed
            if flags&0x200:self.data_start=(self.data_start+15)&~15
            table=EndianBinaryReader(directory);table.read_bytes(16);count=table.read_int()
            if not 0<count<=len(directory)//10:raise ValueError('国际服配置资源分块目录异常')
            self.blocks=[];self.offsets=[];offset=0;physical=self.data_start
            for _ in range(count):
                usize=table.read_u_int();csize=table.read_u_int();mode=table.read_u_short()
                if not 0<usize<=LIMIT or not 0<csize<=LIMIT:raise ValueError('国际服配置资源分块过大或不完整')
                self.offsets.append(offset);self.blocks.append((physical,csize,usize,mode));physical+=csize;offset+=usize
            if physical>(reader.Length-compressed if flags&0x80 else reader.Length):raise ValueError('国际服配置资源分块越界')
            self.length=offset;count=table.read_int();self.nodes=[]
            if not 0<count<=len(directory)//20:raise ValueError('国际服配置资源文件目录异常')
            for _ in range(count):
                offset=table.read_long();size=table.read_long();mode=table.read_u_int();name=table.read_string_to_null(4096)
                if offset<0 or size<0 or offset+size>self.length:raise ValueError('国际服配置资源文件越界')
                self.nodes.append((offset,size,mode,name))
        except Exception:
            self.file.close();raise

    @staticmethod
    def unpack(raw,size,flags):
        mode=flags&0x3f
        if mode not in (0,1,2,3):raise ValueError('国际服配置压缩格式不受支持')
        result=DECOMPRESSION_MAP[mode](raw,size)
        if len(result)!=size:raise ValueError('国际服配置分块解压大小不一致')
        return result

    def read(self,offset,size):
        if size>LIMIT:raise ValueError('国际服配置单次读取过大，已停止以避免内存耗尽')
        output=bytearray()
        while size:
            index=bisect.bisect_right(self.offsets,offset)-1
            if self.cached!=index:
                physical,csize,usize,mode=self.blocks[index];self.file.seek(physical)
                self.cache=self.unpack(self.file.read(csize),usize,mode);self.cached=index;self.blocks_read+=1
            start=offset-self.offsets[index];count=min(size,len(self.cache)-start)
            output.extend(self.cache[start:start+count]);offset+=count;size-=count
        return bytes(output)

    def close(self):self.cache=b'';self.file.close()
    def __enter__(self):return self
    def __exit__(self,*args):self.close()


class View(io.RawIOBase):
    def __init__(self,bundle,offset,size):self.bundle=bundle;self.offset=offset;self.size=size;self.position=0
    def readable(self):return True
    def seekable(self):return True
    def tell(self):return self.position
    def seek(self,offset,whence=0):
        position=offset if whence==0 else self.position+offset if whence==1 else self.size+offset
        if position<0:raise ValueError('无效资源偏移')
        self.position=position;return position
    def read(self,size=-1):
        size=min(self.size-self.position,size) if size>=0 else self.size-self.position
        if size<=0:return b''
        result=self.bundle.read(self.offset+self.position,size);self.position+=len(result);return result


def project_prefs(path,metrics=None):
    import UnityPy
    with Bundle(path) as bundle:
        nodes=sorted(bundle.nodes,key=lambda n:(not n[3].endswith('globalgamemanagers.assets'),n[3]))
        for offset,size,flags,name in nodes:
            if not flags&4 or name.endswith(('.resS','.resource')):continue
            env=UnityPy.Environment();file=env.load_file(View(bundle,offset,size),name=name)
            for obj in file.objects.values():
                if obj.type.name!='MonoBehaviour' or obj.byte_size>8*1024*1024:continue
                raw=obj.get_raw_data()
                if len(raw)>=52 and raw[32:45]==b'_ProjectPrefs':
                    if metrics is not None:metrics.update(blocks_read=bundle.blocks_read,total_blocks=len(bundle.blocks),object_bytes=len(raw))
                    return raw
    raise ValueError('未找到国际服 ProjectPrefs，请检查游戏安装是否完整')
