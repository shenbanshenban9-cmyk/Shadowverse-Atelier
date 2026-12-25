"""Rebuild the synthetic UnityFS/PCK inputs used by cargo test, without a game installation."""
from pathlib import Path
import sys
import tempfile
import zipfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'tests/differential'))
import verify_phase2_full as workshop


def generate():
    with tempfile.TemporaryDirectory() as root, zipfile.ZipFile(Path(__file__).with_name('workshop.zip'), 'w') as out:
        paths, seeds, _ = workshop.setup(Path(root))
        names = [workshop.MASTER, 'shader', workshop.SCENE, 'Battle/Textures/FieldLow/Field101',
                 'UI/BattleStage/utx_pict_stage_101', workshop.HOME + '1005', workshop.HOME + '900005',
                 'Home/Textures', 'Home/Link', *(workshop.voice('Japanese(JP)', n) for n in [1005, 900005])]
        for name in names:
            data = paths[name].read_bytes()
            if name != workshop.MASTER and not name.endswith('.pck'):
                data = workshop.wbtool.decrypt_bytes(data, workshop.KEY, seeds[name])
            out.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_DEFLATED)


if __name__ == '__main__':
    generate()
