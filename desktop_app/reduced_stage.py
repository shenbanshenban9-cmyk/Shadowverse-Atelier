"""Build the static backdrop of the reduced field scene in camera coordinates."""
import copy,io,math
from functools import lru_cache
import numpy as np
import cv2
from PIL import Image

@lru_cache(maxsize=1)
def sky_shader():
    import workshop as w
    for obj in w.load_bundle('shader').objects:
        if obj.type.name=='Shader' and obj.read().m_ParsedForm.m_Name=='Skybox/Cubemap':
            return obj.assets_file.name,obj.path_id
    raise ValueError('缺少场地天空盒着色器')

def camera_basis(stage):
    if stage==101:
        return np.array([[1.,0.,0.],[0.,0.,-1.],[0.,1.,0.]])
    import workshop as w
    name=f'Work/FieldTest/BattleViewCameraSetting/BattleView_BGb{stage:05}'
    fallback=name not in w.assets
    env=w.load_original_bundle('Scenes/Battle' if fallback else name)
    setting=None
    if fallback:
        # Retail global manifests omit the editor's FieldTest prefabs. Recreate
        # the same camera from the battle scene and this field's own settings.
        scene=w.load_original_bundle(f'Scenes/BGb{stage:05}_Reduction')
        for obj in scene.objects:
            if obj.type.name=='MonoBehaviour':
                tree=obj.read_typetree()
                if '_cameraRotation' in tree:
                    setting=tree['_cameraRotation'];break
        if setting is None:raise ValueError('场地缺少对局相机参数')
    tr=next(o.read() for o in env.objects if o.type.name=='Transform' and o.read().m_GameObject.read().m_Name=='BattleFieldCamera')
    result=np.eye(3)
    while tr:
        q=tr.m_LocalRotation
        x,y,z,v=q.x,q.y,q.z,q.w
        rot=np.array([[1-2*(y*y+z*z),2*(x*y-z*v),2*(x*z+y*v)],
                      [2*(x*y+z*v),1-2*(x*x+z*z),2*(y*z-x*v)],
                      [2*(x*z-y*v),2*(y*z+x*v),1-2*(x*x+y*y)]])
        if setting is not None and tr.m_GameObject.read().m_Name=='CameraRoot':
            a,b,c=(math.radians(setting[axis]) for axis in ('x','y','z'))
            rx=np.array([[1,0,0],[0,math.cos(a),-math.sin(a)],[0,math.sin(a),math.cos(a)]])
            ry=np.array([[math.cos(b),0,math.sin(b)],[0,1,0],[-math.sin(b),0,math.cos(b)]])
            rz=np.array([[math.cos(c),-math.sin(c),0],[math.sin(c),math.cos(c),0],[0,0,1]])
            rot=ry@rx@rz
        result=rot@result
        tr=tr.m_Father.read() if tr.m_Father.m_PathID else None
    return result

def installed_view(stage,width=1280):
    """Reverse project the installed skybox when an old mod has no crop recipe."""
    import workshop as w
    from UnityPy.export.Texture2DConverter import parse_image_data
    scene=w.load_bundle(f'Scenes/BGb{stage:05}_Reduction')
    cube=next((c for c in (o.read() for o in scene.objects if o.type.name=='Cubemap') if c.m_Name=='CraftStageBackdrop'),None)
    if cube is None:return None
    size=cube.m_Width
    height=width*9//16
    a,b=np.meshgrid((np.arange(width,dtype='f')+.5-width/2)*2/height,(height/2-.5-np.arange(height,dtype='f'))*2/height)
    rays=np.stack([a,b,np.full_like(a,math.sqrt(3))],axis=-1)@camera_basis(stage).T.astype('f')
    major=np.argmax(abs(rays),axis=-1)
    rays/=np.max(abs(rays),axis=-1,keepdims=True)
    x,y,z=rays.transpose(2,0,1)
    out=np.empty((height,width,3),np.uint8)
    chunk=len(cube.image_data)//6
    for i,(u,v) in enumerate([(-z,-y),(z,-y),(x,z),(x,-z),(x,-y),(-x,-y)]):
        mask=(major==i//2)&((rays[:,:,i//2]<0)==bool(i%2))
        if not mask.any():continue
        face=parse_image_data(cube.image_data[i*chunk:(i+1)*chunk],size,size,cube.m_TextureFormat,(2022,3,62,1),5,flip=False)
        out[mask]=cv2.remap(np.asarray(face.convert('RGB')),(u+1)*(size/2)-.5,(v+1)*(size/2)-.5,cv2.INTER_LINEAR,borderMode=cv2.BORDER_REPLICATE)[mask]
    buf=io.BytesIO();Image.fromarray(out).save(buf,'PNG');return buf.getvalue()

def project_faces(raw,stage,size=1024,compatibility=False):
    rgb=np.asarray(Image.open(io.BytesIO(raw)).convert('RGB').convert('RGBA'))
    h,w=rgb.shape[:2];basis=camera_basis(stage)
    axis=(np.arange(size,dtype=np.float32)+.5)*2/size-1
    import etcpak
    parts=[]
    for face in range(6):
        pixels=np.empty((size,size,4),dtype=np.uint8)
        for row in range(0,size,128):
            u,v=np.meshgrid(axis,axis[row:row+128]);one=np.ones_like(u)
            xyz=[(one,-v,-u),(-one,-v,u),(u,one,v),(u,-one,-v),(u,-v,one),(-u,-v,-one)][face]
            directions=np.stack(xyz,axis=-1)@basis.astype(np.float32)
            depth=np.maximum(directions[:,:,2],.0001)*math.tan(math.radians(60)/2)
            mx=np.clip((.5+directions[:,:,0]/(2*depth*w/h))*w,0,w-1).astype('float32')
            my=np.clip((.5-directions[:,:,1]/(2*depth))*h,0,h-1).astype('float32')
            pixels[row:row+128]=cv2.remap(rgb,mx,my,cv2.INTER_CUBIC,borderMode=cv2.BORDER_REPLICATE)
        data=pixels.tobytes() if compatibility else etcpak.compress_bc1(pixels.tobytes(),size,size)
        from UnityPy.export.Texture2DConverter import parse_image_data
        decoded=parse_image_data(data,size,size,4 if compatibility else 10,(2022,3,62,1),5,flip=False)
        if decoded.size!=(size,size):raise ValueError('天空盒纹理解码尺寸不一致')
        if compatibility and not np.array_equal(np.asarray(decoded.convert('RGBA')),pixels):
            raise ValueError('兼容模式纹理校验失败')
        parts.append(data)
    return b''.join(parts)

def neutralize_post_processing(env,post_exposure=0.0):
    pe=float(post_exposure)
    disable_only=('LiftGammaGain','WhiteBalance','ColorLookup','SplitToning','ShadowsMidtonesHighlights','ChannelMixer','ChromaticAberration')
    for o in env.objects:
        if o.type.name!='MonoBehaviour':continue
        r=o.read()
        scr=r.m_Script.read().m_Name if getattr(r,'m_Script',None) and r.m_Script.m_PathID else ''
        if scr not in ('Bloom','Tonemapping','ColorAdjustments','Vignette','BattleExposureController',*disable_only):
            continue
        tree=o.read_typetree()
        if scr in disable_only:
            if 'active' in tree:tree['active']=0
        elif scr=='Bloom':
            if 'threshold' in tree:
                tree['threshold']['m_OverrideState']=1
                tree['threshold']['m_Value']=max(float(tree['threshold'].get('m_Value',1.15)),1.15)
        elif scr=='Tonemapping':
            if 'mode' in tree:
                tree['mode']['m_OverrideState']=1
                tree['mode']['m_Value']=0
        elif scr=='ColorAdjustments':
            if 'active' in tree:tree['active']=1
            if 'm_Enabled' in tree:tree['m_Enabled']=1
            if 'postExposure' in tree:
                tree['postExposure']['m_OverrideState']=1
                tree['postExposure']['m_Value']=pe
            for key in ('contrast','saturation'):
                if key in tree:
                    tree[key]['m_OverrideState']=1
                    tree[key]['m_Value']=0.0
            if 'colorFilter' in tree:
                tree['colorFilter']['m_OverrideState']=0
        elif scr=='Vignette':
            if 'intensity' in tree:
                tree['intensity']['m_OverrideState']=1
                tree['intensity']['m_Value']=0.0
        elif scr=='BattleExposureController':
            if '_activeExposureValue' in tree:tree['_activeExposureValue']=pe
            if '_deactiveExposureValue' in tree:tree['_deactiveExposureValue']=0.0
        o.save_typetree(tree)

def rebuild(n,b,raw,post_exposure=0.0,neutral_post=False,compatibility=False,compatibility_size=1024):
    import workshop as w
    import re
    stage=int(re.search(r'BGb(\d+)',n)[1]);key=w.assets[n][1]
    if type(compatibility) is not bool:raise ValueError('无效兼容模式')
    if compatibility_size not in (1024,2048):raise ValueError('兼容模式分辨率须为 1024 或 2048')

    crypt=lambda v:w.wbtool.decrypt_bytes(v,w.KEY,key)
    env=w.UnityPy.load(crypt(b))
    rs_obj=next(o for o in env.objects if o.type.name=='RenderSettings')
    settings=rs_obj.read()
    ptr=settings.m_SkyboxMaterial
    rs_af=settings.object_reader.assets_file
    src=next((o for o in env.objects if o.type.name=='Material' and o.path_id==ptr.m_PathID and (not ptr.m_FileID or o.assets_file.name.lower()==rs_af.externals[ptr.m_FileID-1].path.split('/')[-1].lower())),None)
    if src is None:
        af=next((f for f in env.file.files.values() if hasattr(f,'objects') and any(o.type.name=='Material' for o in f.objects.values()) and any(o.type.name=='Cubemap' for o in f.objects.values())),None)
        if af is None:raise ValueError('此场地缺少可用的天空盒材质或贴图容器')
        mat_file_id=0 if af is rs_af else next((i for i,e in enumerate(rs_af.externals,1) if e.path.split('/')[-1].lower()==af.name.lower()),None)
        if mat_file_id is None:raise ValueError('无法将天空盒材质绑定到此场地')
        mats=[o for o in af.objects.values() if o.type.name=='Material']
        src=next((o for o in mats if o.read().m_Name=='CraftStageSkyboxMat'),None)
        if src is None:
            src=copy.copy(mats[0]);src.path_id=max(af.objects)+1;af.objects[src.path_id]=src
        rs_tree=rs_obj.read_typetree()
        rs_tree['m_SkyboxMaterial']={'m_FileID':mat_file_id,'m_PathID':src.path_id}
        rs_obj.save_typetree(rs_tree)
    mat=src.read();af=src.assets_file
    cubes=[o for o in af.objects.values() if o.type.name=='Cubemap']
    cube=next((o for o in cubes if o.read().m_Name=='CraftStageBackdrop'),None)
    if cube is None:
        cube=copy.copy(cubes[0]);cube.path_id=max(af.objects)+1;af.objects[cube.path_id]=cube
    tex=cube.read();tex.m_Name='CraftStageBackdrop';size=compatibility_size if compatibility else (4096 if Image.open(io.BytesIO(raw)).width>1600 else 2048);tex.m_Width=tex.m_Height=size
    tex.m_ColorSpace=1;tex.m_TextureFormat=4 if compatibility else 10;tex.m_MipCount=1;tex.m_ImageCount=6
    face_bytes=size*size*4 if compatibility else size*size//2
    tex.image_data=project_faces(raw,stage,size,compatibility);tex.m_CompleteImageSize=face_bytes
    tex.m_IsReadable=False
    for field,value in (('m_FilterMode',1),('m_Aniso',1),('m_MipBias',0.),('m_WrapMode',1),('m_WrapU',1),('m_WrapV',1),('m_WrapW',1)):
        if getattr(tex.m_TextureSettings,field,None) is not None:setattr(tex.m_TextureSettings,field,value)
    tex.m_StreamData.path='';tex.m_StreamData.size=tex.m_StreamData.offset=0;tex.save()
    cab,shader=sky_shader();idx=next(i for i,x in enumerate(af.externals,1) if x.path.split('/')[-1].lower()==cab.lower())
    tree=src.read_typetree();tree['m_Name']='CraftStageSkyboxMat' if ptr.m_PathID==0 else tree.get('m_Name','');tree['m_Shader']={'m_FileID':idx,'m_PathID':shader}
    props=tree['m_SavedProperties'];props['m_TexEnvs']=[('_Tex',{'m_Texture':{'m_FileID':0,'m_PathID':cube.path_id},'m_Scale':{'x':1.,'y':1.},'m_Offset':{'x':0.,'y':0.}})]
    props['m_Floats']=[('_Exposure',1.),('_Rotation',0.)];props['m_Colors']=[('_Tint',dict(r=.5,g=.5,b=.5,a=1.))]
    for field in ('m_ShaderKeywords','m_ValidKeywords','m_InvalidKeywords','disabledShaderPasses','m_DisabledShaderPasses','stringTagMap'):
        if field in tree:tree[field]=type(tree[field])()
    if 'm_CustomRenderQueue' in tree:tree['m_CustomRenderQueue']=-1
    if 'm_EnableInstancingVariants' in tree:tree['m_EnableInstancingVariants']=False
    src.save_typetree(tree)
    for o in env.objects:
        if o.type.name in ('MeshRenderer','SkinnedMeshRenderer','ParticleSystemRenderer','TrailRenderer','LineRenderer','Terrain','BillboardRenderer'):
            r=o.read()
            if r.m_Enabled:r.m_Enabled=False;r.save()
    if neutral_post or stage in (4,5,101,108):
        neutralize_post_processing(env,post_exposure)
    out=env.file.save(packer='lz4');check=w.UnityPy.load(out)
    assert any(o.type.name=='Cubemap' and o.read().m_Name=='CraftStageBackdrop' and len(o.read().image_data)==6*face_bytes and o.read().m_TextureFormat==(4 if compatibility else 10) for o in check.objects)
    from error_report import record
    record(w.DATA,'背景纹理生成校验通过','INFO','background','I_BACKDROP',
           dict(stage=stage,compatibility=compatibility,size=size,format='RGBA32' if compatibility else 'BC1',faces=6,face_bytes=face_bytes,shader='Skybox/Cubemap'))
    return crypt(out)
