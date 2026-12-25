//! Unity 202012090 player parameter records, supplemented by shared stage metadata.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct Field {
    pub offset: usize,
    pub kind: i32,
    pub rows: usize,
    pub columns: usize,
    pub array: i32,
}
#[derive(Debug, Default)]
pub struct BufferLayout {
    pub size: usize,
    pub fields: BTreeMap<String, Field>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Binding {
    Buffer {
        kind: i32,
        slot: i32,
        array: i32,
    },
    Resource {
        kind: i32,
        slot: i32,
        sampler: i32,
        dimension: i32,
    },
}
#[derive(Debug, Default)]
pub struct Layout {
    pub buffers: BTreeMap<String, BufferLayout>,
    pub bindings: BTreeMap<String, Binding>,
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn integer(&mut self) -> Result<i32> {
        let (value, tail) = self
            .0
            .split_first_chunk::<4>()
            .context("着色器参数记录不完整")?;
        self.0 = tail;
        Ok(i32::from_le_bytes(*value))
    }
    fn size(&mut self) -> Result<usize> {
        Ok(self.integer()?.try_into()?)
    }
    fn string(&mut self) -> Result<String> {
        let n = self.size()?;
        let (bytes, tail) = self
            .0
            .split_at_checked(n.next_multiple_of(4))
            .context("无效的着色器参数名称")?;
        self.0 = tail;
        Ok(std::str::from_utf8(&bytes[..n])?.into())
    }
}

pub fn parameter_layout(data: &[u8]) -> Result<Layout> {
    let mut r = Reader(data);
    ensure!(r.integer()? == 202012090, "未知的着色器参数布局");
    let count = r.size()?;
    ensure!(count >= 1, "无效的常量缓冲数量");
    for _ in 0..4 {
        ensure!(r.integer()? == 0, "未知的着色器参数头");
    }
    let mut layout = Layout::default();
    // Last record is the global resource table.
    for _ in 1..count {
        let name = r.string()?;
        let size = r.size()?;
        let mut fields = BTreeMap::new();
        for _ in 0..r.size()? {
            let field = r.string()?;
            let kind = r.integer()?;
            let rows = r.size()?;
            let columns = r.size()?;
            let array = r.integer()?;
            r.integer()?;
            fields.insert(
                field,
                Field {
                    offset: r.size()?,
                    kind,
                    rows,
                    columns,
                    array,
                },
            );
        }
        ensure!(r.integer()? == 0, "暂未支持结构化着色器常量");
        layout.buffers.insert(name, BufferLayout { size, fields });
    }
    for _ in 0..r.size()? {
        let name = r.string()?;
        let kind = r.integer()?;
        let slot = r.integer()?;
        let binding = if layout.buffers.contains_key(&name) {
            Binding::Buffer {
                kind,
                slot,
                array: r.integer()?,
            }
        } else {
            Binding::Resource {
                kind,
                slot,
                sampler: r.integer()?,
                dimension: r.integer()?,
            }
        };
        layout.bindings.insert(name, binding);
    }
    ensure!(r.0.is_empty(), "着色器参数记录未读完");
    Ok(layout)
}

pub fn stage_bindings(
    blob: &[u8],
    common: &TreeValue,
    names: &BTreeMap<i32, String>,
) -> Result<Layout> {
    let mut layout = parameter_layout(blob)?;
    let int = |v: &TreeValue, key: &str| -> Result<i32> { Ok(v.get(key)?.as_i64()?.try_into()?) };
    let name = |v: &TreeValue| -> Result<String> {
        names
            .get(&int(v, "m_NameIndex")?)
            .cloned()
            .context("着色器名称索引越界")
    };
    for buffer in common.get("m_ConstantBuffers")?.array_elements()? {
        let dest = layout.buffers.entry(name(buffer)?).or_default();
        dest.size = dest.size.max(index(buffer.get("m_Size")?)?);
        for key in ["m_VectorParams", "m_MatrixParams"] {
            for v in buffer.get(key)?.array_elements()? {
                let (rows, columns) = if key == "m_VectorParams" {
                    (1, index(v.get("m_Dim")?)?)
                } else {
                    (index(v.get("m_RowCount")?)?, 4)
                };
                dest.fields.entry(name(v)?).or_insert(Field {
                    offset: index(v.get("m_Index")?)?,
                    kind: int(v, "m_Type")?,
                    rows,
                    columns,
                    array: int(v, "m_ArraySize")?,
                });
            }
        }
    }
    for bind in common.get("m_ConstantBufferBindings")?.array_elements()? {
        layout
            .bindings
            .entry(name(bind)?)
            .or_insert(Binding::Buffer {
                kind: 1,
                slot: int(bind, "m_Index")?,
                array: int(bind, "m_ArraySize")?,
            });
    }
    Ok(layout)
}

pub struct Constants {
    pub data: Vec<u8>,
    time: Option<usize>,
}
impl Constants {
    pub fn new(layout: &BufferLayout, values: &BTreeMap<String, Vec<f32>>) -> Result<Self> {
        ensure!((1..=65536).contains(&layout.size), "无效的常量缓冲大小");
        let mut data = vec![0; layout.size.next_multiple_of(16)];
        let identity: [f32; 16] = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        for (name, f) in &layout.fields {
            let value = match name.as_str() {
                "unity_ObjectToWorld" | "unity_MatrixVP" | "unity_WorldToObject" => &identity[..],
                _ => match values.get(name) {
                    Some(v) => v.as_slice(),
                    None => continue,
                },
            };
            let n = f
                .rows
                .checked_mul(f.columns)
                .context("着色器常量维度越界")?;
            let floats = value.get(..n).context("着色器常量维度不匹配")?;
            let dest = data
                .get_mut(f.offset..)
                .and_then(|v| v.get_mut(..n * 4))
                .context("着色器常量偏移越界")?;
            write(dest, floats);
        }
        let time = layout.fields.get("_Time").map(|f| f.offset);
        if let Some(offset) = time {
            ensure!(offset <= data.len() - 16, "_Time 偏移越界");
        }
        Ok(Self { data, time })
    }
    pub fn update_time(&mut self, t: f32) {
        if let Some(offset) = self.time {
            write(&mut self.data[offset..], &[t / 20., t, t * 2., t * 3.]);
        }
    }
}
fn write(dest: &mut [u8], values: &[f32]) {
    for (chunk, value) in dest.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        chunk.copy_from_slice(&value.to_le_bytes());
    }
}
