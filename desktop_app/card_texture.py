"""Keep native donor blocks where possible; encode edited card faces as BC7."""
import copy
import math
from PIL import Image


def set_image(texture, image, donor=None):
    if donor is not None and image.size==(donor.m_Width,donor.m_Height) and image.tobytes()==donor.image.convert('RGBA').tobytes():
        texture.image_data=donor.get_image_data()
        for attr in ('m_TextureFormat','m_MipCount','m_MipMap','m_CompleteImageSize','m_ColorSpace','m_PlatformBlob'):
            if hasattr(texture,attr):setattr(texture,attr,copy.deepcopy(getattr(donor,attr)))
        if texture.m_StreamData:
            texture.m_StreamData.path='';texture.m_StreamData.size=texture.m_StreamData.offset=0
        return 'native-copy'
    from UnityPy.export.Texture2DConverter import image_to_texture2d
    from UnityPy.enums import TextureFormat
    mip_count=int(math.log2(max(image.size)))+1 if (texture.m_MipCount or 1)>1 else 1
    images=[image]
    for _ in range(1,mip_count):
        width,height=images[-1].size
        images.append(images[-1].resize((max(1,width//2),max(1,height//2)),Image.Resampling.LANCZOS))
    texture.image_data=b''.join(image_to_texture2d(level,TextureFormat.BC7)[0] for level in images)
    texture.m_TextureFormat=TextureFormat.BC7
    texture.m_CompleteImageSize=len(texture.image_data)
    texture.m_MipCount=mip_count
    if texture.m_MipMap is not None:texture.m_MipMap=mip_count>1
    if texture.m_StreamData:
        texture.m_StreamData.path='';texture.m_StreamData.size=texture.m_StreamData.offset=0
    return 'BC7'
