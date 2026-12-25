use atelier_tex::{header, resize_lanczos3, RgbaImage};
use std::{panic::catch_unwind, ptr, slice};

// All memory belongs to the caller. Zero requests a fallback in the host.
/// # Safety
/// Input and output must be disjoint buffers valid for len and cap bytes respectively.
#[no_mangle]
pub unsafe extern "C" fn preview_v1(
    input: *const u8,
    len: usize,
    out: *mut u8,
    cap: usize,
    w: u32,
    h: u32,
    width: u32,
    height: u32,
) -> usize {
    if input.is_null() || out.is_null() || len == 0 || len > atelier_tex::MAX_BYTES {
        return 0;
    }
    catch_unwind(|| {
        let bytes = unsafe { slice::from_raw_parts(input, len) };
        let data = if (w, h, width, height) == (0, 0, 0, 0) {
            header::trim_png(bytes).ok()?
        } else {
            if u64::from(w) * u64::from(h) != (len / 4) as u64 || !len.is_multiple_of(4) {
                return None;
            }
            let image = RgbaImage::from_raw(w, h, bytes.to_vec())?;
            resize_lanczos3(&image, width, height).ok()?.into_raw()
        };
        if data.len() > cap {
            return None;
        }
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), out, data.len());
        }
        Some(data.len())
    })
    .ok()
    .flatten()
    .unwrap_or(0)
}
