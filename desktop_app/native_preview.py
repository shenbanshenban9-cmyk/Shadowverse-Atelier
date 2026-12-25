"""Optional Rust pixel operations, with the original Pillow path as fallback."""
import ctypes as c
from pathlib import Path
from PIL import Image

try:
    _run = c.CDLL(str(Path(__file__).with_name('atelier_preview.dll'))).preview_v1
    _run.argtypes = [c.c_char_p, c.c_size_t, c.c_void_p, c.c_size_t] + [c.c_uint32]*4
    _run.restype = c.c_size_t
except (OSError, AttributeError):
    _run = None


def resize(image, size):
    if _run and image.mode == 'RGBA':
        data = image.tobytes()
        length = size[0]*size[1]*4
        result = c.create_string_buffer(length)
        if _run(data, len(data), result, length, *image.size, *size) == length:
            return Image.frombytes('RGBA', size, result.raw)
    return image.resize(size, Image.Resampling.LANCZOS)


def trim(data):
    if not _run or not isinstance(data, bytes) or not data.startswith(b'\x89PNG\r\n\x1a\n'):
        return None
    cap = min(32*1024*1024, len(data)*2 + 4096)
    result = c.create_string_buffer(cap)
    length = _run(data, len(data), result, cap, 0, 0, 0, 0)
    return result[:length] if length else None
