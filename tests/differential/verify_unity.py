#!/usr/bin/env python3
"""Build synthetic v22 CABs using UnityPy's 2022.3 schemas and read back every CLI output."""

import json
from pathlib import Path
from struct import pack
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
import UnityPy
from UnityPy.helpers.Tpk import get_typetree_node
from UnityPy.helpers.TypeTreeHelper import write_typetree
from UnityPy.helpers.UnityVersion import UnityVersion
from UnityPy.streams import EndianBinaryWriter
from verify_master import build_cli, equal

VERSION = "2022.3.21f1"
ROOT = "CAB-" + "a" * 32
OTHER = "CAB-" + "b" * 32
STREAM = ROOT + ".resS"
PIXELS = bytes(range(16))
RESOURCE = bytes(32) + PIXELS + bytes(260000)
BUILTIN = "resources/unity_builtin_extra"
PREFIX = b"UnityFS\0" + pack(">I", 8) + b"5.x.x\0" + VERSION.encode() + b"\0"


def defaults(node):
    if node.m_Type == "string":
        return ""
    if node.m_Type == "TypelessData":
        return b""
    if not node.m_Children:
        return 0
    if node.m_Children[0].m_Type == "Array":
        return []
    return {child.m_Name: defaults(child) for child in node.m_Children}


def pointer(fid, pid):
    return {"m_FileID": fid, "m_PathID": pid}


def body(node, name, dual):
    obj = defaults(node)
    obj["m_Name"] = name
    texture = pointer(int(dual), 7)
    if node.m_Type == "AssetBundle" and name == "root":
        obj["m_PreloadTable"] = [pointer(0, 3), texture]
    elif node.m_Type == "Texture2D":
        obj.update(m_Width=2, m_Height=2, m_CompleteImageSize=len(PIXELS), m_TextureFormat=4,
                   m_ImageCount=1, m_TextureDimension=2, m_MipCount=1,
                   m_StreamData={"path": f"archive:/{ROOT}/{STREAM}", "offset": 32, "size": len(PIXELS)})
    elif node.m_Type == "Material":
        obj["m_Shader"] = pointer(2 if dual else 1, 46)
        obj["m_SavedProperties"]["m_TexEnvs"] = [("_MainTex", {
            "m_Texture": texture, "m_Scale": {"x": 1.0, "y": 1.0}, "m_Offset": {"x": -0.0, "y": 0.25},
        })]
    elif node.m_Type == "TextAsset":
        obj["m_Script"] = "初期値\n"
    writer = EndianBinaryWriter(endian="<")
    write_typetree(obj, node, writer)
    return writer.bytes


def align(data, n):
    data.extend(bytes(-len(data) % n))


def cab(objects, externals, dual, body_writer=body, schema=None):
    meta = bytearray(VERSION.encode() + b"\0" + pack("<i?i", 5, True, len(objects)))
    bodies = []
    for pid, class_id, name in objects:
        node = get_typetree_node(class_id, UnityVersion.from_str(VERSION))
        if schema:
            node = schema(node, name)
        # The TPK leaves these v22 blob fields unset.
        for field in node.traverse():
            field.m_TypeFlags = int(field.m_Type == "Array")
            field.m_RefTypeHash = 0
        writer = EndianBinaryWriter(endian="<")
        node.dump_blob(writer, 22)
        script_hash = bytes(16) if class_id == 114 else b''
        meta.extend(pack("<i?h16x", class_id, False, -1) + script_hash + writer.bytes + pack("<i", 0))
        bodies.append((pid, body_writer(node, name, dual)))
    data = bytearray()
    meta.extend(pack("<i", len(bodies)))
    for index, (pid, raw) in enumerate(bodies):
        align(meta, 4)
        align(data, 8)
        meta.extend(pack("<qqIi", pid, len(data), len(raw), index))
        data.extend(raw)
    meta.extend(pack("<ii", 0, len(externals)))
    for path in externals:
        meta.extend(bytes(21) + path.encode() + b"\0")
    meta.extend(pack("<i", 0) + b"fixture\0")
    size = len(meta)
    align(meta, 16)
    offset = 48 + len(meta)
    header = pack(">8xI8xIQQ8x", 22, size, offset + len(data), offset)
    return header + meta + data


def fixture(dual):
    # In the second fixture the root TextAsset and the dependency texture both use 7.
    objects = [(-9, 49, "note"), (1, 142, "root"), (3, 21, "mat"), (7, 28, "pixels")]
    externals = [BUILTIN]
    if dual:
        objects[-1] = (7, 49, "collision")
        externals.insert(0, f"archive:/{OTHER}/{OTHER}")
    files = [(ROOT, 4, cab(objects, externals, dual)), (STREAM, 0, RESOURCE)]
    if dual:
        files.append((OTHER, 4, cab([(1, 142, "second"), (7, 28, "pixels")], [], True)))
    return archive(files)


def archive(files):
    data = b"".join(raw for _, _, raw in files)
    info = bytearray(pack(">16xIIIHI", 1, len(data), len(data), 0, len(files)))
    offset = 0
    for name, flags, raw in files:
        info.extend(pack(">QQI", offset, len(raw), flags) + name.encode() + b"\0")
        offset += len(raw)
    header = bytearray(PREFIX + bytes(20))
    align(header, 16)
    header.extend(info)
    align(header, 16)
    header[len(PREFIX):len(PREFIX)+20] = pack(">QIII", len(header)+len(data), len(info), len(info), 0x240)
    return bytes(header) + data


def readback(cli, path):
    env = UnityPy.load(path.read_bytes())
    files = env.file.files
    expected = []
    for name, file in files.items():
        objects = []
        if file.flags & 4:
            equal(file.header.version, 22, "SerializedFile v22")
            equal(file.header.data_offset % 16, 0, "metadata padding")
            equal(list(file.objects), sorted(file.objects), "signed PathID order")
            for pid, obj in file.objects.items():
                equal(obj.byte_start % 8, 0, "body alignment")
                objects.append(dict(path_id=pid, class_id=obj.class_id, m_Name=obj.read_typetree().get("m_Name")))
        expected.append(dict(name=name, flags=file.flags, objects=objects,
                             externals=[e.path for e in getattr(file, "externals", [])]))
    actual = json.loads(subprocess.check_output([cli, "unity", "inspect", path]))
    equal(actual, {"files": expected}, f"{path.name} inspect")
    equal(files[STREAM].bytes, RESOURCE, "untouched .resS")
    return env


def raw_objects(file):
    return {pid: obj.get_raw_data() for pid, obj in file.objects.items()}


def main_texture(file):
    envs = file.objects[3].read().m_SavedProperties.m_TexEnvs
    return dict(envs)["_MainTex"].m_Texture


def main():
    equal(UnityPy.__version__, "1.25.4", "UnityPy version")
    cli = build_cli()
    with tempfile.TemporaryDirectory(prefix="atelier-unity-") as folder:
        tmp = Path(folder)
        single, dual = tmp / "single.bin", tmp / "dual.bin"
        single.write_bytes(fixture(False))
        dual.write_bytes(fixture(True))
        original = readback(cli, single)
        before = raw_objects(original.file.files[ROOT])
        equal(sorted(before), [-9, 1, 3, 7], "single fixture IDs")
        multi = readback(cli, dual)
        equal(main_texture(multi.file.files[ROOT]).deref(), multi.file.files[OTHER].objects[7], "cross-CAB PPtr")
        for mode in ("lzma", "lz4hc", "lz4"):
            path = tmp / f"unitypy-{mode}.bin"
            path.write_bytes(original.file.save(packer=mode))
            readback(cli, path)
        print("OK UnityPy 1.25.4 single/dual CAB inspect and None/LZMA/LZ4HC/LZ4 input")

        def run(command, source, mode, *args):
            path = tmp / f"{command}-{mode}.bin"
            subprocess.run([cli, "unity", command, source, *args, "--compression", mode, "--out", path], check=True)
            env = readback(cli, path)
            equal(int(env.file.dataflags) & 63, 2 if mode == "lz4" else 0, "compression")
            return env.file.files

        for mode in ("none", "lz4"):
            text = "編集済み 🌱\n第二行\r\n"
            edited = run("edit-text", single, mode, "--path-id", "-9", "--text", text)[ROOT]
            equal(edited.objects[-9].read().m_Script, text, "edited m_Script")
            after = raw_objects(edited)
            after.pop(-9)
            equal(after, {k: v for k, v in before.items() if k != -9}, "unedited object bytes")
            cloned = run("clone-object", single, mode, "--source-file", ROOT, "--path-id", "7",
                         "--new-name", "副本")[ROOT]
            (added,) = set(cloned.objects) - set(before)
            copy = cloned.objects[added].read_typetree()
            equal(copy["m_Name"], "副本", "clone name")
            equal(copy["m_StreamData"], dict(path="", offset=0, size=0), "cleared stream")
            equal(bytes(copy["image data"]), PIXELS, "embedded pixels")
            after = raw_objects(cloned)
            after.pop(added)
            equal(after, before, "originals after clone")
            flat = run("flatten", dual, mode)
            equal(list(flat), [ROOT, STREAM], "remaining entries")
            file = flat[ROOT]
            equal(list(file.objects), [-9, 1, 3, 7, 8], "merged PathIDs")
            equal([ext.path for ext in file.externals], [BUILTIN], "remaining externals")
            ptr = main_texture(file)
            equal((ptr.m_FileID, ptr.m_PathID), (0, 8), "remapped _MainTex")
            equal(ptr.deref().class_id, 28, "dereferenced texture class")
            equal(ptr.deref().get_raw_data(), multi.file.files[OTHER].objects[7].get_raw_data(), "texture bytes")
            equal(file.objects[1].read().m_PreloadTable[1].deref(), ptr.deref(), "preload table")
            equal(file.objects[3].read().m_Shader.m_FileID, 1, "builtin shader FileID")
            print(f"OK {mode} edit-text, clone-object, flatten, ordered PathIDs, local _MainTex (0, 8)")
    print("PASS atelier-unity vs UnityPy 1.25.4")


if __name__ == "__main__":
    main()
