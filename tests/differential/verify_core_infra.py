#!/usr/bin/env python3
"""Check the authenticated v2 envelope against the original desktop codec."""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from verify_master import FIXTURES, build_cli, equal
import config_pack


def main():
    cli = build_cli()
    params = json.loads((FIXTURES / 'golden.json').read_bytes())['pack']
    pack = FIXTURES / 'sample_pack.svatelier'
    plain = FIXTURES / 'sample_pack.zip'
    reference = pack.read_bytes()
    with tempfile.TemporaryDirectory() as folder:
        output = Path(folder) / 'out.zip'
        encrypted = Path(folder) / 'out.svatelier'

        def run(command, source, target, *args, error=None):
            result = subprocess.run([cli, 'pack', command, '--in', source, '--out', target, *args],
                                    capture_output=True, text=True, encoding='utf8')
            if error is None:
                if result.returncode:
                    raise AssertionError(result.stderr)
            elif not result.returncode or error not in result.stderr:
                raise AssertionError(f'expected rejection with {error!r}, got {result}')

        run('decrypt', pack, output)
        equal(output.read_bytes(), plain.read_bytes(), 'Rust decrypt')
        run('encrypt', plain, encrypted, '--salt-hex', params['salt_hex'],
            '--nonce-hex', params['nonce_hex'])
        equal(encrypted.read_bytes(), reference, 'Rust deterministic encrypt')
        equal(reference[-16:].hex(), params['tag_hex'], 'GCM tag')
        config_pack.crypt_file(encrypted, output, True, lambda _: None)
        equal(output.read_bytes(), plain.read_bytes(), 'desktop decrypt')
        run('encrypt', plain, encrypted)
        config_pack.crypt_file(encrypted, output, True, lambda _: None)
        equal(output.read_bytes(), plain.read_bytes(), 'desktop decrypt (random)')
        print('OK SVATELIER v2 byte equality and Python interoperability')

        changed = bytearray(reference)
        changed[38] ^= 1
        output.write_bytes(b'preserve')
        for data, error in [(changed, '认证失败'), (reference[:-1], '认证失败'),
                            (b'SVATELIER\x01' + reference[10:], '旧版口令配置')]:
            encrypted.write_bytes(data)
            run('decrypt', encrypted, output, error=error)
            equal(output.read_bytes(), b'preserve', 'no unauthenticated output')
        print('OK tampering, truncation and v1 rejected without replacing output')


if __name__ == '__main__':
    main()
