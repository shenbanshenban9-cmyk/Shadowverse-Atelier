#!/usr/bin/env python3
"""Build synthetic vectors and check them offline against the desktop readers and writers."""

import argparse
import hashlib
import io
import json
from pathlib import Path
import struct
import sys
import tempfile
import zipfile

import lz4.block
import msgpack
from Cryptodome.Cipher import AES

HERE = Path(__file__).resolve().parent
OUTPUT = HERE / "generated"
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE.parents[1] / "desktop_app"))

import banks
import battle_field
import config_pack
import game_data
import wbtool


def check(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


BASE = b"fixture-key"
SEEDS = {
    "xor_encrypted.bin": -1234567890123456789,
    "xor_encrypted_positive.bin": 1234567890123456789,
}


def xor_vectors(files):
    plain = bytes((i * 37 + 11) % 256 for i in range(0x303))
    files["xor_plain.bin"] = plain
    cases = []
    check(len(BASE) == 11 and wbtool.HEADER_SKIP == 0x100, "XOR boundary or key size")
    for name, seed in SEEDS.items():
        key = struct.pack("<q", seed)
        stream = bytes(b ^ k for b in BASE for k in key)
        check(stream == wbtool.build_keystream(BASE, seed), f"keystream {seed}")
        # The stream phase is relative to the file, including the clear header.
        encrypted = plain[:256] + bytes(
            plain[i] ^ stream[i % len(stream)] for i in range(256, len(plain))
        )
        files[name] = encrypted
        check(encrypted[:256] == plain[:256] and encrypted[256] != plain[256], name)
        check(wbtool.decrypt_bytes(encrypted, BASE, seed) == plain, f"decrypt {name}")
        check(wbtool.decrypt_bytes(plain, BASE, seed) == encrypted, f"encrypt {name}")
        cases.append({"file": name, "seed": seed, "keystream_hex": stream.hex()})
    return {"base_hex": BASE.hex(), "header_skip": 256, "cases": cases}


CARD, TOKEN, CREST = 10734120, 86534930, 99000001
TITLE, NEW_TITLE = "测试随从", "改名后的随从"
SUMMON, NEW_SUMMON = "纸偶", "蓝纸偶"
VOICE = "dx_fixture"
EVENT = f"Play_{VOICE}_1"
BEFORE = [i / 16 for i in range(1, 13)]
AFTER = [-i / 32 for i in range(1, 13)]


def master_tables():
    labels = {
        "CPN_1": "测试卡包",
        "HomeIllustrationName_1": "测试主页",
        f"CN_{CARD}": TITLE,
        f"CN_{CREST}": "测试纹章",
        "ENT_107341200": SUMMON,
        "ENT_107341250": SUMMON,
        "CN_86534930": SUMMON,
        "SD_10734120_01": f"召唤『{SUMMON}』。",
        "SD_86534930_01": f"{SUMMON}来自『{TITLE}』。",
        "SSL_107341205": f"生成{SUMMON}",
        "SSL_865349302": f"{SUMMON}来自『<color=blue>{TITLE}</color>』。",
    }
    cards, resources = [], []
    for owner in (CARD, TOKEN, CREST):
        for state in ([0] if owner == CREST else [0, 1]):
            cid = owner + state
            pair = owner if owner == CREST else owner + 1 - state
            cards.append([cid, owner, cid * 10, 1, owner, 0, owner, pair])
            # CardMaster groups states by columns 1 and 6. Only (art, base_uv)
            # links the token to the follower. The crest shares just base_uv.
            base_uv = (CARD + state) * 10
            art = cid * 10 if owner == CREST else base_uv
            row = [cid * 10, art, base_uv] + [0] * 23 + BEFORE + [""] * 13
            if cid == CARD:
                row[38:40] = [VOICE, EVENT]
            resources.append(row)
    return {
        "MasterTextLabel": [[k, v] for k, v in labels.items()],
        "CardText": [[cid, f"CN_{cid}", f"SD_{cid}_01"] for cid in (CARD, TOKEN, CREST)],
        "BaseCardMaster": [
            [CARD, 1, 1, [], 2, 2, 2, 0, 1, [TOKEN], [], []],
            [TOKEN, 1, 1, [], 1, 1, 1, 0, 1, [CARD], [], []],
            [CREST, 5, 1, [], 0, 0, 0, 0, 1, [], [], []],
        ],
        "CardMaster": cards,
        "CardResourceMaster": resources,
        "HomeIllustrationMaster": [[1]],
        "SkillMaster": [[107341205, 0, 0, 0, CARD], [865349302, 0, 0, 0, TOKEN]],
    }


def encode_master(tables):
    packer = msgpack.Packer(use_bin_type=True, use_single_float=True)
    toc = bytearray(packer.pack_map_header(len(tables)))
    body = bytearray()
    for name, rows in tables.items():
        raw = packer.pack(rows)
        compressed = lz4.block.compress(raw, store_size=False)
        block = packer.pack(msgpack.ExtType(99, b"\xd2" + struct.pack(">I", len(raw)) + compressed))
        # Both desktop writers patch the two int32 payloads in place, even for zero.
        toc.extend(packer.pack(name) + packer.pack_array_header(2))
        toc.extend(struct.pack(">BiBi", 0xD2, len(body), 0xD2, len(block)))
        body.extend(block)
    return bytes(toc + body)


def master_vectors(files):
    tables = master_tables()
    data = encode_master(tables)
    files["master_memory.bytes"] = data
    for name, rows in tables.items():
        check(game_data.table(data, name) == rows, f"table {name}")

    linked = [CARD, CARD + 1, TOKEN, TOKEN + 1]
    for cid in [*linked, CREST]:
        check(battle_field.fields(data, cid) == BEFORE, f"original UV {cid}")
    edited = battle_field.fields(data, CARD, {"before": BEFORE, "after": AFTER})
    for cid in linked:
        check(battle_field.fields(edited, cid) == AFTER, f"shared UV {cid}")
    check(battle_field.fields(edited, CREST) == BEFORE, "crest UV changed")
    # Compare the complete decompressed block, including every non-coordinate byte.
    for row in tables["CardResourceMaster"]:
        if row[0] in [cid * 10 for cid in linked]:
            row[26:38] = AFTER
    reader = battle_field.reader(edited)
    offset, size = next(reader)["CardResourceMaster"]
    start = reader.tell() + offset
    raw = battle_field.unpack(edited[start:start + size])
    check(raw == msgpack.packb(tables["CardResourceMaster"], use_single_float=True), "UV patch")

    renamed = game_data.rename_card(edited, CARD, NEW_TITLE)
    check(game_data.card_name(renamed, CARD) == NEW_TITLE, "rename_card")
    renamed = game_data.rename_summon(renamed, NEW_SUMMON)
    check(game_data.summon_name(renamed) == NEW_SUMMON, "rename_summon")
    expected = {}
    for label in tables["MasterTextLabel"]:
        key, text = label
        label[1] = text.replace(TITLE, NEW_TITLE).replace(SUMMON, NEW_SUMMON)
        if text != label[1]:
            expected[key] = label[1]
    for name, rows in tables.items():
        check(game_data.table(renamed, name) == rows, f"after edits: {name}")
    return {
        "tables": {name: len(rows) for name, rows in tables.items()},
        "card": CARD, "linked_cards": linked, "crest": CREST,
        "before": BEFORE, "after": AFTER, "renamed_labels": expected,
    }


def event_id(name):
    # banks.labels uses Wwise FNV-1 (multiply, then XOR), not FNV-1a.
    value = 2166136261
    for byte in name.lower().encode():
        value = ((value * 16777619) & 0xFFFFFFFF) ^ byte
    return value


def chunk(tag, data):
    return tag + struct.pack("<I", len(data)) + data


def wem(samples):
    fmt = struct.pack("<HHIIHH", 1, 1, 8000, 8000, 1, 8)
    return chunk(b"RIFF", b"WAVE" + chunk(b"fmt ", fmt) + chunk(b"data", samples))


BANK, EXTERNAL, INTERNAL = 101, 201, 202


def voice_package(external, internal):
    sound, action = 301, 401
    # Only the HIRC fields used by the legacy Event -> Action -> Sound walk.
    objects = (
        chunk(b"\x02", struct.pack("<IIBI", sound, 0x10001, 0, INTERNAL))
        + chunk(b"\x03", struct.pack("<IBBI", action, 1, 4, sound))
        + chunk(b"\x04", struct.pack("<IBI", event_id(EVENT), 1, action))
    )
    bank = (
        chunk(b"BKHD", struct.pack("<5I", 128, BANK, 0, 0, 1))
        + chunk(b"DIDX", struct.pack("<III", INTERNAL, 0, len(internal)))
        + chunk(b"DATA", internal)
        + chunk(b"HIRC", struct.pack("<I", 3) + objects)
    )
    # Empty language and external-source maps, one bank and one streamed file.
    sizes = (4, 24, 24, 4)
    header = struct.pack("<4s7I", b"AKPK", 20 + sum(sizes), 1, *sizes, 0)
    align = 16
    start = 8 + 20 + sum(sizes)
    ext_start = start + (-start % align)
    end = ext_start + len(external)
    bank_start = end + (-end % align)
    index = (
        struct.pack("<6I", 1, BANK, align, len(bank), bank_start // align, 0)
        + struct.pack("<6I", 1, EXTERNAL, align, len(external), ext_start // align, 0)
        + struct.pack("<I", 0)
    )
    return (header + index).ljust(ext_start, b"\0") + external + bytes(bank_start - end) + bank


def voice_vectors(files, tmp):
    external, internal = wem(bytes(range(4))), wem(bytes(range(8)))
    data = voice_package(external, internal)
    files["voice_sample.pck"] = data
    entries = banks.entries(data)
    check([row[3] for row in entries] == [EXTERNAL, BANK], "AKPK entries")
    slots = {(EXTERNAL, None): external, (BANK, INTERNAL): internal}
    check(banks.media_slots(data) == slots, "media_slots")
    events = {EVENT: "出牌时"}
    check(banks.labels(data, events) == {"2": "出牌时"}, "HIRC event label")
    items = []
    for index, payload in enumerate(slots.values(), 1):
        ref = tmp / f"{index}.wem"
        ref.write_bytes(payload)
        items.append((ref, wem(bytes(range(32 * index)))))
    changed = banks.replace_media(data, items, data)
    check(changed == voice_package(items[0][1], items[1][1]), "replace_media layout")
    check(banks.labels(changed, events) == {"2": "出牌时"}, "label after replacement")
    return {
        "event": EVENT, "event_id": event_id(EVENT), "labels": {"2": "出牌时"},
        "entries": entries,
        "slots": [{"key": key, "sha256": digest(value)} for key, value in slots.items()],
        "replaced_sha256": digest(changed),
    }


def pack_vectors(files, tmp):
    manifest = [{"owner": str(CARD), "name": battle_field.MASTER,
                 "kind": "card-name", "before": TITLE}]
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name, value in [("0", NEW_TITLE), ("manifest", manifest)]:
            entry = zipfile.ZipInfo(name, (2000, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            archive.writestr(entry, json.dumps(value, ensure_ascii=False).encode())
    plain = buffer.getvalue()
    # Fixed salt and nonce are ONLY for this immutable test vector.
    salt, nonce = bytes(range(16)), bytes(range(16, 28))
    header = b"SVATELIER\x02" + salt + nonce
    key = hashlib.blake2b(salt, key=config_pack.FORMAT_KEY, digest_size=32).digest()
    cipher = AES.new(key, AES.MODE_GCM, nonce=nonce)
    cipher.update(header)
    ciphertext, tag = cipher.encrypt_and_digest(plain)
    encrypted = header + ciphertext + tag
    files["sample_pack.zip"] = plain
    files["sample_pack.svatelier"] = encrypted
    source, target = tmp / "encrypted", tmp / "decrypted"
    source.write_bytes(encrypted)
    config_pack.crypt_file(source, target, True, lambda _: None)
    check(target.read_bytes() == plain, "crypt_file decrypted ZIP")
    return {"salt_hex": salt.hex(), "nonce_hex": nonce.hex(), "tag_hex": tag.hex()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--generate", action="store_true", help="write validated synthetic vectors")
    mode.add_argument("--verify", action="store_true", help="compare without updating files")
    args = parser.parse_args()
    files = {}
    with tempfile.TemporaryDirectory() as folder:
        tmp = Path(folder)
        golden = {
            "xor": xor_vectors(files),
            "master": master_vectors(files),
            "voice": voice_vectors(files, tmp),
            "pack": pack_vectors(files, tmp),
            "sha256": {name: digest(data) for name, data in files.items()},
        }
    files["golden.json"] = (json.dumps(golden, ensure_ascii=False, indent=2) + "\n").encode()
    if args.generate:
        OUTPUT.mkdir(parents=True, exist_ok=True)
    for name, data in files.items():
        path = OUTPUT / name
        if args.generate:
            path.write_bytes(data)
        check(path.read_bytes() == data, f"fixture differs: {path}")
        print(f"OK {name} ({len(data)} bytes)")
    print("PASS XOR, MasterMemory edits, Wwise media replacement, authenticated ZIP")


if __name__ == "__main__":
    main()
