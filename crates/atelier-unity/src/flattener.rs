//! Merge CAB object spaces, keeping the first file's identities and stream entries.
use crate::binary::{check, MAX_COUNT, MAX_DATA};
use crate::serialized::{Object, MAX_OBJECTS};
use crate::type_tree::{PPtr, SchemaBudget};
use crate::{
    collect_pptrs, visit_pptrs_mut, write_tree, BundleArchive, ClassId, Error, Result,
    SerializedFile,
};
use std::collections::{BTreeMap, HashMap};

fn base(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}
fn builtin(path: &str) -> bool {
    path.eq_ignore_ascii_case("library/unity default resources")
        || path.eq_ignore_ascii_case("resources/unity_builtin_extra")
}

#[derive(Default)]
struct Files {
    names: HashMap<String, usize>,
    files: Vec<SerializedFile>,
    budget: SchemaBudget,
    objects: usize,
}
impl Files {
    fn add(&mut self, bundle: &BundleArchive) -> Result<()> {
        for entry in bundle.files.iter().filter(|f| f.is_serialized()) {
            if self
                .names
                .insert(base(&entry.name), self.files.len())
                .is_some()
            {
                return Err(Error::Invalid("duplicate CAB basename"));
            }
            let file = SerializedFile::parse_with_budget(&entry.data, &mut self.budget)?;
            self.objects = check(
                self.objects + file.objects.len(),
                MAX_OBJECTS,
                "total objects",
            )?;
            self.files.push(file);
        }
        Ok(())
    }
    fn resolve(&self, owner: usize, fid: i32, pid: i64) -> Result<Target<'_>> {
        if fid == 0 {
            return Ok(Target::Local(owner));
        }
        let index = usize::try_from(fid)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or(Error::Reference(fid, pid))?;
        let ext = self.files[owner]
            .externals
            .get(index)
            .ok_or(Error::Reference(fid, pid))?;
        Ok(match self.names.get(&base(&ext.path)) {
            Some(&i) => Target::Local(i),
            None => Target::External(ext),
        })
    }
}
enum Target<'a> {
    Local(usize),
    External(&'a crate::serialized::External),
}

/// Disjoint occupied intervals avoid quadratic probing on long collision runs.
#[derive(Default)]
struct Ids(BTreeMap<i64, i64>);
impl Ids {
    fn allocate(&mut self, mut id: i64) -> i64 {
        if let Some((_, &end)) = self.0.range(..=id).next_back() {
            if end >= id {
                if end == i64::MAX {
                    return self.allocate(1);
                }
                id = end + 1;
            }
        }
        let start = match self.0.range(..id).next_back() {
            Some((&start, &end)) if end.checked_add(1) == Some(id) => start,
            _ => id,
        };
        let end = id
            .checked_add(1)
            .and_then(|next| self.0.remove(&next))
            .unwrap_or(id);
        self.0.insert(start, end);
        id
    }
}

pub fn flatten_bundle(bundle: &mut BundleArchive) -> Result<()> {
    let root_index = bundle
        .files
        .iter()
        .position(|f| f.is_serialized())
        .ok_or(Error::Invalid("no CAB"))?;
    if !bundle.files[root_index + 1..]
        .iter()
        .any(|f| f.is_serialized())
    {
        return Ok(());
    }
    let mut context = Files::default();
    context.add(bundle)?;
    let root = &context.files[0];
    let mut ids = Vec::new();
    let mut used = Ids::default();
    for (index, file) in context.files.iter().enumerate() {
        if !root.compatible(file) {
            return Err(Error::Invalid("CAB version/platform mismatch"));
        }
        // empty_like keeps the root table and its script offsets. Added CABs
        // would require combining distinct managed type tables.
        if index != 0 && file.ref_types != 0 {
            return Err(Error::Invalid("managed reference types"));
        }
        let mut map = HashMap::new();
        for (&pid, obj) in &file.objects {
            if index != 0 && obj.class_id == ClassId::ASSET_BUNDLE {
                continue;
            }
            if pid == 0 {
                return Err(Error::Invalid("null object ID"));
            }
            let mut mapped = used.allocate(pid);
            if mapped == 0 {
                mapped = used.allocate(1);
            }
            map.insert(pid, mapped);
        }
        ids.push(map);
    }
    let root_name = bundle.files[root_index].name.clone();
    let root_res_name = format!("{root_name}.resS");
    let is_res = |entry: &crate::BundleEntry| {
        !entry.is_serialized() && entry.name.to_ascii_lowercase().ends_with(".ress")
    };
    let merge_streams = {
        let mut res = bundle.files.iter().filter(|entry| is_res(entry));
        let first = res.next();
        first.is_some()
            && (res.next().is_some() || !first.unwrap().name.eq_ignore_ascii_case(&root_res_name))
    };
    let mut stream_remap: HashMap<String, (u64, String)> = HashMap::new();
    let mut res_flags = 0u32;
    if merge_streams {
        // Put the root CAB's own .resS first so its offsets stay unchanged.
        let mut res_indices: Vec<_> = bundle
            .files
            .iter()
            .enumerate()
            .filter(|(_, entry)| is_res(entry))
            .map(|(index, _)| index)
            .collect();
        res_indices.sort_by_key(|&index| {
            !bundle.files[index]
                .name
                .eq_ignore_ascii_case(&root_res_name)
        });
        let target_path = format!("archive:/{root_name}/{root_res_name}");
        let mut offset = 0u64;
        for index in res_indices {
            let entry = &bundle.files[index];
            if res_flags == 0 {
                res_flags = entry.flags;
            }
            if offset != 0 {
                let pad = (16 - (offset % 16)) % 16;
                offset = offset
                    .checked_add(pad)
                    .ok_or(Error::Limit("merged stream size"))?;
            }
            let start = offset;
            offset = offset
                .checked_add(entry.data.len() as u64)
                .ok_or(Error::Limit("merged stream size"))?;
            stream_remap.insert(base(&entry.name), (start, target_path.clone()));
        }
    }

    let mut merged = root.empty_like();
    let mut external_ids = HashMap::new();
    let mut size = 0;
    for (index, file) in context.files.iter().enumerate() {
        let offset = merged.types.len();
        check(offset + file.types.len(), MAX_COUNT, "merged types")?;
        check(
            merged.scripts.len() + file.scripts.len(),
            MAX_COUNT,
            "merged scripts",
        )?;
        for ty in &file.types {
            let script_offset = merged.scripts.len();
            merged
                .types
                .push(ty.remap(file, |i| Ok(script_offset + i), |i| Ok(offset + i))?);
        }
        let mut map = |fid: i32, pid: i64| -> Result<PPtr> {
            if pid == 0 {
                return Ok((0, 0));
            }
            match context.resolve(index, fid, pid)? {
                Target::Local(i) => Ok((0, *ids[i].get(&pid).ok_or(Error::Reference(fid, pid))?)),
                Target::External(ext) => {
                    let key = ext.path.to_ascii_lowercase();
                    if !builtin(&key) && !key.contains("cab-") {
                        return Err(Error::Reference(fid, pid));
                    }
                    let id = match external_ids.get(&key) {
                        Some(&id) => id,
                        None => {
                            let id = merged.append_external(&ext.record)?;
                            external_ids.insert(key, id);
                            id
                        }
                    };
                    Ok((id, pid))
                }
            }
        };
        // Map script and object pointers through the same external table.
        let mut scripts = Vec::new();
        let mut objects = Vec::new();
        for &(fid, pid) in &file.scripts {
            scripts.push(map(fid, pid)?);
        }
        for (&pid, obj) in &file.objects {
            let Some(&mapped) = ids[index].get(&pid) else {
                continue;
            };
            let mut tree = file.read_tree(pid)?;
            visit_pptrs_mut(&mut tree, &mut map)?;
            if merge_streams
                && (obj.class_id == ClassId::TEXTURE_2D || obj.class_id == ClassId::MESH)
            {
                if let Some(stream) = tree.optional_mut("m_StreamData") {
                    let key = stream
                        .optional("path")
                        .and_then(|v| v.as_str().ok())
                        .filter(|s| !s.is_empty())
                        .map(base);
                    if let Some((base_off, new_path)) = key.and_then(|k| stream_remap.get(&k)) {
                        let cur_off = stream
                            .optional("offset")
                            .and_then(|v| v.as_i64().ok())
                            .unwrap_or(0);
                        let next_off = (cur_off as u64)
                            .checked_add(*base_off)
                            .ok_or(Error::Limit("merged stream offset"))?;
                        if let Some(off) = stream.optional_mut("offset") {
                            off.set_i64(i64::try_from(next_off)?)?;
                        }
                        if let Some(path) = stream.optional_mut("path") {
                            path.set_str(new_path)?;
                        }
                    }
                }
            }
            let body = write_tree(&tree)?;
            size = check(size + body.len(), MAX_DATA, "merged bodies")?;
            objects.push((
                mapped,
                Object {
                    class_id: obj.class_id,
                    type_index: obj.type_index + offset,
                    body,
                },
            ));
        }
        merged.scripts.extend(scripts);
        merged.objects.extend(objects);
    }
    drop(context);
    let encoded = merged.encode()?;
    drop(merged);
    let verified = SerializedFile::parse(&encoded)?;
    for &id in verified.objects.keys() {
        verified.read_tree(id)?;
    }
    // Everything above is fallible. Commit the replacement entries only now so
    // a failed flatten leaves the caller's bundle byte-for-byte intact.
    let old_entries = std::mem::take(&mut bundle.files);
    let root_flags = old_entries[root_index].flags;
    let mut encoded = Some(encoded);
    let mut other_entries = Vec::with_capacity(old_entries.len());
    let mut res_entries = Vec::new();
    for (index, entry) in old_entries.into_iter().enumerate() {
        if index == root_index {
            other_entries.push(crate::BundleEntry {
                name: root_name.clone(),
                flags: root_flags,
                data: encoded.take().expect("root index appears once"),
            });
        } else if is_res(&entry) {
            res_entries.push(entry);
        } else if entry.name.eq_ignore_ascii_case(&root_name) || !entry.is_serialized() {
            other_entries.push(entry);
        }
    }
    if merge_streams {
        res_entries.sort_by_key(|entry| !entry.name.eq_ignore_ascii_case(&root_res_name));
        let mut merged_res = Vec::new();
        for entry in res_entries {
            if !merged_res.is_empty() {
                let pad = (16 - (merged_res.len() % 16)) % 16;
                merged_res.resize(merged_res.len() + pad, 0);
            }
            merged_res.extend_from_slice(&entry.data);
        }
        other_entries.push(crate::BundleEntry {
            name: root_res_name,
            flags: res_flags,
            data: merged_res,
        });
    } else {
        other_entries.extend(res_entries);
    }
    bundle.files = other_entries;
    Ok(())
}

pub fn validate_references(
    bundle: &BundleArchive,
    shader_bundle: Option<&BundleArchive>,
) -> Result<usize> {
    let mut context = Files::default();
    context.add(bundle)?;
    let owners = context.files.len();
    if let Some(shaders) = shader_bundle {
        context.add(shaders)?;
    }
    let mut checked = 0usize;
    for (index, file) in context.files[..owners].iter().enumerate() {
        for &id in file.objects.keys() {
            for (fid, pid) in collect_pptrs(&file.read_tree(id)?)? {
                if pid == 0 {
                    continue;
                }
                match context.resolve(index, fid, pid)? {
                    Target::External(ext) if builtin(&ext.path) => continue,
                    Target::Local(i) if context.files[i].objects.contains_key(&pid) => checked += 1,
                    _ => return Err(Error::Reference(fid, pid)),
                }
            }
        }
    }
    Ok(checked)
}
