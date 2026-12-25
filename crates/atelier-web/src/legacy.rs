use super::*;
use atelier_tex::{RgbaImage, TextureFormat};

pub fn migrate(ctx: &atelier_core::AtelierContext) -> Result<usize> {
    let dll = std::env::current_exe()?.with_file_name("legacy-bcn.dll");
    // The encoder is shipped alongside the Rust host and never selected by web content.
    let library = unsafe { libloading::Library::new(dll) }?;
    type Encoder = unsafe extern "C" fn(*const u32, *mut u64, u32, u32, i32);
    let encode: libloading::Symbol<'_, Encoder> = unsafe { library.get(b"atelier_legacy_bcn\0") }?;
    atelier_core::master_edits::migrate_legacy_exact(ctx, &|format, image: &RgbaImage| {
        ensure!(matches!(
            format,
            TextureFormat::Dxt1 | TextureFormat::Dxt5 | TextureFormat::Bc7
        ));
        let (width, height) = image.dimensions();
        ensure!(width % 4 == 0 && height % 4 == 0);
        let input = image
            .rows()
            .rev()
            .flat_map(|row| row.map(|p| u32::from_le_bytes(p.0)))
            .collect::<Vec<_>>();
        let size = format.level_size(width, height)?;
        let mut output = vec![0u64; size / 8];
        unsafe {
            encode(
                input.as_ptr(),
                output.as_mut_ptr(),
                width,
                height,
                format as i32,
            )
        };
        Ok(output.into_iter().flat_map(u64::to_ne_bytes).collect())
    })
}
