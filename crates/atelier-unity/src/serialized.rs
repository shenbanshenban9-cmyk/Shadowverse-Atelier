//! SerializedFile v22. Preserve opaque type hashes, external records and user data.
use crate::binary::{check, disjoint, span, Reader, Writer, MAX_COUNT, MAX_DATA, MAX_NAME};
use crate::type_tree::{self, PPtr, SchemaBudget, TreeValue, TypeNode};
use crate::{Error, Result};
use std::collections::{BTreeMap, HashMap};

const HEADER: usize = 48;
pub(crate) const MAX_OBJECTS: usize = 1_000_000;

pub struct ClassId;
impl ClassId {
    pub const GAME_OBJECT: i32 = 1;
    pub const TRANSFORM: i32 = 4;
    pub const MATERIAL: i32 = 21;
    pub const MESH_RENDERER: i32 = 23;
    pub const TEXTURE_2D: i32 = 28;
    pub const MESH: i32 = 43;
    pub const SHADER: i32 = 48;
    pub const TEXT_ASSET: i32 = 49;
    pub const CUBEMAP: i32 = 89;
    pub const RENDER_SETTINGS: i32 = 104;
    pub const MONO_BEHAVIOUR: i32 = 114;
    pub const MONO_SCRIPT: i32 = 115;
    pub const SKINNED_MESH_RENDERER: i32 = 137;
    pub const ASSET_BUNDLE: i32 = 142;
    pub const PARTICLE_SYSTEM_RENDERER: i32 = 199;
}

#[derive(Debug, Clone)]
pub struct SerializedType {
    pub class_id: i32,
    pub schema: Option<TypeNode>,
    pub record: Vec<u8>,
    pub dependency_offset: Option<usize>,
}
impl SerializedType {
    fn header(
        r: &mut Reader<'_>,
        trees: bool,
        reference: bool,
        budget: &mut SchemaBudget,
    ) -> Result<(i32, Option<TypeNode>)> {
        let class_id = r.int()?;
        r.take(1)?;
        let script = i16::from_le_bytes(r.bytes()?);
        if class_id == ClassId::MONO_BEHAVIOUR || (reference && script >= 0) {
            r.take(16)?;
        }
        r.take(16)?;
        let schema = if trees {
            let nodes = r.count(100_000)?;
            let size = r.count(16 << 20)?;
            Some(type_tree::schema(r, nodes, size, budget)?)
        } else {
            None
        };
        Ok((class_id, schema))
    }
    fn read(
        data: &[u8],
        r: &mut Reader<'_>,
        trees: bool,
        budget: &mut SchemaBudget,
    ) -> Result<Self> {
        let start = r.pos;
        let (class_id, schema) = Self::header(r, trees, false, budget)?;
        let dependency_offset = if trees {
            let deps = r.count(MAX_COUNT)?;
            let offset = r.pos - start;
            r.take(deps * 4)?;
            Some(offset)
        } else {
            None
        };
        Ok(Self {
            class_id,
            schema,
            record: data[start..r.pos].to_vec(),
            dependency_offset,
        })
    }
    // Script and dependency indices are file-local, not part of the schema identity.
    fn identity(&self) -> (&[u8], &[u8]) {
        let end = self.dependency_offset.unwrap_or(self.record.len());
        (&self.record[..5], &self.record[7..end])
    }
    pub(crate) fn remap(
        &self,
        owner: &SerializedFile,
        mut script_index: impl FnMut(usize) -> Result<usize>,
        mut type_index: impl FnMut(usize) -> Result<usize>,
    ) -> Result<Self> {
        let mut result = self.clone();
        let record = &mut result.record;
        let script = i16::from_le_bytes([record[5], record[6]]);
        if script >= 0 {
            if script as usize >= owner.scripts.len() {
                return Err(Error::Invalid("script type index"));
            }
            let next = i16::try_from(script_index(script as usize)?)?;
            record[5..7].copy_from_slice(&next.to_le_bytes());
        }
        if let Some(offset) = self.dependency_offset {
            for dep in record[offset..].as_chunks_mut::<4>().0 {
                let index = usize::try_from(Reader::new(dep).int()?)?;
                if index >= owner.types.len() {
                    return Err(Error::Invalid("type dependency"));
                }
                dep.copy_from_slice(&i32::try_from(type_index(index)?)?.to_le_bytes());
            }
        }
        Ok(result)
    }
}

#[derive(Debug)]
pub struct Object {
    pub class_id: i32,
    pub type_index: usize,
    pub(crate) body: Vec<u8>,
}
#[derive(Debug)]
pub struct External {
    pub path: String,
    pub record: Vec<u8>,
}
fn external_path<'a>(r: &mut Reader<'a>) -> Result<&'a str> {
    r.cstr()?;
    r.take(20)?;
    r.cstr()
}

#[derive(Debug)]
pub struct SerializedFile {
    prefix: Vec<u8>,
    pub(crate) types: Vec<SerializedType>,
    pub(crate) objects: BTreeMap<i64, Object>,
    pub(crate) scripts: Vec<PPtr>,
    pub(crate) externals: Vec<External>,
    tail: Vec<u8>,
    pub(crate) ref_types: usize,
    ref_schemas: type_tree::ReferenceTypes,
}
impl SerializedFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_with_budget(data, &mut SchemaBudget::default())
    }
    pub(crate) fn parse_with_budget(data: &[u8], budget: &mut SchemaBudget) -> Result<Self> {
        check(data.len(), MAX_DATA, "serialized file")?;
        let mut header = Reader::new(data);
        header.take(8)?;
        if header.be32()? != 22 || header.take(8)?[4] != 0 {
            return Err(Error::Invalid("expected little-endian SerializedFile v22"));
        }
        let size = header.be32()? as usize;
        if header.be64()? != data.len() as u64 {
            return Err(Error::Invalid("serialized file length"));
        }
        let offset = check(header.be64()?.try_into()?, data.len(), "data offset")?;
        let end = span(HEADER, size, offset)?.end;
        let mut r = Reader::new(&data[..end]);
        r.take(HEADER)?;
        r.cstr()?;
        r.take(4)?;
        let trees = r.take(1)?[0] != 0;
        let prefix = data[..r.pos].to_vec();
        let mut types = Vec::new();
        for _ in 0..r.count(MAX_COUNT)? {
            types.push(SerializedType::read(data, &mut r, trees, budget)?);
        }
        let mut objects = BTreeMap::new();
        let mut ranges = Vec::new();
        for _ in 0..r.count(MAX_OBJECTS)? {
            r.align(4)?;
            let id = r.long()?;
            let start = usize::try_from(r.long()?)?;
            let len = r.count(MAX_DATA)?;
            let index = r.count(MAX_COUNT)?;
            let ty = types
                .get(index)
                .ok_or(Error::Invalid("object type index"))?;
            let range = span(start, len, data.len() - offset)?;
            if objects
                .insert(
                    id,
                    Object {
                        class_id: ty.class_id,
                        type_index: index,
                        body: Vec::new(),
                    },
                )
                .is_some()
            {
                return Err(Error::Invalid("duplicate PathID"));
            }
            ranges.push((id, range));
        }
        // Validate disjointness before copying any body, even for aliased input.
        disjoint(ranges.iter().map(|(_, range)| range.clone()).collect())?;
        for (id, range) in ranges {
            objects.get_mut(&id).ok_or(Error::Object(id))?.body = data[offset..][range].to_vec();
        }
        let mut scripts = Vec::new();
        for _ in 0..r.count(MAX_COUNT)? {
            let fid = r.int()?;
            r.align(4)?;
            scripts.push((fid, r.long()?));
        }
        let mut externals = Vec::new();
        for _ in 0..r.count(MAX_COUNT)? {
            let start = r.pos;
            let path = external_path(&mut r)?.to_owned();
            externals.push(External {
                path,
                record: data[start..r.pos].to_vec(),
            });
        }
        let tail = data[r.pos..end].to_vec();
        let ref_types = r.count(MAX_COUNT)?;
        // The v22 reference table follows externals. Retain the original tail for encoding.
        let mut ref_schemas = type_tree::ReferenceTypes::new();
        for _ in 0..ref_types {
            let (_, schema) = SerializedType::header(&mut r, trees, true, budget)?;
            if let Some(schema) = schema {
                let key = [
                    r.cstr()?.to_owned(),
                    r.cstr()?.to_owned(),
                    r.cstr()?.to_owned(),
                ];
                if ref_schemas.insert(key, schema).is_some() {
                    return Err(Error::Invalid("duplicate managed reference type"));
                }
            }
        }
        r.cstr()?;
        Ok(Self {
            prefix,
            types,
            objects,
            scripts,
            externals,
            tail,
            ref_types,
            ref_schemas,
        })
    }
    pub fn types(&self) -> &[SerializedType] {
        &self.types
    }
    pub fn objects(&self) -> &BTreeMap<i64, Object> {
        &self.objects
    }
    pub fn externals(&self) -> &[External] {
        &self.externals
    }
    pub fn script_references(&self) -> &[PPtr] {
        &self.scripts
    }
    pub fn raw_object(&self, path_id: i64) -> Result<&[u8]> {
        Ok(&self
            .objects
            .get(&path_id)
            .ok_or(Error::Object(path_id))?
            .body)
    }
    fn object_type(&self, id: i64) -> Result<&SerializedType> {
        let object = self.objects.get(&id).ok_or(Error::Object(id))?;
        self.types
            .get(object.type_index)
            .ok_or(Error::Invalid("object type"))
    }
    pub fn read_tree(&self, path_id: i64) -> Result<TreeValue> {
        let schema = self
            .object_type(path_id)?
            .schema
            .as_ref()
            .ok_or(Error::Invalid("missing embedded TypeTree"))?;
        type_tree::read_tree_with_refs(schema, self.raw_object(path_id)?, Some(&self.ref_schemas))
    }
    pub fn save_tree(&mut self, path_id: i64, value: &TreeValue) -> Result<()> {
        if self.object_type(path_id)?.schema.as_ref() != Some(value.node()) {
            return Err(Error::Invalid("incompatible TypeTree"));
        }
        self.set_raw_object(path_id, type_tree::write_tree(value)?)
    }
    pub fn set_raw_object(&mut self, path_id: i64, bytes: Vec<u8>) -> Result<()> {
        self.check_body_size(Some(path_id), bytes.len())?;
        self.objects
            .get_mut(&path_id)
            .ok_or(Error::Object(path_id))?
            .body = bytes;
        Ok(())
    }
    pub fn append_external(&mut self, record: &[u8]) -> Result<i32> {
        check(self.externals.len() + 1, MAX_COUNT, "external count")?;
        let mut input = Reader::new(record);
        let path = external_path(&mut input)?;
        if input.remaining() != 0 {
            return Err(Error::Invalid("trailing external data"));
        }
        self.externals.push(External {
            path: path.into(),
            record: record.into(),
        });
        Ok(self.externals.len() as i32)
    }
    /// Update CAB paths without discarding the external GUID, kind or asset name.
    pub fn rename_externals(&mut self, rename: impl Fn(&str) -> String) -> Result<()> {
        for ext in &mut self.externals {
            let path = rename(&ext.path);
            check(path.len(), MAX_NAME, "external path")?;
            if path.contains('\0') {
                return Err(Error::Invalid("external path"));
            }
            ext.record.truncate(ext.record.len() - ext.path.len() - 1);
            ext.record.extend_from_slice(path.as_bytes());
            ext.record.push(0);
            ext.path = path;
        }
        Ok(())
    }
    /// Keep a verified object closure with its original PathIDs and type table.
    pub fn retain_objects(&mut self, keep: impl Fn(i64) -> bool) {
        self.objects.retain(|&id, _| keep(id));
    }
    pub fn append_external_path(&mut self, path: &str) -> Result<i32> {
        check(path.len(), MAX_NAME, "external path")?;
        if path.contains('\0') {
            return Err(Error::Invalid("external path"));
        }
        let mut record = vec![0; 21];
        record.extend(path.as_bytes());
        record.push(0);
        self.append_external(&record)
    }
    pub(crate) fn compatible(&self, other: &Self) -> bool {
        self.prefix[HEADER..] == other.prefix[HEADER..]
    }
    pub(crate) fn empty_like(&self) -> Self {
        Self {
            prefix: self.prefix.clone(),
            types: vec![],
            objects: BTreeMap::new(),
            scripts: vec![],
            externals: vec![],
            tail: self.tail.clone(),
            ref_types: self.ref_types,
            ref_schemas: self.ref_schemas.clone(),
        }
    }
    /// The caller supplies the edited body, including any cross-file PPtr changes.
    pub fn append_object_from(
        &mut self,
        source: &Self,
        source_path_id: i64,
        new_body: Vec<u8>,
    ) -> Result<i64> {
        if !self.compatible(source) {
            return Err(Error::Invalid("incompatible serialized files"));
        }
        let source_type = source
            .objects
            .get(&source_path_id)
            .ok_or(Error::Object(source_path_id))?
            .type_index;
        let id = self.next_id(&new_body)?;
        let ty = &source.types[source_type];
        let type_index = match self
            .types
            .iter()
            .position(|t| t.identity() == ty.identity())
        {
            Some(index) => index,
            None => self.import_type(source, source_type, source_path_id, id)?,
        };
        self.objects.insert(
            id,
            Object {
                type_index,
                class_id: ty.class_id,
                body: new_body,
            },
        );
        Ok(id)
    }
    // Stage the dependency closure before changing the destination. Assign indices
    // when queuing a type so self references and cycles need no recursion.
    fn import_type(
        &mut self,
        source: &Self,
        root: usize,
        old_id: i64,
        new_id: i64,
    ) -> Result<usize> {
        let first = self.types.len();
        let mut indices: HashMap<_, _> = self
            .types
            .iter()
            .enumerate()
            .map(|(i, t)| (t.identity(), i))
            .collect();
        let mut pending = vec![root];
        indices.insert(source.types[root].identity(), first);
        let mut types = Vec::new();
        let mut scripts = self.scripts.clone();
        let mut script_ids: HashMap<_, _> = scripts
            .iter()
            .copied()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        let mut externals = Vec::new();
        let mut file_ids: HashMap<_, _> = self
            .externals
            .iter()
            .enumerate()
            .map(|(i, e)| (e.record.as_slice(), (i + 1) as i32))
            .collect();
        while types.len() < pending.len() {
            check(first + pending.len(), MAX_COUNT, "types")?;
            let ty = &source.types[pending[types.len()]];
            let imported = ty.remap(
                source,
                |i| {
                    let (fid, pid) = source.scripts[i];
                    let ptr = if pid == 0 {
                        (0, 0)
                    } else if fid == 0 {
                        if pid == old_id {
                            (0, new_id)
                        } else if self.objects.contains_key(&pid) {
                            (0, pid)
                        } else {
                            return Err(Error::Reference(fid, pid));
                        }
                    } else {
                        let index = usize::try_from(fid)?
                            .checked_sub(1)
                            .ok_or(Error::Reference(fid, pid))?;
                        let ext = source
                            .externals
                            .get(index)
                            .ok_or(Error::Reference(fid, pid))?;
                        let mapped = *file_ids.entry(&ext.record).or_insert_with(|| {
                            externals.push(External {
                                path: ext.path.clone(),
                                record: ext.record.clone(),
                            });
                            (self.externals.len() + externals.len()) as i32
                        });
                        check(mapped as usize, MAX_COUNT, "externals")?;
                        (mapped, pid)
                    };
                    Ok(*script_ids.entry(ptr).or_insert_with(|| {
                        scripts.push(ptr);
                        scripts.len() - 1
                    }))
                },
                |i| {
                    Ok(*indices
                        .entry(source.types[i].identity())
                        .or_insert_with(|| {
                            pending.push(i);
                            first + pending.len() - 1
                        }))
                },
            )?;
            types.push(imported);
        }
        self.types.extend(types);
        self.scripts = scripts;
        self.externals.extend(externals);
        Ok(first)
    }
    pub fn clone_object(&mut self, source_path_id: i64, new_body: Vec<u8>) -> Result<i64> {
        let id = self.next_id(&new_body)?;
        let source = self
            .objects
            .get(&source_path_id)
            .ok_or(Error::Object(source_path_id))?;
        self.objects.insert(
            id,
            Object {
                class_id: source.class_id,
                type_index: source.type_index,
                body: new_body,
            },
        );
        Ok(id)
    }
    fn check_body_size(&self, replacing: Option<i64>, length: usize) -> Result<()> {
        let mut total = check(length, MAX_DATA, "object body")?;
        for (&id, obj) in &self.objects {
            if replacing != Some(id) {
                total = span(total, obj.body.len(), MAX_DATA)?.end;
            }
        }
        Ok(())
    }
    fn next_id(&self, body: &[u8]) -> Result<i64> {
        self.check_body_size(None, body.len())?;
        check(self.objects.len() + 1, MAX_OBJECTS, "objects")?;
        let mut id = 2;
        while self.objects.contains_key(&id) {
            id += 1;
        }
        Ok(id)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut meta = Writer(self.prefix.clone());
        meta.count(check(self.types.len(), MAX_COUNT, "types")?)?;
        for ty in &self.types {
            meta.push(&ty.record)?;
        }
        meta.count(check(self.objects.len(), MAX_OBJECTS, "objects")?)?;
        // BTreeMap enforces signed PathID order for both the table and body.
        let mut length = 0usize;
        for (id, object) in &self.objects {
            meta.align(4)?;
            length = length.next_multiple_of(8);
            meta.push(&id.to_le_bytes())?;
            meta.push(&(length as u64).to_le_bytes())?;
            meta.count(object.body.len())?;
            meta.count(object.type_index)?;
            length = span(length, object.body.len(), MAX_DATA)?.end;
        }
        meta.count(check(self.scripts.len(), MAX_COUNT, "scripts")?)?;
        for (fid, pid) in &self.scripts {
            meta.push(&fid.to_le_bytes())?;
            meta.align(4)?;
            meta.push(&pid.to_le_bytes())?;
        }
        meta.count(check(self.externals.len(), MAX_COUNT, "externals")?)?;
        for ext in &self.externals {
            meta.push(&ext.record)?;
        }
        meta.push(&self.tail)?;
        let size = (meta.0.len() - HEADER) as u32;
        meta.align(16)?;
        let offset = meta.0.len();
        let total = span(offset, length, MAX_DATA)?.end;
        meta.0[20..24].copy_from_slice(&size.to_be_bytes());
        meta.0[24..32].copy_from_slice(&(total as u64).to_be_bytes());
        meta.0[32..40].copy_from_slice(&(offset as u64).to_be_bytes());
        meta.0.reserve_exact(length);
        for object in self.objects.values() {
            meta.align(8)?;
            meta.push(&object.body)?;
        }
        Ok(meta.0)
    }
}

pub fn replace_aligned_string(raw: &[u8], before: &str, after: &str) -> Result<Vec<u8>> {
    check(raw.len(), MAX_DATA, "object")?;
    check(before.len(), MAX_DATA, "old string")?;
    check(after.len(), MAX_DATA, "new string")?;
    let mut out = Writer::default();
    let mut input = Reader::new(raw);
    while input.remaining() >= 4 {
        let length = input.take(4)?;
        if length == (before.len() as u32).to_le_bytes()
            && raw[input.pos..].starts_with(before.as_bytes())
        {
            input.take(before.len())?;
            input.align(4)?;
            out.count(after.len())?;
            out.push(after.as_bytes())?;
            out.align(4)?;
        } else {
            out.push(length)?;
        }
    }
    out.push(&raw[input.pos..])?;
    Ok(out.0)
}
