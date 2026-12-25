#!/usr/bin/env python3
"""Compare Rust Wwise inspection and rebuilding with banks.py and the golden vector."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from verify_master import FIXTURES, build_cli, equal

sys.path.insert(0, str(FIXTURES.parent))
import generate_fixtures as fixtures
import banks


def inspect(cli, path, events):
    args = [cli, "voice", "inspect", path]
    for name, label in events.items():
        args.extend(["--event", f"{name}={label}"])
    info = json.loads(subprocess.check_output(args))
    data = path.read_bytes()
    equal(info["entries"], [list(row) for row in banks.entries(data)], f"{path.name} entries")
    equal(info["labels"], banks.labels(data, events), f"{path.name} labels")
    slots = [{"key": list(key), "sha256": fixtures.digest(value)}
             for key, value in banks.ordered_media(data)]
    equal(info["slots"], slots, f"{path.name} slots")
    return info


def main():
    cli = build_cli()
    golden = json.loads((FIXTURES / "golden.json").read_text(encoding="utf-8"))
    voice = golden["voice"]
    source = FIXTURES / "voice_sample.pck"
    data = source.read_bytes()
    equal(fixtures.digest(data), golden["sha256"][source.name], source.name)
    events = {voice["event"]: "出牌时"}
    initial = inspect(cli, source, events)
    for key in ("entries", "labels", "slots"):
        equal(initial[key], voice[key], f"golden {key}")
    print("OK voice inspect entries, HIRC labels and ordered slot SHA-256")

    with tempfile.TemporaryDirectory(prefix="atelier-audio-") as folder:
        tmp = Path(folder)
        out = tmp / "replaced.pck"
        args = [cli, "voice", "replace", source]
        original = banks.media_slots(data)
        changes = {}
        items = []
        for index, slot in enumerate(voice["slots"], 1):
            bank, media = slot["key"]
            key = bank, media
            ref = tmp / f"original-{index}.wem"
            ref.write_bytes(original[key])
            payload = fixtures.wem(bytes(range(32 * index)))
            items.append((ref, payload))
            changes[key] = payload
            wem = tmp / f"replacement-{index}.wem"
            wem.write_bytes(payload)
            args.extend(["--bank", str(bank)])
            if media is not None:
                args.extend(["--media", str(media)])
            args.extend(["--wem", wem])
        subprocess.run([*args, "--out", out], check=True)
        changed = out.read_bytes()
        equal(changed, banks.replace_media(data, items, data), "complete rebuilt AKPK")
        equal(fixtures.digest(changed), voice["replaced_sha256"], "golden replaced_sha256")
        equal(banks.media_slots(changed), changes, "desktop slot payloads")
        equal(inspect(cli, out, events)["labels"], voice["labels"], "rebuilt labels")
        print("OK simultaneous (201, None) and (101, 202) replacement, byte comparison and readback")
    print("PASS atelier-audio vs desktop_app/banks.py and golden.json")


if __name__ == "__main__":
    main()
