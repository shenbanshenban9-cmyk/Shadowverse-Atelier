#!/usr/bin/env python3
"""Exercise one real CLI transaction, then inspect the installed bytes with desktop readers."""
import json
from contextlib import closing
from pathlib import Path
import sqlite3
from struct import pack
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
import UnityPy
from PIL import Image, ImageChops
from verify_master import FIXTURES, battle_field, build_cli, equal, game_data, wbtool
import verify_unity as unity
import banks

sys.path.insert(0, str(FIXTURES.parent))
import generate_fixtures as fixtures

CARD = 10734120
ART = '107341200'
STYLE = '108641202'
RID = 456789
TEX = 'Assets/_Wizard2Resources/Card/Textures/'
FACE = TEX + ART
BACK, FRONT = FACE + '_back', FACE + '_front'
EVO = 'Card/Materials/107341201_M'
LOW = 'Card/MaterialsLow/107341201_M'
HEADER = 'Card/Header/log_' + ART
CREST = 'Card/IconCrest/CRT_' + ART
EMBLEM = 'UI/Emblem/utx_tex_em_' + ART
VOICE = 'sound/Windows/d/Japanese(JP)/dx_fixture.pck'
MASTER = battle_field.MASTER
KEY = bytes.fromhex(json.loads((FIXTURES / 'golden.json').read_bytes())['xor']['base_hex'])


def master_bytes():
    raw = (FIXTURES / 'master_memory.bytes').read_bytes()
    tables = {name: game_data.table(raw, name) for name in next(battle_field.reader(raw))}
    # A non-numeric-group style with a resource ID different from its art, plus an icon
    # sharing the normal art. Its paired style is a foil, not normal evolution.
    resources = tables['CardResourceMaster']
    for rid, art in [(RID, int(STYLE)), (RID + 1, 108641212), (RID + 2, 107341241)]:
        row = resources[0].copy()
        row[:3] = [rid, art, rid]
        row[38:40] = ['dx_style', 'Play_dx_style_1']
        resources.append(row)
    tables['CardStyleResource'] = [[5, CARD, RID], [5, CARD + 1, RID + 1], [5, 99000001, RID],
                                   [6, CARD, int(ART)], [6, CARD + 1, RID + 2], [6, 99000001, int(ART)]]
    return fixtures.encode_master(tables)


def texture_bundle(cab, images, streamed=False, mips=False):
    stream = bytearray(37)

    def body(node, name, dual):
        image = images[name]
        pixels = bytearray()
        levels = 0
        while True:
            pixels.extend(image.transpose(Image.Transpose.FLIP_TOP_BOTTOM).tobytes())
            levels += 1
            if not mips or image.size == (1, 1):
                break
            image = image.resize(tuple(max(1, v // 2) for v in image.size))
        obj = unity.defaults(node)
        obj.update(m_Name=name, m_Width=images[name].width, m_Height=images[name].height,
                   m_CompleteImageSize=len(pixels), m_TextureFormat=4, m_ImageCount=1,
                   m_TextureDimension=2, m_MipCount=levels, m_ColorSpace=int(streamed))
        if streamed:
            obj['m_StreamData'] = dict(path=f'archive:/{cab}/{cab}.resS', offset=len(stream), size=len(pixels))
            stream.extend(pixels)
        else:
            obj['image data'] = bytes(pixels)
        writer = unity.EndianBinaryWriter(endian='<')
        unity.write_typetree(obj, node, writer)
        return writer.bytes

    objects = [(7 + i, 28, name) for i, name in enumerate(images)]
    files = [(cab, 4, unity.cab(objects, [], False, body))]
    if streamed:
        files.append((cab + '.resS', 0, bytes(stream)))
    return unity.archive(files)


def picture(size, color, lower=None):
    image = Image.new('RGBA', size, color)
    if lower:
        image.paste(lower, (0, size[1] // 2, *size))
    return image


def setup(tmp):
    persistent = tmp / 'game/Game_Data/Persistent'
    persistent.mkdir(parents=True)
    (tmp / 'key.bin').write_bytes(KEY)
    paths, seeds, ids = {}, {}, {}
    with closing(sqlite3.connect(persistent / 'meta')) as db:
        db.executescript('CREATE TABLE a(i,n,h,e); CREATE TABLE r(f,t);')

        def add(name, data, encrypted=True):
            index = ids[name] = len(ids) + 1
            seed = seeds[name] = -index * 37
            key = fixtures.digest(name.encode())
            path = paths[name] = persistent / 'dat' / key[:2] / key
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(wbtool.decrypt_bytes(data, KEY, seed) if encrypted else data)
            db.execute('INSERT INTO a VALUES(?,?,?,?)', (index, name, key, seed))

        add(MASTER, master_bytes(), False)
        voice = (FIXTURES / 'voice_sample.pck').read_bytes()
        add(VOICE, voice, False)
        clip = banks.clip_media(voice)[1]
        variant = fixtures.voice_package(clip, clip).replace(
            pack('<I', fixtures.event_id('Play_dx_fixture_1')), pack('<I', fixtures.event_id('Play_dx_style_1')))
        equal(banks.event_media(variant, ['Play_dx_style_1']), {'Play_dx_style_1': '2'}, 'variant fixture')
        add(VOICE.replace('fixture', 'style'), variant, False)
        original = picture((16, 16), 'navy', 'orange')
        add(FACE, texture_bundle(unity.OTHER, {ART: original}, streamed=True, mips=True))
        # A colliding PathID in another dependency must not win over the referenced CAB.
        for name, image in [(BACK, picture((16, 16), 'black')), (FRONT, picture((16, 16), 'gray')),
                            (HEADER, picture((40, 8), 'blue')), (CREST, picture((8, 8), 'red')),
                            (EMBLEM, picture((4, 4), 'orange')), (TEX + STYLE, picture((16, 16), 'lime'))]:
            add(name, texture_bundle(unity.ROOT, {name.split('/')[-1]: image}))
        externals = [f'archive:/dependency/{unity.OTHER.upper()}', unity.BUILTIN]
        material = unity.cab([(3, 21, 'evo')], externals, True)
        add(EVO, unity.archive([(unity.ROOT, 4, material)]))
        for premium in ['108641212', '107341241']:
            add(f'Card/Materials/{premium}_M', unity.archive([(unity.ROOT, 4, material)]))
        add(LOW, texture_bundle(unity.ROOT, {ART + '_' + role: picture((8, 8), 'gray')
                                           for role in ['back', 'front']}))
        for dep in [FRONT, BACK, FACE]:
            db.execute('INSERT INTO r VALUES(?,?)', (ids[EVO], ids[dep]))
        db.commit()
    return paths, seeds


def check_pixels(texture, expected, fmt=25, tolerance=2):
    equal(int(texture.m_TextureFormat), fmt, texture.m_Name + ' format')
    equal((texture.m_StreamData.path, texture.m_StreamData.offset, texture.m_StreamData.size),
          ('', 0, 0), texture.m_Name + ' cleared stream')
    actual = texture.image.convert('RGBA')
    equal(actual.size, expected.size, texture.m_Name + ' dimensions')
    diff = ImageChops.difference(actual, expected)
    error = max(hi for lo, hi in diff.getextrema())
    if error > tolerance:
        raise AssertionError(f'{texture.m_Name} maximum pixel error {error} > {tolerance}')


def verify(cli, tmp):
    paths, seeds = setup(tmp)
    data = tmp / 'data'
    original = {name: path.read_bytes() for name, path in paths.items()}

    def run(action, spec=None, error=None):
        args = [cli, 'card', action, '--game-dir', tmp / 'game', '--data-dir', data, '--key-file', tmp / 'key.bin']
        if action != 'list':
            args.extend(['--card', str(CARD)])
        if spec is not None:
            path = tmp / 'spec.json'
            path.write_text(json.dumps(spec), encoding='utf8')
            args.extend(['--spec', path])
        if error:
            result = subprocess.run(args, capture_output=True)
            equal(result.returncode, 1, 'failed transaction')
            equal(error in result.stderr.decode(), True, result.stderr.decode())
            return
        return json.loads(subprocess.check_output(args))

    def load(name):
        return UnityPy.load(wbtool.decrypt_bytes(paths[name].read_bytes(), KEY, seeds[name]))

    def tex(name, stem=None):
        return next(o.read() for o in load(name).objects if o.read().m_Name == (stem or name.split('/')[-1]))

    def listed():
        return next(c for c in run('list') if c['id'] == CARD)

    equal((listed()['modified'], listed()['has_variants']), (False, True), 'catalog')
    slots = run('slots')
    equal([s['asset'] for s in slots], [FACE, BACK, FRONT, HEADER, EVO, TEX + STYLE, CREST, VOICE, VOICE], 'assets')
    equal([s['kind'] for s in slots], ['face', 'layer', 'layer', 'header', 'face', 'face', 'crest', 'voice', 'voice'], 'kinds')
    equal([s.get('layer') for s in slots[1:3]], ['back', 'front'], 'layer roles')
    equal([s['size'] for s in slots], [[16, 16]] * 3 + [[40, 8], [16, 16], [16, 16], [8, 8], None, None], 'sizes')
    equal(slots[0]['has_foil'], True, 'non-default premium mapping')
    equal((slots[4]['state'], slots[5]['variant'], slots[5]['has_foil']), (1, 1, True), 'style and foil')
    equal(slots[8]['label'], '出牌时 · 002', 'voice action')
    equal(slots[8]['media_key'], dict(bank=101, media=202), 'bank key')
    print('OK 9 slots, streamed face, external material, paired layers, style/foil and voice labels')
    donor = tex(FACE)
    donor.image.save(tmp / 'original.png')
    tex(CREST).image.save(tmp / 'icon.png')
    for index in (1, 2, 3, 5):
        tex(slots[index]['asset']).image.save(tmp / f'old{index}.png')
    for i, (_, payload) in enumerate(banks.ordered_media(original[VOICE]), 7):
        (tmp / f'old{i}.wem').write_bytes(payload)
    images = {0: picture((16, 16), 'red', 'cyan'), 1: picture((16, 16), 'yellow'),
              2: picture((16, 16), (0, 255, 0, 128)), 3: picture((40, 8), 'white'),
              4: picture((16, 16), 'magenta', 'yellow'), 6: picture((8, 8), 'blue', 'lime')}
    changes = {}
    for index, image in images.items():
        image.save(tmp / f'{index}.png')
        changes[index] = dict(file=f'{index}.png')
    wem = fixtures.wem(bytes(range(64)))
    (tmp / 'voice.wem').write_bytes(wem)
    changes[7] = dict(file='voice.wem')
    crop = dict(before=fixtures.BEFORE, after=fixtures.AFTER)
    style_crop = dict(before=fixtures.BEFORE, after=[0.25] * 12)
    spec = dict(name='联动测试', changes=changes, field=crop, variant_fields={1: style_crop},
                source_variant=1, voice_variant=1)
    run('apply', dict(spec, field=dict(before=[0] * 12, after=fixtures.AFTER)), '取景参数已变更')
    equal(all(path.read_bytes() == original[name] for name, path in paths.items()), True, 'no partial edits')
    equal(list(data.rglob('state.json')), [], 'no premature journal')
    equal(list(data.rglob(str(CARD))), [], 'no premature backups')
    report = run('apply', spec)
    expected = {FACE, BACK, FRONT, HEADER, EVO, LOW, CREST, EMBLEM, MASTER, VOICE}
    equal(set(report['assets']), expected, 'staged set')
    for name in expected:
        backup, = data.rglob(f'{CARD}/{paths[name].name}')
        equal(backup.read_bytes(), original[name], 'backup ' + name)
    for index in [0, 1, 2, 3, 6]:
        check_pixels(tex(slots[index]['asset']), images[index], 4 if index in (3, 6) else 25)
    equal((tex(FACE).m_MipCount, tex(FACE).m_CompleteImageSize), (5, 368), 'full BC7 mip chain')
    mat = load(EVO).file.files[unity.ROOT]
    ptr = unity.main_texture(mat)
    equal(ptr.m_FileID, 0, 'local material')
    clone = ptr.deref().read()
    equal(clone.m_Name, 'Craft_MainTex', 'cloned texture')
    check_pixels(clone, images[4])
    for index in [1, 2]:
        check_pixels(tex(LOW, slots[index]['asset'].split('/')[-1]), images[index].resize((8, 8), Image.Resampling.LANCZOS))
    check_pixels(tex(EMBLEM), images[6].resize((4, 4), Image.Resampling.LANCZOS), 4, 0)
    print('OK UnityPy 1.25.4 BC7 pixels/mips, Craft_MainTex, both low layers, header, crest and UI emblem')
    clips = banks.media_slots(paths[VOICE].read_bytes())
    equal(clips, {(201, None): wem, (101, 202): banks.clip_media(original[VOICE])[1]}, 'direct and variant voice')
    master = paths[MASTER].read_bytes()
    equal(game_data.card_name(master, CARD), spec['name'], 'renamed card')
    equal(game_data.summon_name(master), spec['name'], 'linked summon')
    for card in [CARD, CARD + 1, 86534930, 86534931]:
        equal(battle_field.fields(master, card), fixtures.AFTER, f'linked crop {card}')
    equal(battle_field.fields(master, resource_id=RID), style_crop['after'], 'style resource crop')
    state, = data.glob('master-edits/*/state.json')
    entries = json.loads(state.read_bytes())['entries']
    equal(len(entries), 4, 'atomic journal')
    equal(entries[f'{CARD}|field|0']['sourceVariant'], 1, 'source variant')
    equal(entries[f'{CARD}|field|1']['art'], STYLE, 'style journal')
    equal(listed()['modified'], True, 'modified catalog')
    print('OK stale-edit rollback, 10 backups, name/summon, both field groups, direct/variant PCK and journal')
    run('apply', dict(changes={0: dict(file='original.png'), 4: dict(file='original.png'), 6: dict(file='icon.png')}))
    for name in [FACE, EVO, CREST, EMBLEM]:
        equal(paths[name].read_bytes(), original[name], 'lossless restore ' + name)
    run('apply', dict(changes={5: dict(file='original.png', donor_asset=FACE)}, restore=True))
    copy = tex(TEX + STYLE)
    equal(bytes(copy.get_image_data()), bytes(donor.get_image_data()), 'native donor bytes')
    equal((copy.m_MipCount, copy.m_ColorSpace), (5, 1), 'native metadata')
    check_pixels(copy, donor.image.convert('RGBA'), 4, 0)
    equal(game_data.summon_name(paths[MASTER].read_bytes()), game_data.summon_name(original[MASTER]), 'restore summon')
    equal(listed()['name'], fixtures.TITLE, 'restore name')
    print('OK byte-identical face/material/icon/emblem restore, streamed native-copy and original names')

    # Isolate each source of the modified flag. Restoring a PCK can change its layout.
    run('apply', dict(changes={i: dict(file=f'old{i}.png') for i in (1, 2, 3, 5)},
                      field=dict(before=crop['after'], after=fixtures.BEFORE)))
    run('apply', dict(changes={i: dict(file=f'old{i}.wem') for i in (7, 8)}))
    equal(listed()['modified'], True, 'style crop alone')
    run('apply', dict(variant_fields={1: dict(before=style_crop['after'], after=fixtures.BEFORE)}))
    equal(listed()['modified'], False, 'fully restored')
    equal(json.loads(state.read_bytes())['entries'], {}, 'cleared journal')
    run('apply', dict(changes={8: dict(file='voice.wem')}))
    equal(listed()['modified'], True, 'voice alone')
    run('apply', dict(changes={8: dict(file='old8.wem')}))
    equal(listed()['modified'], False, 'restored voice')
    run('apply', dict(headers={ART: '0.png'}))
    equal(tex(HEADER).image.size, (40, 8), 'generated header dimensions')
    equal(listed()['modified'], True, 'generated header alone')
    run('apply', dict(changes={3: dict(file='old3.png')}))
    equal(listed()['modified'], False, 'restored header')
    foil = 'Card/Materials/108641212_M'
    backup = next(data.rglob(f'{CARD}/{paths[FACE].name}')).parent / paths[foil].name
    backup.write_bytes(original[foil])
    paths[foil].write_bytes(original[foil] + b'changed')
    equal(listed()['modified'], True, 'foil alone')
    paths[foil].write_bytes(original[foil])
    equal(listed()['modified'], False, 'restored foil')
    print('OK isolated style crop, voice, generated header and foil modification flags and resets')


def main():
    equal(UnityPy.__version__, '1.25.4', 'UnityPy version')
    cli = build_cli()
    with tempfile.TemporaryDirectory(prefix='atelier-cards-') as folder:
        verify(cli, Path(folder).resolve())
    print('PASS atelier-cli card vs UnityPy, wbtool, game_data, battle_field and banks')


if __name__ == '__main__':
    main()
