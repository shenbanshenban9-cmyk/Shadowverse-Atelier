//! Embedded v22 TypeTrees. Array elements share immutable schema subtrees.
use crate::binary::{check, Reader, Writer, MAX_DATA, MAX_NAME};
use crate::{strings::common_string, Error, Result};
use std::sync::Arc;

const MAX_DEPTH: usize = 128;
const MAX_VALUES: usize = 1_000_000;
pub(crate) type ReferenceTypes = std::collections::HashMap<[String; 3], TypeNode>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeNode {
    pub type_name: Arc<str>,
    pub name: Arc<str>,
    pub size: i32,
    pub flags: u32,
    pub level: u8,
    pub children: Arc<[TypeNode]>,
}
impl TypeNode {
    pub fn is_aligned(&self) -> bool {
        self.flags & 0x4000 != 0
    }
    fn item(&self) -> Result<&TypeNode> {
        match self.children.as_ref() {
            [_, item] => Ok(item),
            _ => Err(Error::Invalid("array schema")),
        }
    }
    fn is_byte(&self) -> bool {
        self.children.is_empty() && self.size == 1 && !self.is_aligned()
    }
}

pub fn parse_schema(input: &[u8], node_count: usize, string_bytes: usize) -> Result<TypeNode> {
    schema(
        &mut Reader::new(input),
        node_count,
        string_bytes,
        &mut SchemaBudget::default(),
    )
}

#[derive(Default)]
pub(crate) struct SchemaBudget {
    nodes: usize,
    names: usize,
}
impl SchemaBudget {
    fn name(&mut self, strings: &[u8], offset: u32) -> Result<Arc<str>> {
        let name = if offset & 0x8000_0000 != 0 {
            common_string(offset & 0x7fff_ffff).ok_or(Error::Invalid("unknown common string"))?
        } else {
            let start = offset as usize;
            Reader::new(strings.get(start..).ok_or(Error::Bounds(start))?).cstr()?
        };
        self.names = check(self.names + name.len(), 32 << 20, "schema names")?;
        Ok(name.into())
    }
}

pub(crate) fn schema(
    input: &mut Reader<'_>,
    count: usize,
    size: usize,
    budget: &mut SchemaBudget,
) -> Result<TypeNode> {
    check(count, 100_000, "schema nodes")?;
    check(size, 16 << 20, "schema strings")?;
    budget.nodes = check(budget.nodes + count, MAX_VALUES, "total schema nodes")?;
    let records = input.take(count * 32)?;
    let strings = input.take(size)?;
    // Assemble in reverse preorder, consuming the complete child list at each level.
    let mut stack: Vec<TypeNode> = Vec::new();
    for record in records.as_chunks::<32>().0.iter().rev() {
        let mut r = Reader::new(record);
        let level = r.take(4)?[2];
        check(level.into(), MAX_DEPTH, "schema depth")?;
        let type_name = budget.name(strings, r.int()? as u32)?;
        let name = budget.name(strings, r.int()? as u32)?;
        let size = r.int()?;
        r.take(4)?;
        let flags = r.int()? as u32;
        let mut children = Vec::new();
        while let Some(child) = stack.last() {
            if child.level <= level {
                break;
            }
            if child.level != level + 1 {
                return Err(Error::Invalid("skipped schema level"));
            }
            children.push(stack.pop().ok_or(Error::Invalid("schema child"))?);
        }
        stack.push(TypeNode {
            type_name,
            name,
            size,
            flags,
            level,
            children: children.into(),
        });
    }
    let root = stack.pop().ok_or(Error::Invalid("empty schema"))?;
    if root.level != 0 || !stack.is_empty() {
        return Err(Error::Invalid("schema root"));
    }
    Ok(root)
}

#[derive(Debug, Clone)]
pub struct TreeValue {
    node: TypeNode,
    raw: Option<Vec<u8>>,
    children: Vec<TreeValue>,
}
impl TreeValue {
    pub fn node(&self) -> &TypeNode {
        &self.node
    }
    pub fn empty(node: &TypeNode) -> Result<Self> {
        Decoder::default().value(node, 0)
    }
    pub fn optional(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|v| v.node.name.as_ref() == name)
    }
    pub fn optional_mut(&mut self, name: &str) -> Option<&mut Self> {
        self.children
            .iter_mut()
            .find(|v| v.node.name.as_ref() == name)
    }
    pub fn get(&self, name: &str) -> Result<&Self> {
        self.optional(name).ok_or_else(|| Error::Field(name.into()))
    }
    pub fn get_mut(&mut self, name: &str) -> Result<&mut Self> {
        self.optional_mut(name)
            .ok_or_else(|| Error::Field(name.into()))
    }
    pub fn bytes(&self) -> Result<&[u8]> {
        self.raw.as_deref().ok_or(Error::Invalid("expected bytes"))
    }
    pub fn set_bytes(&mut self, data: impl AsRef<[u8]>) -> Result<()> {
        let data = data.as_ref();
        check(data.len(), MAX_DATA, "field bytes")?;
        if self.bytes()?.len() != data.len()
            && !matches!(
                self.node.type_name.as_ref(),
                "string" | "TypelessData" | "Array"
            )
        {
            return Err(Error::Invalid("fixed field length"));
        }
        self.raw = Some(data.to_vec());
        Ok(())
    }
    pub fn as_str(&self) -> Result<&str> {
        if self.node.type_name.as_ref() != "string" {
            return Err(Error::Invalid("expected string"));
        }
        Ok(std::str::from_utf8(self.bytes()?)?)
    }
    pub fn set_str(&mut self, value: &str) -> Result<()> {
        if self.node.type_name.as_ref() != "string" {
            return Err(Error::Invalid("expected string"));
        }
        self.set_bytes(value)
    }
    fn scalar(&self) -> Result<&[u8]> {
        if matches!(
            self.node.type_name.as_ref(),
            "string" | "TypelessData" | "Array"
        ) {
            return Err(Error::Invalid("expected scalar"));
        }
        self.bytes()
    }
    fn unsigned(&self) -> bool {
        matches!(
            self.node.type_name.as_ref(),
            "UInt8"
                | "UInt16"
                | "UInt32"
                | "UInt64"
                | "unsigned int"
                | "unsigned short"
                | "unsigned long long"
                | "bool"
                | "char"
                | "FileSize"
        )
    }
    pub fn as_i64(&self) -> Result<i64> {
        let data = self.scalar()?;
        if !matches!(data.len(), 1 | 2 | 4 | 8) {
            return Err(Error::Invalid("integer width"));
        }
        let sign = !self.unsigned() && data[data.len() - 1] & 128 != 0;
        let mut bytes = [if sign { 255 } else { 0 }; 8];
        bytes[..data.len()].copy_from_slice(data);
        if self.unsigned() {
            Ok(u64::from_le_bytes(bytes).try_into()?)
        } else {
            Ok(i64::from_le_bytes(bytes))
        }
    }
    pub fn set_i64(&mut self, value: i64) -> Result<()> {
        let n = self.scalar()?.len();
        if !matches!(n, 1 | 2 | 4 | 8) {
            return Err(Error::Invalid("integer width"));
        }
        let bits = n * 8;
        let fits = if self.unsigned() {
            (0..(1i128 << bits)).contains(&i128::from(value))
        } else {
            let hi = 1i128 << (bits - 1);
            (-hi..hi).contains(&i128::from(value))
        };
        if !fits {
            return Err(Error::Invalid("integer overflow"));
        }
        self.set_bytes(&value.to_le_bytes()[..n])
    }
    pub fn as_f32(&self) -> Result<f32> {
        Ok(f32::from_le_bytes(
            self.scalar()?
                .try_into()
                .map_err(|_| Error::Invalid("float width"))?,
        ))
    }
    pub fn set_f32(&mut self, value: f32) -> Result<()> {
        if !value.is_finite() || self.scalar()?.len() != 4 {
            return Err(Error::Invalid("float"));
        }
        self.set_bytes(value.to_le_bytes())
    }
    pub fn as_bool(&self) -> Result<bool> {
        Ok(self.as_i64()? != 0)
    }
    pub fn set_bool(&mut self, value: bool) -> Result<()> {
        self.set_i64(value.into())
    }
    pub fn empty_element(&self) -> Result<Self> {
        let array = if self.node.type_name.as_ref() == "Array" {
            self
        } else {
            self.get("Array")?
        };
        Self::empty(array.node.item()?)
    }
    pub fn array_elements(&self) -> Result<&[Self]> {
        let array = if self.node.type_name.as_ref() == "Array" {
            self
        } else {
            self.get("Array")?
        };
        if array.raw.is_some() {
            return Err(Error::Invalid("use bytes for byte array"));
        }
        Ok(&array.children)
    }
    pub fn array_elements_mut(&mut self) -> Result<&mut Vec<Self>> {
        let array = if self.node.type_name.as_ref() == "Array" {
            self
        } else {
            self.get_mut("Array")?
        };
        if array.raw.is_some() {
            return Err(Error::Invalid("use set_bytes for byte array"));
        }
        Ok(&mut array.children)
    }
}

// A missing input constructs defaults. Bound expanded values independently of the
// byte length, since many small or zero-size leaves can share a single schema.
#[derive(Default)]
struct Decoder<'a> {
    input: Option<Reader<'a>>,
    references: Option<&'a ReferenceTypes>,
    nodes: usize,
    bytes: usize,
}
impl<'a> Decoder<'a> {
    fn reference_schema(&self, fields: &[TreeValue]) -> Result<Option<&'a TypeNode>> {
        let ty = fields
            .iter()
            .find(|v| v.node.name.as_ref() == "type")
            .ok_or(Error::Invalid("missing managed reference descriptor"))?;
        let part = |name| -> Result<String> {
            let s = ty.get(name)?.as_str()?;
            check(s.len(), MAX_NAME, "managed type name")?;
            Ok(s.to_owned())
        };
        let class = part("class")?;
        if class.is_empty() {
            return Ok(None);
        }
        let key = [class, part("ns")?, part("asm")?];
        self.references
            .and_then(|refs| refs.get(&key))
            .map(Some)
            .ok_or(Error::Invalid("unknown managed reference type"))
    }
    fn length(&mut self, limit: usize) -> Result<usize> {
        match &mut self.input {
            Some(r) => r.count(limit),
            None => Ok(0),
        }
    }
    fn blob(&mut self, n: usize) -> Result<Vec<u8>> {
        self.bytes = check(self.bytes + n, MAX_DATA, "value bytes")?;
        match &mut self.input {
            Some(r) => Ok(r.take(n)?.to_vec()),
            None => Ok(vec![0; n]),
        }
    }
    fn value(&mut self, node: &TypeNode, depth: usize) -> Result<TreeValue> {
        check(depth, MAX_DEPTH, "value depth")?;
        self.nodes = check(self.nodes + 1, MAX_VALUES, "value nodes")?;
        let mut children = Vec::new();
        let raw = match node.type_name.as_ref() {
            "string" | "TypelessData" => {
                let n = self.length(MAX_DATA)?;
                Some(self.blob(n)?)
            }
            "Array" => {
                let item = node.item()?;
                if item.is_byte() {
                    let n = self.length(MAX_DATA)?;
                    Some(self.blob(n)?)
                } else {
                    let n = self.length(MAX_VALUES - self.nodes)?;
                    if let Some(input) = &self.input {
                        check(
                            n,
                            input.remaining() / item.size.max(1) as usize,
                            "array length",
                        )?;
                    }
                    for _ in 0..n {
                        children.push(self.value(item, depth + 1)?);
                    }
                    None
                }
            }
            _ if node.children.is_empty() => Some(self.blob(node.size.try_into()?)?),
            _ => {
                for child in node.children.iter() {
                    // The zero-sized data field is a placeholder. Its payload can itself
                    // contain PPtrs, so decode it using the same limits and input cursor.
                    if node.type_name.as_ref() == "ReferencedObject"
                        && child.type_name.as_ref() == "ReferencedObjectData"
                        && self.input.is_some()
                    {
                        if let Some(schema) = self.reference_schema(&children)? {
                            self.nodes = check(self.nodes + 1, MAX_VALUES, "value nodes")?;
                            children.push(TreeValue {
                                node: child.clone(),
                                raw: None,
                                children: vec![self.value(schema, depth + 2)?],
                            });
                            if child.is_aligned() {
                                if let Some(input) = &mut self.input {
                                    input.align(4)?;
                                }
                            }
                            continue;
                        }
                    }
                    children.push(self.value(child, depth + 1)?);
                }
                None
            }
        };
        if node.is_aligned() || node.type_name.as_ref() == "string" {
            if let Some(input) = &mut self.input {
                input.align(4)?;
            }
        }
        Ok(TreeValue {
            node: node.clone(),
            raw,
            children,
        })
    }
}

pub fn read_tree(schema: &TypeNode, raw: &[u8]) -> Result<TreeValue> {
    read_tree_with_refs(schema, raw, None)
}
pub(crate) fn read_tree_with_refs(
    schema: &TypeNode,
    raw: &[u8],
    references: Option<&ReferenceTypes>,
) -> Result<TreeValue> {
    check(raw.len(), MAX_DATA, "object length")?;
    let mut decoder = Decoder {
        input: Some(Reader::new(raw)),
        references,
        ..Default::default()
    };
    let value = decoder.value(schema, 0)?;
    if decoder.input.is_some_and(|r| r.remaining() != 0) {
        return Err(Error::Invalid("trailing object data"));
    }
    Ok(value)
}

pub fn write_tree(value: &TreeValue) -> Result<Vec<u8>> {
    fn write(v: &TreeValue, out: &mut Writer, depth: usize, nodes: &mut usize) -> Result<()> {
        check(depth, MAX_DEPTH, "value depth")?;
        *nodes = check(*nodes + 1, MAX_VALUES, "value nodes")?;
        let ty = v.node.type_name.as_ref();
        if matches!(ty, "string" | "TypelessData" | "Array") {
            out.count(v.raw.as_ref().map_or(v.children.len(), Vec::len))?;
        }
        if let Some(bytes) = &v.raw {
            out.push(bytes)?;
        } else if ty == "ReferencedObjectData" && v.node.children.is_empty() {
            let [payload] = v.children.as_slice() else {
                return Err(Error::Invalid("managed reference payload"));
            };
            write(payload, out, depth + 1, nodes)?;
        } else {
            let is_array = ty == "Array";
            if !is_array && v.children.len() != v.node.children.len() {
                return Err(Error::Invalid("field count"));
            }
            for (index, child) in v.children.iter().enumerate() {
                let expected = if is_array {
                    v.node.item()?
                } else {
                    &v.node.children[index]
                };
                if &child.node != expected {
                    return Err(Error::Invalid("child schema"));
                }
                write(child, out, depth + 1, nodes)?;
            }
        }
        if ty == "string" || v.node.is_aligned() {
            out.align(4)?;
        }
        Ok(())
    }
    let mut out = Writer::default();
    write(value, &mut out, 0, &mut 0)?;
    Ok(out.0)
}

pub type PPtr = (i32, i64);
fn pointer(v: &TreeValue) -> Result<Option<PPtr>> {
    match (v.optional("m_FileID"), v.optional("m_PathID")) {
        (Some(fid), Some(pid)) => Ok(Some((fid.as_i64()?.try_into()?, pid.as_i64()?))),
        _ => Ok(None),
    }
}

pub fn visit_pptrs_mut(
    value: &mut TreeValue,
    mut f: impl FnMut(i32, i64) -> Result<PPtr>,
) -> Result<()> {
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        if let Some((fid, pid)) = pointer(v)? {
            let (file, path) = f(fid, pid)?;
            v.get_mut("m_FileID")?.set_i64(file.into())?;
            v.get_mut("m_PathID")?.set_i64(path)?;
        } else {
            stack.extend(v.children.iter_mut().rev());
        }
    }
    Ok(())
}

pub fn collect_pptrs(value: &TreeValue) -> Result<Vec<PPtr>> {
    let mut result = Vec::new();
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        if let Some(ptr) = pointer(v)? {
            result.push(ptr);
        } else {
            stack.extend(v.children.iter().rev());
        }
    }
    Ok(result)
}
