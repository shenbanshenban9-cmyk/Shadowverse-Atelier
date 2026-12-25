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
        if file.ref_types != 0 {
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
    bundle.files[root_index].data = encoded;
    let mut tail = bundle.files.split_off(root_index + 1);
    tail.retain(|entry| !entry.is_serialized());
    bundle.files.append(&mut tail);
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
