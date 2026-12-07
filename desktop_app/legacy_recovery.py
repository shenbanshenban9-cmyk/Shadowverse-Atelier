"""Recover old one-click variants only when their compressed pixels prove the donor."""
import io
from pathlib import Path


def recover(w, raw, owners, tx):
    from UnityPy.export.Texture2DConverter import image_to_texture2d
    from UnityPy.enums import TextureFormat
    cards={str(card['id']):card for card in w.cards}
    old_masters={};recovered=0
    for owner in sorted(owners):
        card=cards.get(owner)
        if card is None or card['typ']!=1:continue
        # An older official master is evidence of a reset, never a replay payload.
        old=None
        for root in w.backup_roots():
            for file in (Path(root)/owner).glob('*'):
                if not file.is_file():continue
                if file.name in old_masters:
                    old=old_masters[file.name];break
                with file.open('rb') as handle:head=handle.read(1)
                if head not in (b'\xde',b'\xdf'):continue
                try:
                    data=file.read_bytes();w.game_data.table(data,'CardResourceMaster')
                    old_masters[file.name]=data;old=data;break
                except (ValueError,KeyError,TypeError):continue
            if old is not None:break
        if old is None:continue
        try:
            current_fields=w.card_fields(raw,card)
            old_fields=w.card_fields(old,card)
        except (ValueError,KeyError,StopIteration):continue
        faces=w.variant_faces(card['art'],card['evo'])
        base=next(f for f in faces if f['variant']==0 and f['state']==0)
        name='Assets/_Wizard2Resources/Card/Textures/'+base['art']
        if name not in w.assets or not w.assets[name][0].is_file():continue
        file=w.assets[name][0];original=w.prior_backup(file)
        if original is None or original.read_bytes()==file.read_bytes():continue
        env=w.load_bundle(name);target=next(o.read() for o in env.objects if o.type.name=='Texture2D')
        if int(target.m_TextureFormat) not in (10,12,25):continue
        block_bytes=((target.m_Width+3)//4)*((target.m_Height+3)//4)*(8 if int(target.m_TextureFormat)==10 else 16)
        actual=target.get_image_data()[:block_bytes]
        matches=[]
        for face in faces:
            if not face['variant'] or face['state']:continue
            donor_name='Assets/_Wizard2Resources/Card/Textures/'+face['art']
            if donor_name not in w.assets or not w.assets[donor_name][0].is_file():continue
            source=next(o.read() for o in w.load_original_bundle(donor_name).objects if o.type.name=='Texture2D')
            if (source.m_Width,source.m_Height)!=(target.m_Width,target.m_Height):continue
            image=source.image.convert('RGBA')
            native=int(source.m_TextureFormat)==int(target.m_TextureFormat) and source.get_image_data()[:block_bytes]==actual
            encoded=native or image_to_texture2d(image,TextureFormat(int(target.m_TextureFormat)))[0][:block_bytes]==actual
            if encoded:matches.append(face)
        if len(matches)!=1:continue
        group=matches[0]['variant']
        desired_fields=w.card_fields(raw,card,group)
        if current_fields not in (old_fields,desired_fields):continue
        verified=True
        for face in faces:
            if face['variant']!=group or face['state']==0:continue
            dst_face=next((f for f in faces if f['variant']==0 and f['state']==face['state']),None)
            if dst_face is None:continue
            dst='Assets/_Wizard2Resources/Card/Textures/'+dst_face['art'];src='Assets/_Wizard2Resources/Card/Textures/'+face['art']
            if any(n not in w.assets or not w.assets[n][0].is_file() for n in (dst,src)):
                verified=False;break
            dst_tex=next(o.read() for o in w.load_bundle(dst).objects if o.type.name=='Texture2D')
            src_tex=next(o.read() for o in w.load_original_bundle(src).objects if o.type.name=='Texture2D')
            if int(dst_tex.m_TextureFormat) not in (10,12,25):verified=False;break
            size=((dst_tex.m_Width+3)//4)*((dst_tex.m_Height+3)//4)*(8 if int(dst_tex.m_TextureFormat)==10 else 16)
            expected=image_to_texture2d(src_tex.image.convert('RGBA'),TextureFormat(int(dst_tex.m_TextureFormat)))[0][:size]
            native=int(src_tex.m_TextureFormat)==int(dst_tex.m_TextureFormat) and src_tex.get_image_data()[:size]==dst_tex.get_image_data()[:size]
            if not native and expected!=dst_tex.get_image_data()[:size]:verified=False;break
        if not verified:continue
        raw=w.patch_card_fields(raw,card,{'base':dict(before=w.card_fields(raw,card),after=desired_fields)})
        tx.master_sources=getattr(tx,'master_sources',{});tx.master_sources[owner]=group
        tx.backups[Path(w.settings()['path'])/owner/w.assets[w.MASTER][0].name]=w.assets[w.MASTER][0]
        # Restore the official donor blocks too, avoiding another lossy encode.
        for face in faces:
            if face['variant']!=group:continue
            destination=next((f for f in faces if f['variant']==0 and f['state']==face['state']),None)
            if destination is None:continue
            dst='Assets/_Wizard2Resources/Card/Textures/'+destination['art'];src='Assets/_Wizard2Resources/Card/Textures/'+face['art']
            if any(n not in w.assets or not w.assets[n][0].is_file() for n in (dst,src)):continue
            current=w.assets[dst][0];original=w.prior_backup(current)
            if original is None:continue
            tex=next(o.read() for o in w.load_original_bundle(src).objects if o.type.name=='Texture2D')
            stream=io.BytesIO();tex.image.save(stream,'PNG')
            payload=w.encode(dst,current.read_bytes(),[(Path(destination['art']+'.png'),stream.getvalue())],donor_name=src)
            tx.backups[Path(w.settings()['path'])/owner/current.name]=original;tx.put(current,payload)
        recovered+=1
    return raw,recovered
