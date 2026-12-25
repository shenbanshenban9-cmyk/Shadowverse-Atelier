//! CAB-local addressing shared by materials, scenes and home illustrations.
use crate::{
    texture_io::{asset, leaf, load_bundle, load_original_bundle, original_path},
    transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_unity::{BundleArchive, ClassId, SerializedFile, TreeValue};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn cabs(
    bundle: &BundleArchive,
) -> impl Iterator<Item = (usize, &atelier_unity::BundleEntry)> {
    bundle
        .files
        .iter()
        .enumerate()
        .filter(|(_, e)| e.is_serialized())
}
pub(crate) fn ids(file: &SerializedFile, class: i32) -> Vec<i64> {
    file.objects()
        .iter()
        .filter_map(|(&id, o)| (o.class_id == class).then_some(id))
        .collect()
}
pub(crate) fn ptr(v: &TreeValue) -> Result<(i32, i64)> {
    Ok((
        v.get("m_FileID")?.as_i64()?.try_into()?,
        v.get("m_PathID")?.as_i64()?,
    ))
}
pub(crate) fn set_ptr(v: &mut TreeValue, (fid, pid): (i32, i64)) -> Result<()> {
    v.get_mut("m_FileID")?.set_i64(fid.into())?;
    v.get_mut("m_PathID")?.set_i64(pid)?;
    Ok(())
}
pub(crate) fn external(file: &SerializedFile, fid: i32) -> Result<&str> {
    let i = usize::try_from(fid)?
        .checked_sub(1)
        .context("无效外链编号")?;
    Ok(&file.externals().get(i).context("外链 CAB 缺失")?.path)
}
pub(crate) fn cab_id(bundle: &BundleArchive, name: &str) -> Option<usize> {
    cabs(bundle)
        .find(|(_, e)| leaf(&e.name).eq_ignore_ascii_case(leaf(name)))
        .map(|(i, _)| i)
}
pub(crate) fn resolve(
    bundle: &BundleArchive,
    i: usize,
    file: &SerializedFile,
    fid: i32,
) -> Result<usize> {
    if fid == 0 {
        return Ok(i);
    }
    let path = external(file, fid)?;
    cab_id(bundle, path).with_context(|| format!("缺少依赖 {path}"))
}
pub(crate) fn ensure_external(file: &mut SerializedFile, cab: &str) -> Result<i32> {
    if let Some(i) = file
        .externals()
        .iter()
        .position(|e| leaf(&e.path).eq_ignore_ascii_case(cab))
    {
        return Ok((i + 1) as i32);
    }
    Ok(file.append_external_path(&format!("archive:/{cab}/{cab}"))?)
}
pub(crate) fn builtin(path: &str) -> bool {
    path.eq_ignore_ascii_case("library/unity default resources")
        || path.eq_ignore_ascii_case("resources/unity_builtin_extra")
}
pub(crate) fn shader_names(shader: &BundleArchive) -> Result<BTreeMap<String, Vec<(String, i64)>>> {
    let mut result = BTreeMap::<String, Vec<_>>::new();
    for (_, e) in cabs(shader) {
        let file = SerializedFile::parse(&e.data)?;
        for id in ids(&file, ClassId::SHADER) {
            let t = file.read_tree(id)?;
            let label = t
                .optional("m_ParsedForm")
                .and_then(|v| v.optional("m_Name"))
                .map(TreeValue::as_str)
                .transpose()?
                .filter(|v| !v.is_empty())
                .or_else(|| t.optional("m_Name")?.as_str().ok());
            if let Some(label) = label {
                result
                    .entry(label.to_owned())
                    .or_default()
                    .push((e.name.clone(), id));
            }
        }
    }
    Ok(result)
}
pub(crate) fn dependencies(ctx: &AtelierContext, name: &str) -> Result<Vec<String>> {
    Ok(atelier_master::index::dependencies(
        ctx.persistent.as_deref().context("未连接游戏")?,
        &ctx.data_dir.join("cache"),
        name,
    )?)
}
pub(crate) fn merge(bundle: &mut BundleArchive, dep: BundleArchive) {
    for e in dep.files {
        if !bundle
            .files
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case(&e.name))
        {
            bundle.files.push(e)
        }
    }
}
/// Resolve only missing CABs. Carry their stream entries along with the objects.
pub(crate) fn embed(
    ctx: &AtelierContext,
    bundle: &mut BundleArchive,
    name: &str,
    shader: &BundleArchive,
) -> Result<()> {
    let mut pool = None;
    loop {
        let mut missing = BTreeSet::new();
        for (_, e) in cabs(bundle) {
            for ext in SerializedFile::parse(&e.data)?.externals() {
                if !builtin(&ext.path)
                    && cab_id(bundle, &ext.path).is_none()
                    && cab_id(shader, &ext.path).is_none()
                {
                    missing.insert(leaf(&ext.path).to_ascii_lowercase());
                }
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        if pool.is_none() {
            let mut deps = vec![];
            for dep in dependencies(ctx, name)? {
                if ctx.assets.get(&dep).is_some_and(|a| a.path.is_file()) {
                    deps.push(load_original_bundle(ctx, &dep)?);
                }
            }
            pool = Some(deps);
        }
        let deps = pool.as_mut().unwrap();
        let index = deps
            .iter()
            .position(|b| {
                cabs(b).any(|(_, e)| missing.contains(&leaf(&e.name).to_ascii_lowercase()))
            })
            .with_context(|| format!("{name} 缺少依赖 {missing:?}"))?;
        merge(bundle, deps.remove(index));
    }
}
pub(crate) fn texture_dependency(
    ctx: &AtelierContext,
    bundle: &mut BundleArchive,
    name: &str,
    cab: &str,
) -> Result<usize> {
    if let Some(i) = cab_id(bundle, cab) {
        return Ok(i);
    }
    for dep in dependencies(ctx, name)? {
        if dep == name || dep == "shader" || !ctx.assets.get(&dep).is_some_and(|a| a.path.is_file())
        {
            continue;
        }
        let src = load_bundle(ctx, &dep)?;
        if cab_id(&src, cab).is_some() {
            merge(bundle, src);
            break;
        }
    }
    cab_id(bundle, cab).context("未找到特效贴图依赖")
}
pub(crate) fn put_asset(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    owner: &str,
    name: &str,
    data: Vec<u8>,
) -> Result<()> {
    let path = &asset(ctx, name)?.path;
    ensure!(path.is_file(), "请先下载资源 {name}");
    let backup = ctx
        .settings
        .path
        .join(owner)
        .join(path.file_name().context("无效文件名")?);
    let source = match owner.strip_prefix("主界面-").and_then(|s| s.parse().ok()) {
        Some(id) if name == crate::home::resource(id) => {
            crate::home::recovery::backup_source(ctx, id)?
        }
        _ => original_path(ctx, name)?,
    };
    tx.add_backup(backup, source);
    tx.put(path.clone(), data)
}
