#!/usr/bin/env python3
"""Synthetic installations only. Read CLI outputs independently with UnityPy and the PC modules."""
import base64
from contextlib import closing
from hashlib import md5, sha256
import json
from pathlib import Path
import sqlite3
from struct import pack
import subprocess
import sys
import tempfile
import threading
from types import SimpleNamespace
import zipfile

sys.dont_write_bytecode = True
import UnityPy
from PIL import Image
import verify_cards as cards
import verify_unity as u
from verify_cards import ART, CARD, FACE, KEY, MASTER, battle_field, fixtures, game_data, wbtool
from verify_master import equal, build_cli
import banks
import config_pack
import foil
import home_bundle
import home_text

SHADER = 'CAB-' + 'd' * 32
FX = 'CAB-' + 'e' * 32
HOME_TEX = 'CAB-' + 'f' * 32
TARGET = 'Card/Materials/107341241_M'
COMMON = 'Card/Materials/108641211_M'
DONOR = 'Card/Materials/999900010_M'
SCENE = 'Scenes/BGb00101_Reduction'
BAKE = 'Scenes/BGb00101_FullBake_Reduction'
HOME = 'Prefabs/UI/HomeIllustration/hi_'
LANGS = ['Japanese(JP)', 'English(US)']
VOLUMES = ['Bloom', 'Tonemapping', 'ColorAdjustments', 'Vignette', 'BattleExposureController',
           'LiftGammaGain', 'WhiteBalance', 'ColorLookup', 'SplitToning', 'ShadowsMidtonesHighlights',
           'ChannelMixer', 'ChromaticAberration']
LAYERS = sorted(set().union(*foil.PRESETS.values()))
P = u.pointer


def external(cab):
    return f'archive:/{cab}/{cab}'


def schema(node, name):
    if node.m_Type != 'MonoBehaviour':
        return node
    # TPK supplies the common MonoBehaviour fields. The serialized script owns the rest.
    fields = [dict(field, m_Children=[]) for field in node.to_dict_list()]

    def add(key, typ='float', level=1, size=4):
        fields.append(dict(m_Level=level, m_Type=typ, m_Name=key, m_ByteSize=size,
                           m_Index=len(fields), m_Version=1, m_MetaFlag=0))

    add('_cameraRotation', 'Vector3f', size=12)
    for axis in 'xyz':
        add(axis, level=2)
    add('active', 'int')
    add('_activeExposureValue')
    add('_deactiveExposureValue')
    for key in ['threshold', 'mode', 'postExposure', 'contrast', 'saturation', 'colorFilter', 'intensity']:
        add(key, 'VolumeParameter', size=8)
        add('m_OverrideState', 'int', 2)
        add('m_Value', 'int' if key == 'mode' else 'float', 2)
    return node.from_list(fields)


def texenv(ptr):
    return dict(m_Texture=ptr, m_Scale=dict(x=3., y=6.), m_Offset=dict(x=0., y=0.))


def body(node, name, dual):
    t = u.defaults(node)
    if 'm_Name' in t:
        t['m_Name'] = name
    if node.m_Type == 'Shader':
        t['m_ParsedForm']['m_Name'] = name
    elif node.m_Type == 'Material':
        if name == 'sky':
            t['m_Shader'] = P(1, 42)
        elif name == 'target':
            t['m_Shader'] = P(2, 46)
            t['m_SavedProperties']['m_TexEnvs'] = [('_MainTex', texenv(P(1, 7)))]
        else:
            t['m_Shader'] = P(2, 43 if name == 'common' else 44)
            t['m_CustomRenderQueue'] = 2111
            t['m_ValidKeywords'] = ['TEST']
            props = t['m_SavedProperties']
            props['m_TexEnvs'] = [(k, texenv(P(1, 7))) for k in ['_MainTex', '_MaskTex'] + [k+'Tex' for k in LAYERS]]
            props['m_Floats'] = [(k, 3.) for k in ['_Back3ScrollU', '_Back3ScrollV', '_Front1Intensity', '_FlagBack1MoveType']]
            props['m_Colors'] = [(k + 'Color', dict(r=1., g=1., b=1., a=1.)) for k in LAYERS]
    elif node.m_Type == 'MeshRenderer':
        t['m_Enabled'] = 1
    elif node.m_Type == 'RenderSettings' and name == 'bound':
        t['m_SkyboxMaterial'] = P(0, 2)
    elif node.m_Type == 'Transform':
        camera = name == 'camera'
        t.update(m_GameObject=P(0, 1 if camera else 2), m_Father=P(0, 4 if camera else 0))
        t['m_LocalRotation']['w'] = 1.
        if name == 'editor':
            t['m_LocalRotation'].update(x=2**-.5, w=2**-.5)
    elif node.m_Type == 'MonoBehaviour':
        t['_cameraRotation']['x'] = 90.
        t.update(m_Script=P(0, 100 + VOLUMES.index(name)), active=int(name != 'ColorAdjustments'),
                 _activeExposureValue=2., _deactiveExposureValue=-1.)
        for key, value in t.items():
            if isinstance(value, dict) and 'm_Value' in value:
                value.update(m_OverrideState=int(key == 'colorFilter'), m_Value=1)
    elif node.m_Type == 'AssetBundle':
        t['m_Container'] = [(name, dict(preloadIndex=0, preloadSize=1, asset=P(0, 2)))]
        t['m_PreloadTable'] = [P(0, 2)] + ([P(1, 7)] if dual else [])
    elif node.m_Type == 'TextAsset':
        event = 'Play_dx_home_900005_1'
        t['m_Script'] = (json.dumps({'events': {event: {'name': event}}}) if name.endswith('.json')
                         else chr(len(event) + 1) + event)
    writer = u.EndianBinaryWriter(endian='<')
    u.write_typetree(t, node, writer)
    return writer.bytes


def cab(objects, externals=(), dual=False):
    return u.cab(objects, list(externals), dual, body, schema)


def bundle(objects, externals=(), root=u.ROOT):
    return u.archive([(root, 4, cab(objects, externals))])


def voice(lang, n):
    return f'sound/Windows/d/{lang}/dx_home_{n}.pck'


def setup(tmp):
    paths, seeds = cards.setup(tmp)
    persistent = paths[MASTER].parents[2]
    raw = paths[MASTER].read_bytes()
    tables = {n: game_data.table(raw, n) for n in next(battle_field.reader(raw))}
    tables['HomeIllustrationMaster'] = [[1005], [900005]]
    for n in [1005, 900005]:
        tables['MasterTextLabel'].extend([[f'HomeIllustrationName_{n}', f'主页{n}'],
                                         [f'HomeIllustMessageText_dx_home_{n}_1', f'点击语音{n}']])
    tables['MasterTextLabel'].append(['HomeIllustMessageText_dx_home_1005_2', '额外台词'])
    paths[MASTER].write_bytes(fixtures.encode_master(tables))
    with closing(sqlite3.connect(persistent / 'meta')) as db:
        ids = dict(db.execute('SELECT n,i FROM a'))

        def add(name, data, encrypt=True):
            if name not in ids:
                index = ids[name] = len(ids)+1
                seed = seeds[name] = -index*37
                stored = wbtool.decrypt_bytes(data, KEY, seed) if encrypt else data
                key = base64.b32encode(md5(stored).digest()).decode().rstrip('=')
                paths[name] = persistent / 'dat' / key[:2] / key
                paths[name].parent.mkdir(parents=True, exist_ok=True)
                db.execute('INSERT INTO a VALUES(?,?,?,?)', (index, name, key, seed))
            paths[name].write_bytes(wbtool.decrypt_bytes(data, KEY, seeds[name]) if encrypt else data)

        def dep(src, dest):
            db.execute('INSERT INTO r VALUES(?,?)', (ids[src], ids[dest]))

        add('shader', bundle([(42, 48, 'Skybox/Cubemap'), (43, 48, 'Foil/Layers'), (44, 48, 'Foil/Donor'),
                              (45, 48, 'Unused')], root=SHADER))
        fx = Image.new('RGBA', (128, 128))
        fx.putdata([(x*2, y*2, (x*y) % 255, 255) for y in range(128) for x in range(128)])
        add('Fx/Shared', cards.texture_bundle(FX, {'fx': fx}, streamed=True))
        for name, label in [(COMMON, 'common'), (DONOR, 'donor')]:
            add(name, bundle([(1, 21, label)], [external(FX), external(SHADER)]))
            dep(name, 'Fx/Shared')
        add(TARGET, bundle([(1, 21, 'target')], [external(u.OTHER), u.BUILTIN]))
        dep(TARGET, FACE)
        for n in ['UI/BattleStage/utx_pict_stage_101', 'Battle/Textures/FieldLow/Field101',
                  'Battle/Textures/FieldSuperLow/Field101']:
            add(n, cards.texture_bundle(u.ROOT, {n.split('/')[-1]: cards.picture((32, 18), 'purple')}))
        for scene in [SCENE, BAKE]:
            objects = [(1, 104, 'bound' if scene == BAKE else 'null'), (2, 21, 'sky'), (3, 89, 'cube'), (4, 23, 'mesh')]
            for i, script in enumerate(VOLUMES):
                objects.extend([(10+i, 114, script), (100+i, 115, script)])
            add(scene, bundle(objects, [external(SHADER)]))
        camera = [(1, 1, 'BattleFieldCamera'), (2, 1, 'CameraRoot'), (3, 4, 'camera')]
        add('Scenes/Battle', bundle(camera + [(4, 4, 'retail')]))
        for n in [4, 5, 108]:
            add(f'UI/BattleStage/utx_pict_stage_{n}', cards.texture_bundle(u.ROOT, {f'utx_pict_stage_{n}': fx}))
            add(f'Scenes/BGb{n:05}_Reduction', bundle(objects, [external(SHADER)]))
            if n == 4:
                add('Work/FieldTest/BattleViewCameraSetting/BattleView_BGb00004', bundle(camera + [(4, 4, 'editor')]))
        add(HOME+'1005', bundle([(1, 142, HOME+'1005'), (2, 1, 'hi_1005')], [external(SHADER)]))
        root = cab([(1, 142, HOME+'900005'), (2, 1, 'hi_900005'), (7, 49, 'spine_hi_900005.json')],
                   [external(u.OTHER), external(SHADER)], True)
        extra = cab([(7, 49, 'spine_hi_900005.skel'), (8, 21, 'common')], [external(HOME_TEX), external(SHADER)])
        add(HOME+'900005', u.archive([(u.ROOT, 4, root), (u.OTHER, 4, extra)]))
        add('Home/Textures', cards.texture_bundle(HOME_TEX, {'bg_home': fx}, streamed=True))
        add('Home/Link', bundle([(4, 1, 'unused')], root='CAB-'+'c'*32))
        dep(HOME+'900005', 'Home/Link')
        dep('Home/Link', 'Home/Textures')
        for i, lang in enumerate(LANGS):
            for n in [1005, 900005]:
                clip = fixtures.wem(bytes([i+1, n % 256])*64)
                pck = fixtures.voice_package(fixtures.wem(bytes(64)), clip).replace(
                    pack('<I', fixtures.event_id(fixtures.EVENT)), pack('<I', fixtures.event_id(f'Play_dx_home_{n}_1')))
                add(voice(lang, n), pck, False)
        db.commit()
    return paths, seeds, fx


def verify(cli, tmp):
    paths, seeds, fx = setup(tmp)
    original = {n: p.read_bytes() for n, p in paths.items()}
    data = tmp / 'data'
    client = ['--data-dir', data, '--game-dir', tmp / 'game', '--key-file', tmp / 'key.bin']

    def run(group, action, *args, fail=False):
        command = [cli, group, action, *client, *map(str, args)]
        proc = subprocess.run(command, capture_output=True)
        equal(proc.returncode, int(fail), f'{command} {proc.stderr.decode()}')
        if not fail:
            return json.loads(proc.stdout)

    def load(name, files=paths):
        return UnityPy.load(wbtool.decrypt_bytes(files[name].read_bytes(), KEY, seeds[name]))

    def same(names):
        for n in names:
            equal(sha256(paths[n].read_bytes()).digest(), sha256(original[n]).digest(), f'original bytes {n}')

    def apply_foil(action):
        run('foil', 'apply', '--card', CARD, '--art', ART, '--action', action)

    for action in ['common', 'common:silk', 'common:frost', '999900000']:
        apply_foil(action)
        env = load(TARGET)
        f = env.file.files[u.ROOT]
        mat = f.objects[1].read()
        slots = dict(mat.m_SavedProperties.m_TexEnvs)
        face = slots['_MainTex'].m_Texture
        equal((face.m_FileID, face.m_PathID), (1, 7), 'original face pointer')
        shader = mat.m_Shader
        equal(f.externals[shader.m_FileID-1].path, external(SHADER), 'shared shader')
        equal(shader.m_PathID, 44 if action == '999900000' else 43, 'verified shader ID')
        equal(load('shader').file.files[SHADER].objects[shader.m_PathID].class_id, 48, 'shader class')
        for key, slot in slots.items():
            p = slot.m_Texture
            if key != '_MainTex' and p.m_PathID:
                tex = p.deref().read()
                equal((p.m_FileID, tex.m_StreamData.path, tex.m_StreamData.size), (0, '', 0), 'embedded '+key)
        if action != '999900000':
            style = action if action in foil.PRESETS else 'common'
            cards.check_pixels(slots['_MaskTex'].m_Texture.deref().read(), foil.preset_mask(style), 4, 0)
            equal({k for k, v in slots.items() if v.m_Texture.m_PathID},
                  {k+'Tex' for k in foil.PRESETS[style]} | {'_MaskTex', '_MainTex'}, 'preset layer mask')
        if action == 'common:frost':
            cards.check_pixels(slots['_Back3Tex'].m_Texture.deref().read(),
                               foil.frost_bubbles(SimpleNamespace(image=fx)), 4, 0)
            equal(slots['_Back3Tex'].m_Scale.x, 1., 'frost scale')
        else:
            equal(mat.m_CustomRenderQueue, 2111, 'queue')
    # An unavailable donor preserves the current foil, including any prior edit.
    before_missing = paths[TARGET].read_bytes()
    apply_foil('888800000')
    equal(sha256(paths[TARGET].read_bytes()).digest(), sha256(before_missing).digest(), 'missing donor preserves current shader and layers')
    apply_foil('original')
    same([TARGET])
    print('OK foil common/frost/silk, Python pixel parity, donor, missing donor, shader and original face')

    image = tmp / 'stage.png'
    cards.picture((80, 45), 'cyan', 'yellow').save(image)
    stage_args = ['--stage', 101, '--image', image, '--post-exposure', '-0.75', '--max-face-size', 64]

    def check_stage(fmt, files=paths):
        for name in [SCENE, BAKE]:
            env = load(name, files)
            f = env.file.files[u.ROOT]
            mat = f.objects[1].read().m_SkyboxMaterial.deref().read()
            equal(mat.m_Name, 'CraftStageSkyboxMat', 'sky material')
            cube = dict(mat.m_SavedProperties.m_TexEnvs)['_Tex'].m_Texture.deref().read()
            size = cube.m_Width
            count = size*size*4 if fmt == 4 else size*size//2
            equal((cube.m_Name, int(cube.m_TextureFormat), cube.m_ImageCount, cube.m_MipCount, cube.m_CompleteImageSize,
                   len(cube.image_data)), ('CraftStageBackdrop', fmt, 6, 1, count, count*6), 'six faces')
            equal(f.objects[4].read().m_Enabled, False, 'mesh disabled')
            rows = [f.objects[10+i].read_typetree() for i in range(len(VOLUMES))]
            equal(round(rows[0]['threshold']['m_Value'], 3), 1.15, 'bloom')
            equal(rows[1]['mode']['m_Value'], 0, 'tonemapping')
            equal(rows[2]['postExposure'], dict(m_OverrideState=1, m_Value=-.75), 'exposure')
            equal(rows[2]['contrast']['m_Value'], 0., 'contrast')
            equal(rows[2]['colorFilter']['m_OverrideState'], 0, 'color filter')
            equal(rows[3]['intensity']['m_Value'], 0., 'vignette')
            equal(rows[4]['_activeExposureValue'], -.75, 'controller')
            equal([r['active'] for r in rows[5:]], [0]*7, 'other volumes')

    run('stage', 'apply', *stage_args)
    check_stage(10)
    run('stage', 'apply', *stage_args, '--compatibility', '--compatibility-size', 1024)
    check_stage(4)
    reference = next(o.read().image_data for o in load(SCENE).objects
                     if o.class_id == 89 and o.read().m_Name == 'CraftStageBackdrop')
    run('stage', 'restore', '--stage', 101)
    same([SCENE, BAKE])
    recipe = data / '背景编辑数据/101/0.json'
    equal(json.loads(recipe.read_bytes()), {}, 'cleared recipe')
    for n in [4, 5, 108]:
        name = f'Scenes/BGb{n:05}_Reduction'
        run('stage', 'apply', '--stage', n, *stage_args[2:], '--compatibility')
        f = load(name).file.files[u.ROOT]
        cube = next(o.read() for o in f.objects.values() if o.class_id == 89 and o.read().m_Name == 'CraftStageBackdrop')
        equal(bytes(cube.image_data), bytes(reference), f'camera basis {n}')
        equal(f.objects[12].read_typetree()['postExposure']['m_Value'], -.75, f'neutral post {n}')
        run('stage', 'restore', '--stage', n)
        same([name])
    print('OK 04/05/101/108, editor and retail cameras, BC1/RGBA32, both scenes, 12 volume scripts, restore')

    home_args = ['--target', 1005, '--donor', 900005]
    sounds = [voice(lang, 1005) for lang in LANGS]
    labels = SimpleNamespace(game_data=game_data)

    def check_home(files=paths):
        env = load(HOME+'1005', files)
        (f,) = [f for f in env.file.files.values() if hasattr(f, 'objects')]
        assert f.name.startswith('CAB-') and f.name not in [u.ROOT, u.OTHER, HOME_TEX]
        header = f.objects[1].read()
        equal(header.m_Name, HOME+'1005.a', 'home entry')
        (key, info), = header.m_Container
        equal((key, info.asset.deref().class_id), (HOME+'1005', 1), 'GameObject')
        equal(info.preloadSize, len(header.m_PreloadTable), 'preload size')
        assert {p.m_PathID for p in header.m_PreloadTable if not p.m_FileID} >= set(f.objects)
        assert home_bundle.validate_references(env, load('shader', files)) > 5
        texts = {o.read().m_Name: o.read().m_Script for o in env.objects if o.class_id == 49}
        event = 'Play_dx_home_1005_1'
        equal(json.loads(texts['spine_hi_900005.json'])['events'], {event: {'name': event}}, 'Spine JSON')
        equal(texts['spine_hi_900005.skel'], chr(len(event)+1)+event, 'Spine binary')
        tex = next(o.read() for o in env.objects if o.class_id == 28)
        assert HOME_TEX not in tex.m_StreamData.path and tex.m_StreamData.path.split('/')[-1] in env.file.files
        equal(tex.image.convert('RGBA').tobytes(), fx.tobytes(), 'embedded stream')
        for lang in LANGS:
            target = banks.clip_media(files[voice(lang, 1005)].read_bytes())
            source = banks.clip_media(original[voice(lang, 900005)])
            equal(target[2], source[2], 'voice '+lang)
        equal(home_text.values(labels, files[MASTER].read_bytes(), 1005), {'1': '点击语音900005', '2': ''}, 'subtitles')

    equal(run('home', 'list')[0]['has_voice'], True, 'home catalog')
    broken = voice(LANGS[0], 900005)
    paths[broken].write_bytes(original[sounds[0]])
    run('home', 'apply', *home_args, fail=True)
    same([HOME+'1005', MASTER, *sounds])
    paths[broken].write_bytes(original[broken])
    run('home', 'apply', *home_args)
    check_home()
    equal(run('home', 'list')[0]['modified'], True, 'modified home')
    run('home', 'restore', '--target', 1005)
    same([HOME+'1005', MASTER, *sounds])
    print('OK single renamed CAB, recursive streamed texture, Spine JSON/skel, two PCK languages, subtitles, rollback')

    apply_foil('common')
    run('stage', 'apply', *stage_args, '--compatibility')
    run('home', 'apply', *home_args)
    spec = tmp / 'spec.json'
    cards.picture((16, 16), 'lime').save(tmp/'face.png')
    spec.write_text(json.dumps(dict(name='配置测试', changes={0: dict(file='face.png'), 1: dict(file='face.png')},
                                    field=dict(before=fixtures.BEFORE, after=fixtures.AFTER))), encoding='utf8')
    run('card', 'apply', '--card', CARD, '--spec', spec)
    pack_file = tmp/'changes.zip'
    groups = ['--groups', 'cards,stages,homes']
    run('pack', 'export', *groups, '--file', pack_file)
    with zipfile.ZipFile(pack_file) as z:
        manifest = json.loads(z.read('manifest'))
        kinds = {item['kind'] for item in manifest}
        equal(kinds, {'card-name', 'summon-name', 'field', 'resource', 'portable-bundle', 'recipe', 'home-bundle',
                      'home-text', 'voice'}, 'legacy item types')
        for i, item in enumerate(manifest):
            raw = z.read(str(i))
            path = paths[item['name']]
            assert 'dat/'+path.name[:2]+'/'+path.name in z.namelist()
            if 'image' in item:
                assert z.read(item['image']).startswith(b'\x89PNG')
            if item['kind'] == 'portable-bundle':
                env = UnityPy.load(raw)
                home_bundle.validate_references(env, SimpleNamespace(file=SimpleNamespace(files={})))
                if item['name'] == TARGET:
                    equal([o.read().m_ParsedForm.m_Name for o in env.objects if o.class_id == 48],
                          ['Foil/Layers'], 'only reachable shader embedded')
    run('pack', 'restore', *groups)
    same(paths)
    run('pack', 'import', *groups, '--file', pack_file)

    def check_card(files=paths):
        master = files[MASTER].read_bytes()
        equal(game_data.card_name(master, CARD), '配置测试', 'name')
        equal(game_data.summon_name(master), '配置测试', 'summon')
        equal(battle_field.fields(master, CARD), fixtures.AFTER, 'crop')
        cards.check_pixels(next(iter(load(FACE, files).objects)).read(), cards.picture((16, 16), 'lime'))
        assert any(o.class_id == 48 for o in load(TARGET, files).objects)

    check_card()
    check_home()
    check_stage(4)
    equal(json.loads(recipe.read_bytes())['sceneHash'], config_pack.digest(paths[SCENE].read_bytes()), 'scene hash')
    run('pack', 'restore', '--groups', 'cards', '--single', CARD)
    check_home()
    same([FACE, TARGET, cards.BACK, cards.LOW])
    run('pack', 'restore', *groups)
    same(paths)
    encrypted = tmp/'legacy.svatelier'
    config_pack.crypt_file(pack_file, encrypted, False, lambda _: None)
    run('pack', 'import', *groups, '--file', encrypted)
    check_card()
    check_home()
    check_stage(4)
    print(f'OK ZIP {len(manifest)} items, dat/images, scoped restore, original bytes, legacy SVATELIER v2')

    # Let the unmodified PC importer read the Rust archive into its own temporary installation.
    pc = tmp/'legacy-game'
    pc.mkdir()
    pc_paths, pc_seeds, _ = setup(pc)
    pc_data = pc/'data'
    pc_data.mkdir()
    def pc_original(name):
        return UnityPy.load(wbtool.decrypt_bytes(original[name], KEY, pc_seeds[name]))
    no_cache = SimpleNamespace(cache_clear=lambda: None)
    w = SimpleNamespace(P=pc_paths[MASTER].parents[2], DATA=pc_data, MASTER=MASTER, KEY=KEY,
                        assets={k: (p, pc_seeds[k]) for k, p in pc_paths.items()},
                        cards=[dict(id=CARD, art=ART, evo='', links=[], voice='dx_fixture', typ=1)],
                        stages=SimpleNamespace(ids=[101]), deps={cards.EVO: [FACE, cards.FRONT, cards.BACK]},
                        variant_faces=lambda *_: [dict(art=ART, variant=0)],
                        foil=SimpleNamespace(name=lambda _: TARGET), game_data=game_data, UnityPy=UnityPy,
                        wbtool=wbtool, lock=threading.Lock(), prior_backup=lambda _: None,
                        settings=lambda: {'path': pc_data/'backup'}, load_original_bundle=pc_original,
                        card_fields=lambda data, card, group: battle_field.fields(data, card['id']),
                        patch_card_fields=lambda data, card, edits: battle_field.fields(data, card['id'], edits['base']),
                        card_resource_changed=no_cache, material_png=no_cache)
    config_pack.execute(w, 'import', ['cards', 'homes', 'stages'], None, pack_file, lambda *_: None)
    check_card(pc_paths)
    check_home(pc_paths)
    check_stage(4, pc_paths)
    print('OK legacy config_pack.execute imported the Rust archive')
    with zipfile.ZipFile(tmp/'raw.zip', 'w') as z:
        key = sounds[0]
        filename = paths[key].name
        z.writestr(f'dat/{filename[:2]}/{filename}', paths[key].read_bytes())
    run('pack', 'restore', *groups)
    same(paths)
    run('pack', 'import', '--file', tmp/'raw.zip')
    equal(banks.clip_media(paths[key].read_bytes())[2], banks.clip_media(pc_paths[key].read_bytes())[2], 'raw PCK')
    run('pack', 'restore', '--groups', 'homes')
    same(paths)
    with zipfile.ZipFile(tmp/'invalid.zip', 'w') as z:
        z.writestr('manifest', json.dumps([dict(owner=str(CARD), name=MASTER, kind='card-name'),
                                           dict(owner=str(CARD), name=MASTER, kind='field', group=0)]))
        z.writestr('0', json.dumps('临时改名'))
        z.writestr('1', '[]')
    run('pack', 'import', '--file', tmp/'invalid.zip', fail=True)
    same(paths)
    # Older manifests can reference a shared shader by its old CAB/PathID.
    old_cab = 'CAB-' + '0'*32
    old_material = bundle([(1, 21, 'target')], [u.BUILTIN, external(old_cab)])
    with zipfile.ZipFile(tmp/'legacy-material.zip', 'w') as z:
        z.writestr('manifest', json.dumps([dict(owner=str(CARD), name=TARGET, kind='cross-material',
                                               shaders={old_cab+':46': 'Foil/Donor'})]))
        z.writestr('0', old_material)
    run('pack', 'import', '--file', tmp/'legacy-material.zip')
    f = load(TARGET).file.files[u.ROOT]
    shader = f.objects[1].read().m_Shader
    equal((shader.m_PathID, f.externals[shader.m_FileID-1].path), (44, external(SHADER)), 'shader by name')
    run('pack', 'restore', '--groups', 'cards')
    same(paths)
    with zipfile.ZipFile(pack_file) as source, zipfile.ZipFile(tmp/'high.zip', 'w') as z:
        i = next(i for i, item in enumerate(manifest) if item['name'] == cards.BACK)
        z.writestr('manifest', json.dumps([manifest[i]]))
        z.writestr('0', source.read(str(i)))
    run('pack', 'import', '--file', tmp/'high.zip')
    low = next(o.read() for o in load(cards.LOW).objects if o.read().m_Name.endswith('_back'))
    cards.check_pixels(low, cards.picture((8, 8), 'lime'))
    run('pack', 'restore', '--groups', 'cards')
    same(paths)
    print('OK plain dat ZIP, invalid manifest rollback, named shader rebinding and implicit low layer')
    run('pack', 'import', *groups, '--file', encrypted)
    # A second installation with a separate backup root, recognized as the global profile.
    other = tmp/'other'
    other.mkdir()
    global_paths, _, _ = setup(other)
    (other/'game/ShadowverseWB.exe').touch()
    profile = data/'profiles/global'
    profile.mkdir(parents=True, exist_ok=True)
    (profile/'settings.json').write_text(json.dumps(dict(gamePath=str(other/'game'))), encoding='utf8')
    for kind, n in [('card', CARD), ('home', 1005), ('stage', 101)]:
        command = [cli, 'cross', *client, '--kind', kind, '--id', str(n)]
        if kind == 'home':
            old = global_paths[sounds[-1]].read_bytes()
            global_paths[sounds[-1]].write_bytes(b'invalid')
            before = {k: p.read_bytes() for k, p in global_paths.items()}
            equal(subprocess.run(command, capture_output=True).returncode, 1, 'incompatible target voice')
            assert all(p.read_bytes() == before[k] for k, p in global_paths.items())
            global_paths[sounds[-1]].write_bytes(old)
            equal((data/'server-mode.json').exists(), False, 'source profile after failure')
        subprocess.run(command, check=True, stdout=subprocess.PIPE)
    check_card(global_paths)
    check_home(global_paths)
    check_stage(4, global_paths)
    equal((data/'server-mode.json').exists(), False, 'source profile preserved')
    run('pack', 'restore', *groups)
    same(paths)
    (data/'settings.json').write_text(json.dumps(dict(gamePath=str(tmp/'game'))), encoding='utf8')
    mode = data/'server-mode.json'
    mode.write_text(json.dumps(dict(server='global')), encoding='utf8')
    for kind, n in [('card', CARD), ('home', 1005), ('stage', 101)]:
        subprocess.run([cli, 'cross', '--game-dir', other/'game', '--key-file', tmp/'key.bin',
                        '--data-dir', data, '--kind', kind, '--id', str(n)], check=True, stdout=subprocess.PIPE)
    check_card()
    check_home()
    check_stage(4)
    equal(json.loads(mode.read_bytes()), {'server': 'global'}, 'global profile preserved')
    print('OK CN <-> global card/home/stage transfers, failed voice import rollback, independent profiles')


def main():
    equal(UnityPy.__version__, '1.25.4', 'UnityPy version')
    cli = build_cli()
    with tempfile.TemporaryDirectory(prefix='atelier-phase2-') as folder:
        verify(cli, Path(folder).resolve())
    print('PASS Phase 2 full CLI vs UnityPy 1.25.4 and PC readers')


if __name__ == '__main__':
    main()
