"""Make a home prefab self-contained, rebinding every local Unity object reference."""
import copy


def pointers(value):
    if isinstance(value, dict):
        if set(value) == {'m_FileID', 'm_PathID'}:
            yield value
        else:
            for item in value.values():
                yield from pointers(item)
    elif isinstance(value, (tuple, list)):
        for item in value:
            yield from pointers(item)


def flatten(env):
    files=[file for file in env.file.files.values() if hasattr(file,'objects')]
    if len(files)==1:
        return env
    root=files[0]
    names={file.name.lower():file for file in files}
    id_map={};used=set(root.objects)
    for file in files:
        for oid,obj in file.objects.items():
            if file is not root and obj.type.name=='AssetBundle':continue
            target=oid
            while target in used and file is not root:
                target=(target+1) if target<2**63-1 else 1
            id_map[(file.name,oid)]=target;used.add(target)
    externals=[];external_map={}
    def pointer(file,fid,pid):
        if not pid:return 0,0
        if not fid:
            linked=file
        else:
            entry=file.externals[fid-1]
            linked=names.get(entry.path.rsplit('/',1)[-1].lower())
            if linked is None:
                key=entry.path.lower()
                if key not in external_map:
                    externals.append(copy.copy(entry));external_map[key]=len(externals)
                return external_map[key],pid
        if (linked.name,pid) not in id_map:
            raise ValueError('主界面依赖缺少对象：'+linked.name+':'+str(pid))
        return 0,id_map[(linked.name,pid)]
    types=[];scripts=[];objects={};ref_types=[]
    for file in files:
        type_offset=len(types);script_offset=len(scripts)
        if file.header.version!=root.header.version or file.version!=root.version:
            raise ValueError('主界面的依赖资源 Unity 版本不一致')
        for script in file.script_types:
            item=copy.copy(script)
            fid,pid=pointer(file,item.local_serialized_file_index,item.local_identifier_in_file)
            item.local_serialized_file_index=fid;item.local_identifier_in_file=pid;scripts.append(item)
        for typ in file.types:
            item=copy.copy(typ)
            if item.script_type_index>=0:item.script_type_index+=script_offset
            if item.type_dependencies is not None:
                item.type_dependencies=tuple(i+type_offset for i in item.type_dependencies)
            types.append(item)
        for typ in file.ref_types or []:
            item=copy.copy(typ)
            if item.script_type_index>=0:item.script_type_index+=script_offset
            ref_types.append(item)
        for oid,obj in file.objects.items():
            if (file.name,oid) not in id_map:continue
            tree=obj.read_typetree()
            for p in pointers(tree):
                p['m_FileID'],p['m_PathID']=pointer(file,p['m_FileID'],p['m_PathID'])
            item=copy.copy(obj);item.path_id=id_map[(file.name,oid)]
            item.type_id=obj.type_id+type_offset;item.serialized_type=types[item.type_id]
            # Serialize with the originating type tree, then attach to the root file.
            item.save_typetree(tree);item.assets_file=root
            objects[item.path_id]=item
    root.objects=objects;root.types=types;root.script_types=scripts
    root.externals=externals;root.ref_types=ref_types
    env.file.files={name:file for name,file in env.file.files.items()
                    if file is root or not hasattr(file,'objects')}
    # Reload so subsequent reads observe the rewritten PPtrs, rather than old readers.
    import UnityPy
    return UnityPy.load(env.file.save(packer='lz4'))


def validate_references(env, shader_env):
    files={name.lower():file for name,file in env.file.files.items() if hasattr(file,'objects')}
    files.update({name.lower():file for name,file in shader_env.file.files.items() if hasattr(file,'objects')})
    checked=0
    for obj in env.objects:
        for p in pointers(obj.read_typetree()):
            if not p['m_PathID']:continue
            file=obj.assets_file
            if p['m_FileID']:
                entry=file.externals[p['m_FileID']-1]
                if entry.path.lower() in ('library/unity default resources','resources/unity_builtin_extra'):continue
                file=files.get(entry.path.rsplit('/',1)[-1].lower())
            if file is None or p['m_PathID'] not in file.objects:
                raise ValueError('主界面对象引用失效：'+obj.type.name+':'+str(obj.path_id))
            checked+=1
    return checked
