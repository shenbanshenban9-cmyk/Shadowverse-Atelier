use crate::{validate_size, Error, Result};

macro_rules! formats {
    ($($name:ident = $id:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(i32)]
        pub enum TextureFormat { $($name = $id),+ }

        impl TryFrom<i32> for TextureFormat {
            type Error = Error;
            fn try_from(id: i32) -> Result<Self> {
                match id {
                    $($id => Ok(Self::$name),)+
                    _ => Err(Error::Format(id)),
                }
            }
        }
    };
}

formats! {
    Alpha8 = 1, Rgb24 = 3, Rgba32 = 4, Argb32 = 5, Dxt1 = 10, Dxt5 = 12, Bgra32 = 14,
    Bc7 = 25, Bc4 = 26, Bc5 = 27, Etc2Rgb = 45, Etc2Rgba8 = 47,
    Astc4x4 = 48, Astc5x5 = 49, Astc6x6 = 50, Astc8x8 = 51, Astc10x10 = 52, Astc12x12 = 53,
    AstcRgba4x4 = 54, AstcRgba5x5 = 55, AstcRgba6x6 = 56, AstcRgba8x8 = 57,
    AstcRgba10x10 = 58, AstcRgba12x12 = 59, R8 = 63,
}

impl TextureFormat {
    /// Block side and bytes per block, including single-texel formats.
    pub(crate) fn layout(self) -> (u32, u32) {
        use TextureFormat::*;
        match self {
            Alpha8 | R8 => (1, 1),
            Rgb24 => (1, 3),
            Rgba32 | Argb32 | Bgra32 => (1, 4),
            Dxt1 | Bc4 | Etc2Rgb => (4, 8),
            Dxt5 | Bc5 | Bc7 | Etc2Rgba8 | Astc4x4 | AstcRgba4x4 => (4, 16),
            Astc5x5 | AstcRgba5x5 => (5, 16),
            Astc6x6 | AstcRgba6x6 => (6, 16),
            Astc8x8 | AstcRgba8x8 => (8, 16),
            Astc10x10 | AstcRgba10x10 => (10, 16),
            Astc12x12 | AstcRgba12x12 => (12, 16),
        }
    }

    pub fn level_size(self, width: u32, height: u32) -> Result<usize> {
        validate_size(width, height)?;
        let (side, bytes) = self.layout();
        Ok((width.div_ceil(side) * height.div_ceil(side) * bytes) as usize)
    }
}
