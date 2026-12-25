#!/usr/bin/env python3
"""Compare the current Rust CLI with the desktop readers and writers on synthetic data."""

from contextlib import closing
import hashlib
import json
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "shared/fixtures/generated"
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "desktop_app"))

import battle_field
import game_data
import wbtool


def equal(actual, expected, where):
    if actual == expected:
        return
    if isinstance(actual, bytes):
        offset = next((i for i, (a, b) in enumerate(zip(actual, expected)) if a != b),
                      min(len(actual), len(expected)))
        raise AssertionError(f"{where} at 0x{offset:x}: {actual[offset:offset+8].hex()} != "
                             f"{expected[offset:offset+8].hex()}")
    raise AssertionError(f"{where}: {actual!r} != {expected!r}")


def build_cli():
    result = subprocess.run(
        ["cargo", "build", "--locked", "-p", "atelier-cli", "--message-format=json-render-diagnostics"],
        cwd=ROOT, stdout=subprocess.PIPE, check=True,
    )
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if item.get("executable") and item["target"]["name"] == "atelier-cli":
            return Path(item["executable"])
    raise RuntimeError("cargo did not produce atelier-cli")


def verify_xor(run, tmp, golden):
    xor = golden["xor"]
    equal(xor["header_skip"], wbtool.HEADER_SKIP, "clear header")
    base = bytes.fromhex(xor["base_hex"])
    plain = FIXTURES / "xor_plain.bin"
    for case in xor["cases"]:
        seed = case["seed"]
        encrypted = FIXTURES / case["file"]
        equal(wbtool.build_keystream(base, seed).hex(), case["keystream_hex"], f"keystream {seed}")
        for source, expected in [(plain, encrypted), (encrypted, plain)]:
            out = tmp / f"{seed}-{expected.name}"
            run("xor", "--in", source, "--out", out, "--base-hex", xor["base_hex"], "--seed", seed)
            data = out.read_bytes()
            equal(data, expected.read_bytes(), out.name)
            equal(data, wbtool.decrypt_bytes(source.read_bytes(), base, seed), out.name)
            equal(wbtool.decrypt_bytes(data, base, seed), source.read_bytes(), f"read back {out.name}")
            equal(hashlib.sha256(data).hexdigest(), golden["sha256"][expected.name], out.name)
        print(f"OK XOR seed={seed} encrypt/decrypt, clear header and SHA-256")


def blocks(data):
    reader = battle_field.reader(data)
    toc = next(reader)
    start = reader.tell()
    return {key: data[start + offset:start + offset + length] for key, (offset, length) in toc.items()}


def compare_tables(data, reference, original, changed, tables):
    actual, expected, previous = map(blocks, (data, reference, original))
    equal(actual.keys(), tables.keys(), "TOC keys")
    for name, count in tables.items():
        if name != changed:
            equal(actual[name], previous[name], f"untouched block {name}")
        rows = game_data.table(data, name)
        equal(len(rows), count, f"{name} row count")
        for row, want in zip(rows, game_data.table(reference, name), strict=True):
            equal(row, want, f"{name} row {want[0]}")
        equal(battle_field.unpack(actual[name]), battle_field.unpack(expected[name]), f"raw {name}")


def inspect(run, tmp, path, master):
    data = path.read_bytes()
    info = json.loads(run("master", "inspect", path))
    equal(info["tables"], master["tables"], "inspect tables")
    # Use the desktop connect path including update_catalog, without a real installation.
    persistent = tmp / path.stem / "Persistent"
    asset = persistent / "dat/ab/abcdef"
    asset.parent.mkdir(parents=True)
    asset.write_bytes(data)
    with closing(sqlite3.connect(persistent / "meta")) as db:
        db.executescript("CREATE TABLE a(i,n,h,e); CREATE TABLE r(f,t);")
        db.execute("INSERT INTO a VALUES (1,?,'abcdef',-42)", (battle_field.MASTER,))
        db.commit()
    _, _, _, catalog, _, _, cards = game_data.connect(str(persistent), tmp / "cache", b"unused")
    equal([row["id"] for row in info["cards"]], list(cards), "CardMaster IDs")
    for row in info["cards"]:
        cid = row["id"]
        equal(row["name"], game_data.card_name(data, cid), f"card name {cid}")
        equal(row["fields"], battle_field.fields(data, cid), f"fields {cid}")
        equal(row["fields"], battle_field.fields(data, resource_id=row["resourceId"]), f"resource {cid}")
    for card, want in zip(info["catalog"], catalog, strict=True):
        # The desktop code builds links from a set. Compare their contents independent of order.
        card["links"] = sorted(map(tuple, card["links"]))
        want["links"].sort()
        equal(card, want, f"catalog {want['id']}")


def verify_master(run, tmp, golden):
    master = golden["master"]
    source = FIXTURES / "master_memory.bytes"
    initial = source.read_bytes()
    equal(hashlib.sha256(initial).hexdigest(), golden["sha256"][source.name], source.name)
    inspect(run, tmp, source, master)
    print("OK inspect 7 tables, 5 card states, names, UVs and complete catalog")
    card, before, after = master["card"], master["before"], master["after"]
    patched = tmp / "patched.bytes"
    run("master", "patch-fields", source, "--card", card, "--values", ",".join(map(str, after)), "--out", patched)
    data = patched.read_bytes()
    reference = battle_field.fields(initial, card, {"before": before, "after": after})
    compare_tables(data, reference, initial, "CardResourceMaster", master["tables"])
    for cid in master["linked_cards"]:
        equal(battle_field.fields(initial, cid), before, f"before {cid}")
        equal(battle_field.fields(data, cid), after, f"linked {cid}")
    equal(battle_field.fields(data, master["crest"]), before, "crest isolation")
    inspect(run, tmp, patched, master)
    print("OK patch-fields 12 float32, 4 linked states, isolated crest, untouched bytes")
    labels = master["renamed_labels"]
    title, summon = labels[f"CN_{card}"], labels["ENT_107341200"]
    renamed = tmp / "renamed.bytes"
    run("master", "rename", patched, "--card", card, "--name", title, "--summon", summon, "--out", renamed)
    edited = renamed.read_bytes()
    expected = game_data.rename_summon(game_data.rename_card(reference, card, title), summon)
    compare_tables(edited, expected, data, "MasterTextLabel", master["tables"])
    equal(game_data.card_name(edited, card), title, "renamed card")
    equal(game_data.summon_name(edited), summon, "renamed summon")
    original = dict(game_data.table(initial, "MasterTextLabel"))
    changed = {k: v for k, v in game_data.table(edited, "MasterTextLabel") if original[k] != v}
    equal(len(changed), 8, "renamed label count")
    equal(changed, labels, "renamed labels")
    inspect(run, tmp, renamed, master)
    print("OK rename card and summon, all 8 labels, full decompressed tables and preserved blocks")


def main():
    cli = build_cli()
    golden = json.loads((FIXTURES / "golden.json").read_text(encoding="utf-8"))
    tmp = Path(tempfile.mkdtemp(prefix="atelier-master-"))

    def run(*args):
        return subprocess.run([cli, *map(str, args)], check=True, stdout=subprocess.PIPE).stdout

    try:
        verify_xor(run, tmp, golden)
        verify_master(run, tmp, golden)
    except Exception:
        print(f"FAIL outputs retained in {tmp}", file=sys.stderr)
        raise
    shutil.rmtree(tmp)
    print("PASS atelier-master vs desktop_app and golden.json")


if __name__ == "__main__":
    main()
