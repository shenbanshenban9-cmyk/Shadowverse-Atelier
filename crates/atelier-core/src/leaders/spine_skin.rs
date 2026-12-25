//! Minimal Spine 4.2 binary reader to append an empty "JP" skin when missing.
//! Game clients such as LeaderSkinSpineObject.SetIsEnglish call Skeleton.SetSkin("JP")
//! and throw ArgumentException on CN-exclusive / nostalgia skeletons without it.
use anyhow::{bail, ensure, Result};

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
    strings: usize,
}
impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self {
            b,
            p: 0,
            strings: 0,
        }
    }
    fn u8(&mut self) -> Result<u8> {
        let v = *self
            .b
            .get(self.p)
            .ok_or_else(|| anyhow::anyhow!("skel eof"))?;
        self.p += 1;
        Ok(v)
    }
    fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    fn skip(&mut self, n: usize) -> Result<()> {
        let end = self
            .p
            .checked_add(n)
            .ok_or_else(|| anyhow::anyhow!("skel overflow"))?;
        ensure!(end <= self.b.len(), "skel eof");
        self.p = end;
        Ok(())
    }
    fn varint(&mut self) -> Result<usize> {
        let mut r = 0u32;
        let mut shift = 0;
        loop {
            let byte = self.u8()?;
            r |= ((byte & 0x7f) as u32) << shift;
            if byte & 0x80 == 0 {
                return Ok(r as usize);
            }
            shift += 7;
            ensure!(shift < 35, "skel bad varint");
        }
    }
    fn str_raw(&mut self) -> Result<Option<&'a str>> {
        let n = self.varint()?;
        if n == 0 {
            return Ok(None);
        }
        let n = n - 1;
        let s = self
            .b
            .get(self.p..self.p + n)
            .ok_or_else(|| anyhow::anyhow!("skel eof str"))?;
        self.p += n;
        Ok(Some(std::str::from_utf8(s)?))
    }
    fn str_ref(&mut self) -> Result<()> {
        let i = self.varint()?;
        ensure!(i <= self.strings, "skel bad str_ref");
        Ok(())
    }
    fn skip_varint_array(&mut self) -> Result<()> {
        let n = self.varint()?;
        for _ in 0..n {
            self.varint()?;
        }
        Ok(())
    }
    fn skip_seq(&mut self) -> Result<()> {
        self.varint()?; // id
        self.varint()?; // start
        self.varint()?; // digits
        self.varint()?; // setupIndex
        Ok(())
    }
    fn skip_vertices(&mut self, weighted: bool) -> Result<(usize, usize)> {
        let vc = self.varint()?;
        let len = vc << 1;
        if !weighted {
            self.skip(len * 4)?;
        } else {
            for _ in 0..vc {
                let bc = self.varint()?;
                for _ in 0..bc {
                    self.varint()?;
                    self.skip(12)?; // x, y, weight
                }
            }
        }
        Ok((vc, len))
    }
    fn skip_skin(&mut self, default_skin: bool, nonessential: bool) -> Result<Option<&'a str>> {
        let (name, slot_count) = if default_skin {
            let h = self.varint()?;
            if h == 0 {
                return Ok(None);
            }
            (None, h)
        } else {
            let name = self.str_raw()?;
            if nonessential {
                self.skip(4)?; // color
            }
            self.skip_varint_array()?; // bones
            self.skip_varint_array()?; // ik
            self.skip_varint_array()?; // transform
            self.skip_varint_array()?; // path
            self.skip_varint_array()?; // physics
            (name, self.varint()?)
        };
        for _ in 0..slot_count {
            self.varint()?; // slotIndex
            let att_count = self.varint()?;
            for _ in 0..att_count {
                self.str_ref()?; // placeholder name
                let flags = self.u8()?;
                if flags & 8 != 0 {
                    self.str_ref()?; // attachment name
                }
                match flags & 7 {
                    0 => {
                        // Region
                        if flags & 16 != 0 {
                            self.str_ref()?;
                        }
                        if flags & 32 != 0 {
                            self.skip(4)?;
                        }
                        if flags & 64 != 0 {
                            self.skip_seq()?;
                        }
                        if flags & 128 != 0 {
                            self.skip(4)?;
                        }
                        self.skip(24)?; // x, y, scaleX, scaleY, width, height
                    }
                    1 => {
                        // BoundingBox
                        self.skip_vertices(flags & 16 != 0)?;
                        if nonessential {
                            self.skip(4)?;
                        }
                    }
                    2 => {
                        // Mesh
                        if flags & 16 != 0 {
                            self.str_ref()?;
                        }
                        if flags & 32 != 0 {
                            self.skip(4)?;
                        }
                        if flags & 64 != 0 {
                            self.skip_seq()?;
                        }
                        let hull = self.varint()?;
                        let (_, len) = self.skip_vertices(flags & 128 != 0)?;
                        self.skip(len * 4)?; // regionUVs
                        let tri_len = (len - hull - 2) * 3;
                        for _ in 0..tri_len {
                            self.varint()?;
                        }
                        if nonessential {
                            self.skip_varint_array()?; // edges
                            self.skip(8)?; // width, height
                        }
                    }
                    3 => {
                        // LinkedMesh
                        if flags & 16 != 0 {
                            self.str_ref()?;
                        }
                        if flags & 32 != 0 {
                            self.skip(4)?;
                        }
                        if flags & 64 != 0 {
                            self.skip_seq()?;
                        }
                        self.varint()?; // skinIndex
                        self.str_ref()?; // parent
                        if nonessential {
                            self.skip(8)?;
                        }
                    }
                    4 => {
                        // Path
                        let (_, len) = self.skip_vertices(flags & 64 != 0)?;
                        self.skip((len / 6) * 4)?;
                        if nonessential {
                            self.skip(4)?;
                        }
                    }
                    5 => {
                        // Point
                        self.skip(12)?; // rotation, x, y
                        if nonessential {
                            self.skip(4)?;
                        }
                    }
                    6 => {
                        // Clipping
                        self.varint()?; // endSlot
                        self.skip_vertices(flags & 16 != 0)?;
                        if nonessential {
                            self.skip(4)?;
                        }
                    }
                    t => bail!("skel unknown attachment type {t}"),
                }
            }
        }
        Ok(name)
    }
}

fn encode_varint(mut v: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

/// If `bytes` is a Spine 4.2 binary skeleton without a `"JP"` skin, append an empty
/// `"JP"` skin at the end of the non-default skins array (preserving all existing skin
/// indices used by LinkedMesh). Returns `Ok(None)` if `"JP"` already exists or version != 4.2.
pub fn ensure_jp_skin(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut r = Reader::new(bytes);
    r.skip(8)?; // hash u64
    let Some(ver) = r.str_raw()? else {
        return Ok(None);
    };
    if !ver.starts_with("4.2") {
        return Ok(None);
    }
    r.skip(20)?; // x, y, width, height, referenceScale
    let nonessential = r.bool()?;
    if nonessential {
        r.skip(4)?; // fps
        let _ = r.str_raw()?; // images
        let _ = r.str_raw()?; // audio
    }
    let sc = r.varint()?;
    r.strings = sc;
    for _ in 0..sc {
        let _ = r.str_raw()?;
    }
    // Bones
    let bc = r.varint()?;
    for i in 0..bc {
        let _ = r.str_raw()?;
        if i != 0 {
            r.varint()?;
        }
        r.skip(34)?; // rot, x, y, scaleX, scaleY, shearX, shearY, length (32) + inherit (1) + skinRequired (1)
        if nonessential {
            r.skip(4)?;
            let _ = r.str_raw()?;
            r.skip(1)?;
        }
    }
    // Slots
    let slot_count = r.varint()?;
    for _ in 0..slot_count {
        let _ = r.str_raw()?;
        r.varint()?; // bone
        r.skip(8)?; // color, darkColor
        r.str_ref()?; // attachmentName
        r.varint()?; // blendMode
        if nonessential {
            r.skip(1)?;
        }
    }
    // IK constraints
    let ik_count = r.varint()?;
    for _ in 0..ik_count {
        let _ = r.str_raw()?;
        r.varint()?; // order
        let n = r.varint()?;
        for _ in 0..n {
            r.varint()?;
        }
        r.varint()?; // target
        let flags = r.u8()?;
        if flags & 32 != 0 && flags & 64 != 0 {
            r.skip(4)?;
        }
        if flags & 128 != 0 {
            r.skip(4)?;
        }
    }
    // Transform constraints
    let tc_count = r.varint()?;
    for _ in 0..tc_count {
        let _ = r.str_raw()?;
        r.varint()?; // order
        let n = r.varint()?;
        for _ in 0..n {
            r.varint()?;
        }
        r.varint()?; // target
        let f1 = r.u8()?;
        if f1 & 8 != 0 {
            r.skip(4)?;
        }
        if f1 & 16 != 0 {
            r.skip(4)?;
        }
        if f1 & 32 != 0 {
            r.skip(4)?;
        }
        if f1 & 64 != 0 {
            r.skip(4)?;
        }
        if f1 & 128 != 0 {
            r.skip(4)?;
        }
        let f2 = r.u8()?;
        if f2 & 1 != 0 {
            r.skip(4)?;
        }
        if f2 & 2 != 0 {
            r.skip(4)?;
        }
        if f2 & 4 != 0 {
            r.skip(4)?;
        }
        if f2 & 8 != 0 {
            r.skip(4)?;
        }
        if f2 & 16 != 0 {
            r.skip(4)?;
        }
        if f2 & 32 != 0 {
            r.skip(4)?;
        }
        if f2 & 64 != 0 {
            r.skip(4)?;
        }
    }
    // Path constraints
    let pc_count = r.varint()?;
    for _ in 0..pc_count {
        let _ = r.str_raw()?;
        r.varint()?; // order
        r.skip(1)?; // skinRequired
        let n = r.varint()?;
        for _ in 0..n {
            r.varint()?;
        }
        r.varint()?; // target slot
        let flags = r.u8()?;
        if flags & 128 != 0 {
            r.skip(4)?;
        }
        r.skip(20)?; // position, spacing, mixRotate, mixX, mixY
    }
    // Physics constraints
    let ph_count = r.varint()?;
    for _ in 0..ph_count {
        let _ = r.str_raw()?;
        r.varint()?; // order
        r.varint()?; // bone
        let f1 = r.u8()?;
        if f1 & 2 != 0 {
            r.skip(4)?;
        }
        if f1 & 4 != 0 {
            r.skip(4)?;
        }
        if f1 & 8 != 0 {
            r.skip(4)?;
        }
        if f1 & 16 != 0 {
            r.skip(4)?;
        }
        if f1 & 32 != 0 {
            r.skip(4)?;
        }
        if f1 & 64 != 0 {
            r.skip(4)?;
        }
        r.skip(13)?; // step(1) + inertia(4) + strength(4) + damping(4)
        if f1 & 128 != 0 {
            r.skip(4)?;
        }
        r.skip(8)?; // wind(4) + gravity(4)
        let f2 = r.u8()?;
        if f2 & 128 != 0 {
            r.skip(4)?;
        }
    }
    // Default skin
    r.skip_skin(true, nonessential)?;
    // Non-default skins array
    let count_start = r.p;
    let skin_count = r.varint()?;
    let count_end = r.p;
    for _ in 0..skin_count {
        if r.skip_skin(false, nonessential)? == Some("JP") {
            return Ok(None);
        }
    }
    let insert_pos = r.p;
    let mut out = Vec::with_capacity(bytes.len() + 16);
    out.extend_from_slice(&bytes[..count_start]);
    encode_varint(skin_count + 1, &mut out);
    out.extend_from_slice(&bytes[count_end..insert_pos]);
    // Empty "JP" skin: name "JP", optional color (0), 0 bones/ik/transform/path/physics/slots.
    out.extend_from_slice(&[0x03, b'J', b'P']);
    if nonessential {
        out.extend_from_slice(&[0, 0, 0, 0]);
    }
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&bytes[insert_pos..]);
    Ok(Some(out))
}
