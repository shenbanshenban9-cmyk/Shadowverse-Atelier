#!/usr/bin/env python3
"""Differential checks against UnityPy, Pillow, reduced_stage and header_render."""
from io import BytesIO
from itertools import product
from pathlib import Path
import subprocess
import sys
import tempfile

import cv2
import numpy as np
from PIL import Image
import UnityPy
from UnityPy.enums import TextureFormat as TF
from UnityPy.export.Texture2DConverter import image_to_texture2d, parse_image_data

sys.dont_write_bytecode = True
from verify_master import build_cli, equal
import header_render
import reduced_stage


def metrics(name, actual, expected, max_mae, min_psnr, report=True):
    equal(actual.shape, expected.shape, name)
    delta = actual.astype(np.float64) - expected
    mae = np.abs(delta).mean()
    mse = np.square(delta).mean()
    psnr = 10 * np.log10(255**2 / mse) if mse else np.inf
    message = f"{name}: MAE {mae:.4f}, PSNR {psnr:.2f} dB"
    if report:
        print(message)
    if mae > max_mae or psnr < min_psnr:
        raise AssertionError(message)


def unity_decode(data, size, fmt, flip):
    image = parse_image_data(data, *size, fmt, (2022, 3, 62, 1), 5, flip=flip)
    equal(image.size, size, fmt.name)
    return np.asarray(image.convert('RGBA'))


def pattern():
    y, x = np.indices((128, 128))
    pixels = np.stack([2*x, 2*y, (x+y)//2 + 120*((x//32+y//16) % 2),
                       24 + x + y//2], axis=-1).astype(np.uint8)
    pixels[16:52, 32:76] = (235, 26, 68, 255)
    pixels[72:104, 60:112, 3] = 48
    return Image.fromarray(pixels)


def verify_encode(run, source, image, tmp):
    out = tmp / 'rust.bin'
    levels = [image]
    while max(levels[-1].size) > 1:
        size = tuple(max(1, n//2) for n in levels[-1].size)
        levels.append(levels[-1].resize(size, Image.Resampling.LANCZOS))
    for name, fmt in [('rgba32', TF.RGBA32), ('bc1', TF.DXT1), ('bc7', TF.BC7)]:
        for flip, mips in product([False, True], repeat=2):
            flags = (['--flip'] if flip else []) + (['--mipmaps'] if mips else [])
            run('encode', '--in', source, '--format', name, '--out', out, *flags)
            data = out.read_bytes()
            for i, level in enumerate(levels if mips else levels[:1]):
                w, h = level.size
                blocks = ((w+3)//4)*((h+3)//4)
                size = {TF.RGBA32: w*h*4, TF.DXT1: blocks*8, TF.BC7: blocks*16}[fmt]
                payload, data = data[:size], data[size:]
                equal(len(payload), size, f'{name} level {i} length')
                decoded = unity_decode(payload, level.size, fmt, flip)
                label = f'Rust → UnityPy {name} mip {i} flip={flip}'
                expected = np.asarray(level)
                report = not flip and not mips
                if fmt == TF.RGBA32:
                    metrics(label, decoded, expected, 0, np.inf, report)
                else:
                    n = 3 if fmt == TF.DXT1 else 4
                    if fmt == TF.DXT1:
                        equal(int(decoded[:, :, 3].min()), 255, label)
                    if i:
                        # A whole 4x4 mip has only one endpoint palette. Compare its
                        # distortion against the desktop compressor at this exact level.
                        baseline, _ = image_to_texture2d(level, fmt, flip=flip)
                        ref = unity_decode(baseline, level.size, fmt, flip)
                        delta = ref[:, :, :n].astype(float) - expected[:, :, :n]
                        mae_limit = np.abs(delta).mean() * 1.15 + 1
                        psnr_limit = 10*np.log10(255**2 / (np.square(delta).mean()*1.4 + 1))
                    else:
                        mae_limit, psnr_limit = (3, 36) if n == 3 else (2, 38)
                    metrics(label, decoded[:, :, :n], expected[:, :, :n],
                            mae_limit, psnr_limit, report)
                    if fmt == TF.BC7 and i == 0:
                        metrics(label+' alpha', decoded[:, :, 3], expected[:, :, 3],
                                1.5, 38, report)
            equal(data, b'', f'{name} trailing bytes')
    print('OK both flips, with and without full mip chains (all levels)')


def verify_decode(run, image, tmp):
    path, out = tmp / 'unity.bin', tmp / 'rust.png'
    cases = [('rgba32', TF.RGBA32), ('bc1', TF.DXT1), ('dxt5', TF.DXT5), ('bc7', TF.BC7),
             ('astc4x4', TF.ASTC_RGB_4x4), ('54', TF.ASTC_RGBA_4x4), ('bc4', TF.BC4),
             ('bc5', TF.BC5), ('etc2rgb', TF.ETC2_RGB), ('etc2rgba8', TF.ETC2_RGBA8)]
    large_astc = (TF.ASTC_RGBA_5x5, TF.ASTC_RGBA_6x6, TF.ASTC_RGBA_8x8,
                  TF.ASTC_RGBA_10x10, TF.ASTC_RGBA_12x12)
    cases.extend((str(fmt.value), fmt) for fmt in large_astc)
    for name, fmt in cases:
        # Exercise right and bottom partial blocks in the larger ASTC modes.
        source = image.crop((0, 0, 73, 67)) if fmt in large_astc else image
        for flip in [False, True]:
            data, actual = image_to_texture2d(source, fmt, flip=flip)
            equal(actual, fmt, name)
            path.write_bytes(data)
            run('decode', '--in', path, '--format', name, '--width', str(source.width),
                '--height', str(source.height), '--out', out, *(['--flip'] if flip else []))
            with Image.open(out) as result:
                decoded = np.asarray(result.convert('RGBA'))
            reference = unity_decode(data, source.size, fmt, flip)
            exact = fmt == TF.RGBA32
            metrics(f'UnityPy → Rust {fmt.name}', decoded, reference,
                    0 if exact else 1, np.inf if exact else 45, not flip)
            if fmt in (TF.DXT1, TF.DXT5, TF.BC7, TF.ASTC_RGB_4x4, TF.ASTC_RGBA_4x4):
                channels = 3 if fmt == TF.DXT1 else 4
                metrics(fmt.name+' vs source', decoded[:, :, :channels],
                        np.asarray(source)[:, :, :channels], 4, 32, False)


def verify_cubemap(run, source, tmp):
    size = 64
    basis = ','.join(map(str, reduced_stage.camera_basis(101).flatten()))
    out = tmp / 'cube.bin'
    raw = source.read_bytes()
    faces = reduced_stage.project_faces(raw, 101, size, compatibility=True)
    expected = np.frombuffer(faces, np.uint8).reshape(6, size, size, 4)
    for compat in (True, False):
        run('project-cubemap', '--in', source, '--basis', basis, '--size', str(size),
            '--out', out, *(['--compatibility'] if compat else []))
        data = out.read_bytes()
        count = size*size*4 if compat else size*size//2
        equal(len(data), count*6, 'cubemap length')
        fmt = TF.RGBA32 if compat else TF.DXT1

        def unpack(payload):
            return np.stack([unity_decode(payload[i:i+count], (size, size), fmt, False)
                             for i in range(0, len(payload), count)])

        decoded = unpack(data)
        for i in range(6):
            metrics(f'{fmt.name} face {i}', decoded[i], expected[i],
                    0.03 if compat else 5, 55 if compat else 24, False)
        metrics(f'Cubemap {fmt.name} vs OpenCV', decoded, expected,
                0.02 if compat else 3, 60 if compat else 28)
        if not compat:
            desktop = unpack(reduced_stage.project_faces(raw, 101, size, compatibility=False))
            metrics('Cubemap BC1 vs desktop BC1', decoded, desktop, 4, 26)


def verify_header(run, tmp):
    rng = np.random.default_rng(101)
    noise = rng.integers(0, 256, (96, 80, 3), dtype=np.uint8)
    art = cv2.resize(noise, (848, 1024), interpolation=cv2.INTER_CUBIC)
    h, w = 120, 456
    matrix = np.array([[0.8, 0., -55.], [0., 0.8, -251.]])
    banner = cv2.warpAffine(art, matrix, (5*h, h), flags=cv2.INTER_CUBIC)
    header = Image.fromarray(cv2.resize(banner, (w, h), interpolation=cv2.INTER_AREA))
    alpha = np.zeros((h, w), np.uint8)
    alpha[6:-6, 14:-14] = 96
    alpha[10:-10, 20:-20] = 255
    alpha[30:60, 130:190] = 0
    header.putalpha(Image.fromarray(alpha))
    y, x = np.indices((512, 424))
    replacement = Image.fromarray(np.stack([x//2, y//2, (x//44+y//36)%2*180+32],
                                           axis=-1).astype(np.uint8))
    header.save(tmp / 'header.png')
    replacement.save(tmp / 'replacement.png')
    for case, original in [('registered', Image.fromarray(art)),
                           ('fallback', Image.new('RGB', (424, 512), 'gray'))]:
        original.save(tmp / 'original.png')
        run('make-header', '--original', tmp / 'original.png', '--header', tmp / 'header.png',
            '--replacement', tmp / 'replacement.png', '--out', tmp / 'out.png')
        with Image.open(tmp / 'out.png') as result:
            equal((result.format, result.mode, result.size), ('PNG', 'RGBA', (w, h)), case)
            output = np.asarray(result)
        np.testing.assert_array_equal(output[:, :, 3], alpha)
        if case == 'registered':
            rgb = cv2.resize(np.asarray(replacement), (848, 1024))
            view = cv2.warpAffine(rgb, matrix, (5*h, h), flags=cv2.INTER_CUBIC)
            truth = cv2.resize(view, (w, h), interpolation=cv2.INTER_AREA)
            metrics('Header vs known crop', output[alpha > 0, :3], truth[alpha > 0], 1.5, 31)
        with Image.open(BytesIO(header_render.make_header(original, header, replacement))) as ref:
            expected = np.asarray(ref)
        metrics(f'Header {case} vs desktop', output[alpha > 0, :3], expected[alpha > 0, :3],
                2 if case == 'registered' else 0.3, 30 if case == 'registered' else 42)
    print('OK header size and bit-exact alpha for both paths')


def main():
    equal(UnityPy.__version__, '1.25.4', 'UnityPy')
    cli = build_cli()

    def run(*args):
        subprocess.run([cli, 'tex', *args], check=True)

    with tempfile.TemporaryDirectory(prefix='atelier-tex-') as folder:
        tmp = Path(folder)
        source = tmp / 'source.png'
        image = pattern()
        image.save(source)
        verify_encode(run, source, image, tmp)
        verify_decode(run, image, tmp)
        verify_cubemap(run, source, tmp)
        verify_header(run, tmp)
    print('PASS atelier-tex vs UnityPy, Pillow, reduced_stage.py and header_render.py')


if __name__ == '__main__':
    main()
