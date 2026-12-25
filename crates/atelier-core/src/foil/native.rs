//! Unity player shader data. All parsing and quad construction is portable.
use super::*;
use std::{collections::BTreeSet, ffi::CString};
mod layout;
pub use layout::*;
#[cfg(windows)]
mod d3d11;
#[cfg(windows)]
pub(super) use d3d11::render;

pub struct ShaderStage {
    pub dxbc: Vec<u8>,
    pub parameters: Vec<u8>,
    pub common: TreeValue,
}
pub struct ShaderPass {
    pub vertex: ShaderStage,
    pub pixel: ShaderStage,
    pub names: BTreeMap<i32, String>,
}

fn slice(data: &[u8], start: usize, len: usize) -> Result<&[u8]> {
    data.get(start..)
        .and_then(|s| s.get(..len))
        .context("着色器数据越界")
}
fn number(data: &[u8], offset: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(slice(data, offset, 4)?.try_into()?) as usize)
}
fn index(value: &TreeValue) -> Result<usize> {
    Ok(value.as_i64()?.try_into()?)
}
fn element(array: &TreeValue, i: usize) -> Result<&TreeValue> {
    array.array_elements()?.get(i).context("着色器数组索引越界")
}

struct Segments(Vec<Vec<u8>>);
impl Segments {
    fn decompress(shader: &TreeValue) -> Result<Self> {
        let platforms = shader.get("platforms")?.array_elements()?;
        let platform = platforms
            .iter()
            .position(|v| v.as_i64().ok() == Some(4))
            .context("缺少 D3D11 着色器平台")?;
        let array =
            |key| -> Result<_> { Ok(element(shader.get(key)?, platform)?.array_elements()?) };
        let offsets = array("offsets")?;
        let lengths = array("compressedLengths")?;
        let sizes = array("decompressedLengths")?;
        ensure!(
            !offsets.is_empty() && offsets.len() == lengths.len() && offsets.len() == sizes.len(),
            "着色器分段表无效"
        );
        let blob = shader.get("compressedBlob")?;
        let bytes = blob.optional("Array").unwrap_or(blob).bytes()?;
        let mut segments = Vec::new();
        let mut budget = 256usize << 20;
        for ((start, len), size) in offsets.iter().zip(lengths).zip(sizes) {
            let size = index(size)?;
            budget = budget.checked_sub(size).context("着色器解压数据过大")?;
            let compressed = slice(bytes, index(start)?, index(len)?)?;
            let mut output = vec![0; size];
            ensure!(
                lz4_flex::block::decompress_into(compressed, &mut output)? == size,
                "着色器分段长度错误"
            );
            segments.push(output);
        }
        Ok(Self(segments))
    }
    fn blob(&self, i: usize) -> Result<&[u8]> {
        let dir = self.0.first().context("缺少着色器目录")?;
        ensure!(
            i < number(dir, 0)? && i < (dir.len() - 4) / 12,
            "着色器程序索引超出范围"
        );
        let record = &dir[4 + i * 12..];
        let segment = self.0.get(number(record, 8)?).context("着色器分段不存在")?;
        slice(segment, number(record, 0)?, number(record, 4)?)
    }
}

pub fn bytecode(program: &[u8]) -> Result<&[u8]> {
    let magic = program
        .windows(4)
        .position(|w| w == b"DXBC")
        .context("着色器程序内缺少 DXBC")?;
    let data = &program[magic..];
    let size = number(data, 24)?;
    ensure!(size >= 32, "DXBC 程序长度无效");
    slice(data, 0, size)
}

fn select_stage(
    stage: &TreeValue,
    segments: &Segments,
    names: &TreeValue,
    keywords: &BTreeSet<String>,
) -> Result<ShaderStage> {
    let mut variants = Vec::new();
    let mut active = BTreeSet::new();
    for (g, group) in stage
        .get("m_PlayerSubPrograms")?
        .array_elements()?
        .iter()
        .enumerate()
    {
        for (i, entry) in group.array_elements()?.iter().enumerate() {
            if !matches!(entry.get("m_GpuProgramType")?.as_i64()?, 15..=18) {
                continue;
            }
            let indices = entry
                .get("m_KeywordIndices")?
                .array_elements()?
                .iter()
                .map(index)
                .collect::<Result<BTreeSet<_>>>()?;
            for &k in &indices {
                if keywords.contains(element(names, k)?.as_str()?) {
                    active.insert(k);
                }
            }
            variants.push((indices, entry, g, i));
        }
    }
    let (_, entry, g, i) = variants
        .into_iter()
        .find(|(keys, ..)| *keys == active)
        .context("找不到匹配的 Direct3D 着色器变体")?;
    let group = element(stage.get("m_ParameterBlobIndices")?, g)?;
    Ok(ShaderStage {
        dxbc: bytecode(segments.blob(index(entry.get("m_BlobIndex")?)?)?)?.to_vec(),
        parameters: segments.blob(index(element(group, i)?)?)?.to_vec(),
        common: stage.get("m_CommonParameters")?.clone(),
    })
}

pub fn shader_passes(bundle: &BundleArchive, material: &Material) -> Result<Vec<ShaderPass>> {
    let (fid, id) = ptr(material.tree.get("m_Shader")?)?;
    ensure!(fid > 0, "闪卡材质没有引用外部着色器");
    let cab = cab_id(bundle, external(&material.file, fid)?).context("着色器 CAB 不存在")?;
    let file = SerializedFile::parse(&bundle.files[cab].data)?;
    ensure!(
        file.objects()
            .get(&id)
            .is_some_and(|o| o.class_id == ClassId::SHADER),
        "找不到闪卡着色器"
    );
    let shader = file.read_tree(id)?;
    parse_passes(
        &shader,
        &preview::keywords(&material.tree)?.unwrap_or_default(),
    )
}

fn parse_passes(shader: &TreeValue, keywords: &BTreeSet<String>) -> Result<Vec<ShaderPass>> {
    let segments = Segments::decompress(shader)?;
    let parsed = shader.get("m_ParsedForm")?;
    let names = parsed.get("m_KeywordNames")?;
    let passes = element(parsed.get("m_SubShaders")?, 0)?
        .get("m_Passes")?
        .array_elements()?;
    ensure!(!passes.is_empty(), "缺少着色器 Pass");
    passes
        .iter()
        .map(|pass| {
            let stage = |key| select_stage(pass.get(key)?, &segments, names, keywords);
            let mut indices = BTreeMap::new();
            for pair in pass.get("m_NameIndices")?.array_elements()? {
                indices.insert(
                    pair.get("second")?.as_i64()?.try_into()?,
                    pair.get("first")?.as_str()?.to_owned(),
                );
            }
            Ok(ShaderPass {
                vertex: stage("progVertex")?,
                pixel: stage("progFragment")?,
                names: indices,
            })
        })
        .collect()
}

#[derive(Debug)]
pub struct InputElement {
    pub semantic: CString,
    pub index: u32,
    pub format: i32,
}

pub fn input_signature(dxbc: &[u8]) -> Result<Vec<InputElement>> {
    let data = bytecode(dxbc)?;
    let count = number(data, 28)?;
    ensure!(count <= (data.len() - 32) / 4, "DXBC 块目录越界");
    for i in 0..count {
        let off = number(data, 32 + 4 * i)?;
        let header = slice(data, off, 8)?;
        if &header[..4] != b"ISGN" {
            continue;
        }
        let sig = slice(data, off + 8, number(header, 4)?)?;
        let n = number(sig, 0)?;
        let start = number(sig, 4)?;
        ensure!(
            (1..=32).contains(&n) && start >= 8,
            "ISGN 输入数量或偏移无效"
        );
        return slice(sig, start, n * 24)?
            .as_chunks::<24>()
            .0
            .iter()
            .map(|entry| {
                let name = sig.get(number(entry, 0)?..).context("ISGN 语义越界")?;
                let semantic = std::ffi::CStr::from_bytes_until_nul(name)?.to_owned();
                let format = match number(entry, 12)? {
                    1 => 3,
                    2 => 4,
                    3 => 2,
                    _ => anyhow::bail!("未知 DXBC 输入类型"),
                };
                Ok(InputElement {
                    semantic,
                    index: number(entry, 4)? as u32,
                    format,
                })
            })
            .collect();
    }
    anyhow::bail!("顶点着色器缺少 ISGN")
}

pub fn quad_vertices(inputs: &[InputElement]) -> Vec<f32> {
    let mut vertices = Vec::new();
    for (x, y, u, v) in [
        // Unity UVs begin at the bottom. Upload texture rows in that order too.
        (-1., 1., 0., 1.),
        (1., 1., 1., 1.),
        (-1., -1., 0., 0.),
        (1., -1., 1., 0.),
    ] {
        for input in inputs {
            vertices.extend(match input.semantic.as_bytes() {
                b"POSITION" => [x, y, 0., 1.],
                b"TEXCOORD" if input.index == 0 => [u, v, 0., 0.],
                b"COLOR" => [1.; 4],
                _ => [0.; 4],
            });
        }
    }
    vertices
}

#[cfg(test)]
mod tests;
