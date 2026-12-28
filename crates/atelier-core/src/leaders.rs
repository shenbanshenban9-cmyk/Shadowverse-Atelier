use crate::{
    bundles::put_asset, context::MASTER, master_edits, texture_io::*, transaction::Transaction,
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_audio::pck;
use atelier_master::{master_memory::MasterMemory, rename, schema::MasterTextLabel};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

pub mod classic;
#[cfg(any(target_os = "android", test))]
pub mod preview;
mod references;
pub mod spine_skin;
type Lines = BTreeMap<String, String>;
fn key(label: &str, id: u32) -> Option<&str> {
    label.strip_prefix("ET_")?.strip_suffix(&format!("_{id}"))
}
pub fn lines(data: &[u8], id: u32) -> Result<Lines> {
    Ok(MasterTextLabel::read(&MasterMemory::parse(data)?)?
        .into_iter()
        .filter_map(|r| Some((key(&r.key, id)?.to_owned(), r.text)))
        .collect())
}
pub(crate) fn patch(data: &[u8], id: u32, changes: &Lines) -> Result<Vec<u8>> {
    let m = MasterMemory::parse(data)?;
    let mut rows = MasterTextLabel::read(&m)?;
    let mut count = 0;
    for r in &mut rows {
        if let Some(text) = key(&r.key, id).and_then(|k| changes.get(k)) {
            r.text.clone_from(text);
            count += 1;
        }
    }
    ensure!(count == changes.len(), "主战者台词已变化");
    Ok(rename::write_text_labels(&m, rows)?)
}
pub fn picture(id: u32, slot: u32) -> Result<String> {
    Ok(match slot {
        0 => format!("UI/ClassChar/utx_btn_leader_skin_{id}"),
        1 => format!("UI/Deck/utx_tex_deck_set_leader_{id}"),
        2 => format!("UI/Deck/utx_tex_deck_set_leader_{id}_char"),
        3 => format!("UI/ClassChar/utx_pict_leader_{id}_00"),
        4 => format!("UI/LeaderSkinFrame/utx_base_btl_leader_{id}"),
        5 => format!("UI/BattleLeaderSkinBG/utx_base_btl_leader_{id}_bg"),
        6 => format!("UI/LeaderSkinFrame/utx_base_btl_evo_frame_{id}_active"),
        7 => format!("UI/LeaderSkinFrame/utx_base_btl_evo_frame_{id}_super_active"),
        _ => anyhow::bail!("未知主战者图片"),
    })
}
/// A replacement keeps the donor's texture names. Match the image slot
/// regardless of the numeric skin ID. Unity object ordering has no semantics.
pub fn picture_colour<'a>(path: &str, id: u32, textures: &'a [String]) -> Result<&'a str> {
    let expected = path.rsplit('/').next().context("主战者图片路径无效")?;
    if let Some(exact) = textures.iter().find(|n| n.as_str() == expected) {
        return Ok(exact);
    }
    let (stem, suffix) = expected
        .split_once(&format!("_{id}"))
        .context("主战者图片编号无效")?;
    let mut matches = textures.iter().filter(|name| {
        name.strip_prefix(stem)
            .and_then(|s| s.strip_prefix('_'))
            .and_then(|s| s.strip_suffix(suffix))
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()))
    });
    let colour = matches
        .next()
        .with_context(|| format!("缺少主战者彩色贴图 {expected}"))?;
    ensure!(matches.next().is_none(), "主战者彩色贴图不唯一 {expected}");
    Ok(colour)
}

pub fn picture_png(ctx: &AtelierContext, id: u32, slot: u32, original: bool) -> Result<Vec<u8>> {
    use atelier_unity::{ClassId, SerializedFile};
    let name = picture(id, slot)?;
    let b = if original {
        load_original_bundle(ctx, &name)?
    } else {
        load_bundle(ctx, &name)?
    };
    let mut textures = Vec::new();
    for e in b.files.iter().filter(|e| e.is_serialized()) {
        let f = SerializedFile::parse(&e.data)?;
        for (&pid, o) in f.objects() {
            if o.class_id == ClassId::TEXTURE_2D {
                let v = f.read_tree(pid)?;
                textures.push(v.get("m_Name")?.as_str()?.to_owned());
            }
        }
    }
    let colour = picture_colour(&name, id, &textures)?;
    Ok(atelier_tex::write_png(&read_texture_rgba(&b, colour)?.0)?)
}
fn present(ctx: &AtelierContext, n: &str) -> bool {
    ctx.assets.get(n).is_some_and(|a| a.path.is_file())
}
pub fn list(ctx: &AtelierContext) -> Result<BTreeMap<u32, Value>> {
    list_where(ctx, |name| present(ctx, name))
}
/// Mobile stages only the requested files, so populate the selector from
/// the manifest and check the actual files again before any replacement.
pub fn indexed_list(ctx: &AtelierContext) -> Result<BTreeMap<u32, Value>> {
    list_where(ctx, |name| ctx.assets.contains_key(name))
}
fn list_where(
    ctx: &AtelierContext,
    available: impl Fn(&str) -> bool,
) -> Result<BTreeMap<u32, Value>> {
    let raw = fs::read(ctx.master_path()?)?;
    let m = MasterMemory::parse(&raw)?;
    let names: BTreeMap<_, _> = MasterTextLabel::read(&m)?
        .into_iter()
        .map(|r| (r.key, r.text))
        .collect();
    let mut out = BTreeMap::new();
    for row in m.table("LeaderSkinMaster")? {
        let Some(r) = row.as_array().filter(|r| r.len() > 4) else {
            continue;
        };
        let Some(id) = r[0].as_u64().and_then(|v| u32::try_from(v).ok()) else {
            continue;
        };
        let Some(col) = references::name_col(r) else {
            continue;
        };
        let class = r[col + 1].as_u64().unwrap_or(0);
        if (!(1..=8).contains(&class) && class != 99 && class != 0)
            || !available(&format!("Prefabs/LeaderSkin/class_{id}"))
            || !available(&format!("Prefabs/LeaderSkin/vs_{id}"))
            || !(0..=2).all(|i| available(&picture(id, i).unwrap()))
        {
            continue;
        }
        let name = names
            .get(&format!("LSPT_N{id}"))
            .map(String::as_str)
            .or(r[col].as_str())
            .unwrap_or("");
        let active = r.get(col + 4).and_then(|v| v.as_u64()).unwrap_or(0) > 0;
        let frame = available(&picture(id, 4)?);
        out.insert(id,json!({"id":id,"name":name,"job":if class==99{0}else{class},"nativeFrame":frame&&!references::owned(ctx,&picture(id,4)?),"frame":active&&frame,"bg":available(&picture(id,5)?),"evolve":available(&format!("Battle/Timeline/Evolve_{id}")),"art":available(&picture(id,3)?),"orbs":available(&picture(id,6)?)&&available(&picture(id,7)?)}));
    }
    Ok(out)
}
pub fn voice(ctx: &AtelierContext, id: u32, original: bool) -> Result<Vec<u8>> {
    for lang in ["Japanese(JP)", "English(US)"] {
        let platform = if ctx
            .assets
            .contains_key(&format!("sound/Android/d/{lang}/dx_btl_{id}.pck"))
        {
            "Android"
        } else {
            "Windows"
        };
        let n = format!("sound/{platform}/d/{lang}/dx_btl_{id}.pck");
        if present(ctx, &n) {
            return Ok(fs::read(if original {
                original_path(ctx, &n)?
            } else {
                asset(ctx, &n)?.path.clone()
            })?);
        }
    }
    anyhow::bail!("本机没有此主战者的语音包")
}
type VoiceEvents = BTreeMap<u32, (pck::MediaKey, Vec<u8>)>;

pub fn events(data: &[u8], id: u32) -> Result<VoiceEvents> {
    Ok(scan_events(data, id)?.0)
}

fn scan_events(data: &[u8], id: u32) -> Result<(VoiceEvents, usize)> {
    let slots = pck::ordered_media(data)?;
    let names: Vec<_> = (1..=24)
        .flat_map(|i| (1..=12).map(move |j| (100 * i + j, format!("Play_dx_btl_{id}_{i:02}_{j}"))))
        .collect();
    let map = pck::event_media(
        data,
        &names.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
    );
    let mut result = BTreeMap::new();
    for (index, n) in names {
        if let Some(v) = map.get(&n) {
            let pos = v.parse::<usize>()?.checked_sub(1).context("无效语音编号")?;
            result.insert(index, slots.get(pos).context("语音索引越界")?.clone());
        }
    }
    Ok((result, slots.len()))
}

struct BattlePack {
    id: u32,
    backup: bool,
    data: Vec<u8>,
}

impl BattlePack {
    fn read(ctx: &AtelierContext, name: &str, id: u32, path: &std::path::Path) -> Result<Self> {
        let backup = path != asset(ctx, name)?.path;
        let data = fs::read(path).with_context(|| format!("无法读取对战语音 {name}"))?;
        Ok(Self { id, backup, data })
    }

    fn origin(&self) -> &'static str {
        if self.backup {
            "备份"
        } else {
            "游戏目录"
        }
    }
}

fn replace_battle_voice(
    lang: &str,
    target: &BattlePack,
    donor: &BattlePack,
) -> Result<(Vec<u8>, usize)> {
    let (clips, source_media) = scan_events(&donor.data, donor.id).with_context(|| {
        format!(
            "无法解析来源对战语音 {lang} · {}（{}）",
            donor.id,
            donor.origin()
        )
    })?;
    let (slots, target_media) = scan_events(&target.data, target.id).with_context(|| {
        format!(
            "无法解析目标对战语音 {lang} · {}（{}）",
            target.id,
            target.origin()
        )
    })?;
    let mut changes = BTreeMap::new();
    let target_events = slots.len();
    for (event, (key, _)) in slots {
        // File order does not identify an action. Only fall back within the same action.
        if let Some((_, clip)) = clips
            .get(&event)
            .or_else(|| clips.get(&(event / 100 * 100 + 1)))
        {
            changes.insert(key, clip.clone());
        }
    }
    ensure!(
        !changes.is_empty(),
        "无法匹配对战语音（{lang}）\n目标 {}（{}）识别到 {} 个事件，{target_media} 段音频\n来源 {}（{}）识别到 {} 个事件，{source_media} 段音频\n本次未写入游戏。",
        target.id, target.origin(), target_events, donor.id, donor.origin(), clips.len()
    );
    Ok((pck::replace_media(&target.data, &changes)?, changes.len()))
}

fn assets(ctx: &AtelierContext, id: u32) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for n in ctx.assets.keys() {
        if ![
            "UI/Deck/utx_tex_deck_set_leader_",
            "UI/ClassChar/",
            "UI/LeaderSkinFrame/",
            "UI/BattleLeaderSkinBG/",
            "UI/LeaderSkinThumbnail/",
            "UI/LeaderSkinHologram/",
            "Prefabs/LeaderSkin/",
            "Battle/Textures/LeaderSkin",
            "Battle/Timeline/Evolve_",
            "Battle/Timeline/Excite_",
            "Battle/Timeline/skin_class_",
            "Battle/Effect/Prefab/cmn_high_evo_",
            "Battle/Effect/Prefab/skn_class_",
            "sound/Windows/d/",
            "sound/Android/d/",
        ]
        .iter()
        .any(|s| n.starts_with(s))
        {
            continue;
        }
        if n.starts_with("sound/") && !n.ends_with(&format!("/dx_btl_{id}.pck")) {
            continue;
        }
        let mark = format!("_{id}");
        if n.split_once(&mark)
            .is_some_and(|(_, tail)| tail.is_empty() || tail.starts_with('_') || tail == ".pck")
            && !references::owned(ctx, n)
            && present(ctx, n)
        {
            out.insert(n.replacen(&mark, "_#", 1), n.clone());
        }
    }
    out
}
fn bundle(
    ctx: &AtelierContext,
    n: &str,
    src: &str,
    id: u32,
    shader: &atelier_unity::BundleArchive,
    legacy: Option<&classic::Classic>,
) -> Result<Vec<u8>> {
    let mut b = load_original_bundle(ctx, src)?;
    crate::bundles::embed(ctx, &mut b, src, shader)?;
    atelier_unity::flatten_bundle(&mut b)?;
    // The Wwise bank stays at the target ID. Spine event names and audio paths
    // must also point there, including skeletons embedded in timelines.
    if src.starts_with("Prefabs/LeaderSkin/") || src.starts_with("Battle/Timeline/") {
        let event = regex::bytes::Regex::new(r"dx_btl_([0-9]+)_([0-9]{2})_([0-9]+)(_)?")?;
        let event_path = regex::bytes::Regex::new(
            r"(?:(?:1_JP|2_US)/)?(?:Play_)?dx_btl_[0-9]+_[A-Za-z0-9_]+(?:\.mp3)?",
        )?;
        let slots = voice(ctx, id, true)
            .and_then(|v| events(&v, id))
            .unwrap_or_default();
        for e in b.files.iter_mut().filter(|e| e.is_serialized()) {
            let mut f = atelier_unity::SerializedFile::parse(&e.data)?;
            let mut dirty = false;
            for pid in crate::bundles::ids(&f, atelier_unity::ClassId::TEXT_ASSET) {
                let mut t = f.read_tree(pid)?;
                if !t.get("m_Name")?.as_str()?.ends_with(".skel") {
                    continue;
                }
                let raw = t.get("m_Script")?.bytes()?;
                let remap = |caps: &regex::bytes::Captures| {
                    let num = |i: usize| {
                        std::str::from_utf8(&caps[i])
                            .ok()
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0)
                    };
                    let group = num(2);
                    let variant = if slots.is_empty() || slots.contains_key(&(group * 100 + num(3)))
                    {
                        num(3)
                    } else {
                        1
                    };
                    let tail = if caps.get(4).is_some() { "_" } else { "" };
                    format!("dx_btl_{id}_{group:02}_{variant}{tail}").into_bytes()
                };
                let out = event.replace_all(raw, remap);
                if out.as_ref() != raw {
                    let changed = if out.len() == raw.len() {
                        out.into_owned()
                    } else {
                        let mut bytes = vec![];
                        let mut pos = 0;
                        for mat in event_path.find_iter(raw) {
                            let start = mat.start().checked_sub(1).context("语音事件长度错误")?;
                            ensure!(
                                start >= pos
                                    && mat.len() < 127
                                    && raw[start] as usize == mat.len() + 1,
                                "不支持此骨骼语音格式"
                            );
                            let next = event.replace_all(mat.as_bytes(), remap);
                            bytes.extend_from_slice(&raw[pos..start]);
                            bytes.push((next.len() + 1) as u8);
                            bytes.extend_from_slice(&next);
                            pos = mat.end();
                        }
                        bytes.extend_from_slice(&raw[pos..]);
                        bytes
                    };
                    t.get_mut("m_Script")?.set_bytes(changed)?;
                    f.save_tree(pid, &t)?;
                    dirty = true;
                }
                if src.starts_with("Prefabs/LeaderSkin/") {
                    let cur_name = t.get("m_Name")?.as_str()?.to_owned();
                    if !cur_name.contains("_bg") && !cur_name.contains("_beijing") {
                        let cur_bytes = t.get("m_Script")?.bytes()?;
                        if let Some(patched) = spine_skin::ensure_jp_skin(cur_bytes)? {
                            t.get_mut("m_Script")?.set_bytes(patched)?;
                            f.save_tree(pid, &t)?;
                            dirty = true;
                        }
                    }
                }
            }
            if dirty {
                e.data = f.encode()?;
            }
        }
    }
    if let Some(c) = legacy {
        c.model(
            &mut b,
            if src.ends_with("vs_1001") {
                "vs"
            } else {
                "class"
            },
            id,
        )?;
    }
    let raw = crate::home::bundle::rebase(&mut b, id, |f, pid| {
        let live_cabs: BTreeSet<String> = f
            .externals()
            .iter()
            .map(|e| crate::texture_io::leaf(&e.path).to_ascii_lowercase())
            .collect();
        let mut t = f.read_tree(pid)?;
        t.get_mut("m_Name")?.set_str(&format!("{n}.a"))?;
        if let Some(v) = t.optional_mut("m_AssetBundleName") {
            v.set_str(&format!("{n}.a"))?;
        }
        if let Some(deps) = t.optional_mut("m_Dependencies") {
            if let Ok(elems) = deps.array_elements_mut() {
                elems.retain(|v| {
                    let s = v.as_str().unwrap_or("");
                    let lower = s.to_ascii_lowercase();
                    !lower.starts_with("cab-") || live_cabs.contains(&lower)
                });
            }
        }
        // Include newly embedded timeline and effect objects in the prefab preload range.
        let preload = t.get_mut("m_PreloadTable")?;
        let mut known = preload
            .array_elements()?
            .iter()
            .map(crate::bundles::ptr)
            .collect::<Result<BTreeSet<_>>>()?;
        for &object in f.objects().keys() {
            if object != pid && known.insert((0, object)) {
                let mut p = preload.empty_element()?;
                crate::bundles::set_ptr(&mut p, (0, object))?;
                preload.array_elements_mut()?.push(p);
            }
        }
        // Flattening drops dependency bundles' own preload tables. Include
        // external shader pointers of the imported materials in the root table.
        for (&object, obj) in f.objects() {
            if obj.class_id != atelier_unity::ClassId::MATERIAL {
                continue;
            } // Unity Material
            let material = f.read_tree(object)?;
            let ptr = crate::bundles::ptr(material.get("m_Shader")?)?;
            if ptr.0 > 0 && ptr.1 != 0 && known.insert(ptr) {
                let mut entry = preload.empty_element()?;
                crate::bundles::set_ptr(&mut entry, ptr)?;
                preload.array_elements_mut()?.push(entry);
            }
        }
        let len = preload.array_elements()?.len();
        let mut count = 0;
        for x in t.get_mut("m_Container")?.array_elements_mut()? {
            let k = x.get_mut("first")?;
            if k.as_str()?.eq_ignore_ascii_case(src) {
                k.set_str(n)?;
                let info = x.get_mut("second")?;
                info.get_mut("preloadIndex")?.set_i64(0)?;
                info.get_mut("preloadSize")?.set_i64(len.try_into()?)?;
                count += 1;
            }
        }
        ensure!(count > 0, "主战者入口不匹配 {src}");
        f.save_tree(pid, &t)?;
        Ok(())
    })?;
    atelier_unity::validate_references(&atelier_unity::BundleArchive::parse(&raw)?, Some(shader))?;
    crypt(ctx, n, &raw)
}
pub fn commit(ctx: &mut AtelierContext, id: u32, donor: Option<u32>) -> Result<String> {
    apply(ctx, id, donor, None)
}
pub fn apply(
    ctx: &mut AtelierContext,
    id: u32,
    donor: Option<u32>,
    classic_id: Option<u32>,
) -> Result<String> {
    apply_many(ctx, &[(id, donor, classic_id)])
}

pub type LeaderChange = (u32, Option<u32>, Option<u32>);
/// Only commit after every donor has passed validation and conversion.
pub fn apply_many(ctx: &mut AtelierContext, plan: &[LeaderChange]) -> Result<String> {
    let lock = ctx.operation_lock.clone();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    apply_locked(ctx, plan)
}
pub(crate) fn apply_locked(ctx: &mut AtelierContext, plan: &[LeaderChange]) -> Result<String> {
    ensure!((1..=128).contains(&plan.len()), "请选择 1 至 128 个主战者");
    let catalog = list(ctx)?;
    let mut targets = BTreeSet::new();
    for &(id, donor, classic_id) in plan {
        ensure!(
            donor.is_none() || classic_id.is_none(),
            "只能选择一个主战者来源"
        );
        ensure!(
            targets.insert(id)
                && catalog.contains_key(&id)
                && donor != Some(id)
                && donor.is_none_or(|d| catalog.contains_key(&d)),
            "主战者 {id} 不可用或重复"
        );
    }
    let dir = tempfile::tempdir_in(&ctx.data_dir)?;
    let mut tx = Transaction::new(dir.path());
    let mut changed = BTreeSet::new();
    let mut voices = 0;
    let mut limited = false;
    for &item in plan {
        let (n, limit) = prepare(ctx, &mut tx, &mut changed, item)
            .with_context(|| format!("主战者 {} 转换失败", item.0))?;
        voices += n;
        limited |= limit;
    }
    if !changed.is_empty() {
        master_edits::stage_edits(ctx, &mut tx, &changed)?;
    }
    let refs = references::prepare(ctx, &mut tx, dir.path(), &targets)?;
    let count = tx.commit(|_| {})?;
    refs.apply(ctx);
    if plan.len() > 1 {
        return Ok(format!(
            "已写入 {} 位主战者，匹配 {voices} 条语音。请重启游戏。",
            plan.len()
        ));
    }
    let (_, donor, classic_id) = plan[0];
    if classic_id.is_some() {
        return Ok(format!(
            "已写入一代主战者，匹配 {voices} 条语音（含各语种）。请重启游戏。"
        ));
    }
    if limited && donor.is_some() {
        return Ok(format!(
            "已写入 {count} 项，匹配 {voices} 条语音。目标没有完整的专属槽位，保留原框和进化点。"
        ));
    }
    Ok(if donor.is_some() {
        format!("已写入 {count} 项，匹配 {voices} 条语音（含各语种）。请重启游戏。")
    } else {
        format!("已还原 {count} 项，请重启游戏。")
    })
}

fn prepare(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    changed: &mut BTreeSet<String>,
    (id, donor, classic_id): LeaderChange,
) -> Result<(usize, bool)> {
    let mut legacy = classic_id
        .map(|id| classic::Classic::load(ctx, id))
        .transpose()?;
    let owner = format!("主战者-{id}");
    let targets = assets(ctx, id);
    let sources = donor.map(|d| assets(ctx, d)).unwrap_or_default();
    let shader = donor
        .or(classic_id)
        .map(|_| load_original_bundle(ctx, "shader"))
        .transpose()?;
    // Never mix a partial donor particle set with the target timeline.
    let keep_effects = sources
        .keys()
        .any(|slot| slot.starts_with("Battle/Effect/Prefab/") && !targets.contains_key(slot));
    let mut voices = 0;
    let mut restored = 0;
    for (slot, n) in &targets {
        let original = original_path(ctx, n)?;
        let incompatible = keep_effects
            && (slot.starts_with("Battle/Timeline/")
                || slot.starts_with("Battle/Effect/")
                || slot.starts_with("Battle/Textures/LeaderSkin/Mask/"));
        let data = if let Some(c) = legacy.as_mut() {
            if n.ends_with(".pck") {
                let (out, count) = c.sound(&fs::read(&original)?, id)?;
                voices += count;
                out
            } else if slot == "Prefabs/LeaderSkin/class_#" || slot == "Prefabs/LeaderSkin/vs_#" {
                bundle(
                    ctx,
                    n,
                    &slot.replace("#", "1001"),
                    id,
                    shader.as_ref().context("缺少着色器")?,
                    Some(c),
                )?
            } else if n.starts_with("UI/")
                && (0..4).any(|i| picture(id, i).ok().as_ref() == Some(n))
            {
                c.picture(ctx, n, id, &fs::read(&original)?)?
                    .context("立绘不可用")?
            } else if original == asset(ctx, n)?.path {
                continue;
            } else {
                fs::read(original)?
            }
        } else if let Some((src, d)) = sources.get(slot).zip(donor).filter(|_| !incompatible) {
            if n.ends_with(".pck") {
                let lang = n.rsplit('/').nth(1).unwrap_or("未知语种");
                let target = BattlePack::read(ctx, n, id, &original)?;
                let donor = BattlePack::read(ctx, src, d, &original_path(ctx, src)?)?;
                let (out, count) = replace_battle_voice(lang, &target, &donor)?;
                voices += count;
                out
            } else {
                bundle(
                    ctx,
                    n,
                    src,
                    id,
                    shader.as_ref().context("缺少着色器")?,
                    None,
                )
                .with_context(|| format!("无法转换 {n}"))?
            }
        } else {
            if original == asset(ctx, n)?.path {
                continue;
            }
            restored += 1;
            fs::read(original)?
        };
        put_asset(ctx, tx, &owner, n, data)?;
    }
    ensure!(
        classic_id.is_some() || donor.is_some() || restored > 0,
        "未找到当前版本的主战者备份"
    );
    let cur = tx.current(ctx.master_path()?)?;
    let old = fs::read(original_path(ctx, MASTER)?)?;
    let mut text = lines(&old, id)?;
    let src = if let Some(c) = &legacy {
        ensure!(voices > 0, "缺少主战者语音包");
        c.lines.clone()
    } else {
        lines(&old, donor.unwrap_or(id))?
    };
    for (key, value) in &mut text {
        if let Some(v) = src.get(key) {
            value.clone_from(v)
        }
    }
    let target_style = references::style(&old, id)?;
    let mut kind = references::style(&old, donor.unwrap_or(id))?;
    let native = |part| -> Result<bool> {
        let name = picture(id, part)?;
        Ok(present(ctx, &name) && !references::owned(ctx, &name))
    };
    let limited = kind != 0 && !(native(4)? && native(6)? && native(7)?);
    if limited || (target_style == 2 && kind != target_style) {
        kind = target_style;
    }
    if let Some(source) = donor.filter(|_| kind != 0) {
        if kind == references::style(&old, source)? {
            for part in [4, 6, 7] {
                let name = picture(source, part)?;
                ensure!(present(ctx, &name), "专属框资源不完整，请先下载游戏资源");
            }
        }
    }
    let patched = if text != lines(&cur, id)? {
        patch(&cur, id, &text)?
    } else {
        cur.clone()
    };
    let updated = references::set_style(patched, id, kind)?;
    let updated = MasterMemory::parse(&updated)?
        .restore_matching_table("LeaderSkinMaster", &MasterMemory::parse(&old)?)?;
    if updated != cur {
        put_asset(ctx, tx, &owner, MASTER, updated)?;
        changed.insert(owner);
    }
    Ok((voices, limited))
}

pub fn installed_source(ctx: &AtelierContext, id: u32) -> Result<Option<u32>> {
    Ok(installed(ctx, id)?.and_then(|(d, classic)| (!classic).then_some(d)))
}
pub fn installed(ctx: &AtelierContext, id: u32) -> Result<Option<(u32, bool)>> {
    let name = format!("Prefabs/LeaderSkin/class_{id}");
    let path = &asset(ctx, &name)?.path;
    let original = original_path(ctx, &name)?;
    if original == *path || crate::transaction::files_equal(path, &original)? {
        return Ok(None);
    }
    let b = load_bundle(ctx, &name)?;
    for e in b.files.iter().filter(|e| e.is_serialized()) {
        let file = atelier_unity::SerializedFile::parse(&e.data)?;
        for (&pid, o) in file.objects() {
            if o.class_id != atelier_unity::ClassId::TEXT_ASSET {
                continue;
            }
            let tree = file.read_tree(pid)?;
            if let Some(d) = tree
                .get("m_Name")?
                .as_str()?
                .strip_prefix("class_classic_")
                .and_then(|v| v.strip_suffix(".json"))
                .and_then(|v| v.parse().ok())
            {
                return Ok(Some((d, true)));
            }
            if let Some(d) = tree
                .get("m_Name")?
                .as_str()?
                .strip_prefix("class_")
                .and_then(|x| x.strip_suffix(".skel"))
                .and_then(|x| x.parse::<u32>().ok())
            {
                return Ok(Some((d, false)));
            }
        }
    }
    Ok(None)
}
pub fn shelf(ctx: &AtelierContext, only: Option<u32>) -> Result<Vec<Value>> {
    let list = list(ctx)?;
    let mut result = vec![];
    for (&id, row) in &list {
        if only.is_some_and(|target| id != target) {
            continue;
        }
        let name = format!("Prefabs/LeaderSkin/class_{id}");
        let path = &asset(ctx, &name)?.path;
        if !ctx.backup_roots().iter().any(|root| {
            root.join(format!("主战者-{id}"))
                .join(path.file_name().unwrap())
                .is_file()
        }) {
            continue;
        }
        if let Some((d, old)) = installed(ctx, id)? {
            let modified = fs::metadata(path)?
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            let label = if old {
                let catalog = classic::library(ctx)
                    .ok()
                    .filter(|p| classic::installed(p))
                    .and_then(|p| fs::read(p.join("catalog.json")).ok())
                    .and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok())
                    .unwrap_or_default();
                let title = catalog
                    .iter()
                    .find(|x| x["id"] == d)
                    .and_then(|x| x["name"].as_str())
                    .unwrap_or("主战者");
                json!(format!("一代 · {title}"))
            } else {
                list.get(&d).map(|v| v["name"].clone()).unwrap_or(json!(d))
            };
            result.push(json!({"key":format!("主战者-{id}"),"group":"leaders","job":row["job"],"name":label,"alias":row["name"],"id":id,"donor":d,"classic":old,"tags":["主战者","语音","表情"],"modified":modified,"cover":format!("leader-picture?id={id}&slot=0&v={modified}")}));
        }
    }
    Ok(result)
}
pub fn cross(
    ctx: &AtelierContext,
    id: u32,
    selection: Option<u32>,
    classic: bool,
) -> Result<String> {
    use crate::profiles::ServerMode;
    let (d, legacy) = match selection {
        Some(v) => (v, classic),
        None => installed(ctx, id)?.context("请先选择替换来源")?,
    };
    let mut dest = AtelierContext::open(ctx.base_data.clone(), ctx.base_key.clone())?;
    let other = match ctx.server {
        ServerMode::Cn => ServerMode::Global,
        ServerMode::Global => ServerMode::Cn,
    };
    dest.prompt_recovery = true;
    dest.switch_server(other, false)?;
    ensure!(
        !dest.master_recovery.update_detected,
        "目标服游戏资源已更新，请先切换到目标服恢复文本和取景"
    );
    ensure!(
        dest.persistent.is_some() && dest.persistent != ctx.persistent,
        "请先配置另一服的游戏目录"
    );
    ensure!(
        dest.settings.path != ctx.settings.path,
        "双服备份目录必须分开"
    );
    let catalog = list(&dest)?;
    ensure!(
        catalog.contains_key(&id),
        "{}缺少目标主战者 {id}，请检查区服和资源下载情况",
        other.label()
    );
    ensure!(
        legacy || catalog.contains_key(&d),
        "{}缺少来源主战者 {d}，请先下载该服对应资源",
        other.label()
    );
    // Build against the destination client's template, bank, index and backups.
    apply(&mut dest, id, (!legacy).then_some(d), legacy.then_some(d))
}

/// Record the effective subtitle and style values so recovery does not depend
/// on the donor library being mounted on the next game update.
pub fn text_record(data: &[u8], id: u32) -> Result<Value> {
    Ok(json!({"lines":lines(data,id)?,"style":references::style(data,id)?}))
}
pub fn replay_record(
    current: &[u8],
    id: u32,
    record: &Value,
    frame_available: bool,
) -> Result<Vec<u8>> {
    let mut text = lines(current, id)?;
    let saved = record["lines"].as_object().context("缺少主战者台词")?;
    let mut changed = false;
    for (key, value) in &mut text {
        if let Some(replacement) = saved.get(key).and_then(Value::as_str) {
            if *value != replacement {
                *value = replacement.into();
                changed = true;
            }
        }
    }
    let data = if changed {
        patch(current, id, &text)?
    } else {
        current.to_vec()
    };
    let kind = record["style"].as_u64().context("主战者样式无效")?;
    if kind <= 2 && (kind == 0 || frame_available) && kind != references::style(&data, id)? {
        return references::set_style(data, id, kind);
    }
    Ok(data)
}

#[cfg(test)]
mod battle_voice_tests {
    use super::*;

    fn pack(id: u32, event: &str) -> BattlePack {
        let mut data =
            include_bytes!("../../../shared/fixtures/generated/voice_sample.pck").to_vec();
        let old = pck::fnv1_hash("Play_dx_fixture_1").to_le_bytes();
        let pos = data.windows(4).position(|w| w == old).unwrap();
        data[pos..pos + 4].copy_from_slice(&pck::fnv1_hash(event).to_le_bytes());
        BattlePack {
            id,
            backup: false,
            data,
        }
    }

    #[test]
    fn same_action_matches_even_if_only_the_first_variant_exists() {
        let donor = pack(1234, "Play_dx_btl_1234_01_1");
        for name in ["Play_dx_btl_1004_01_1", "Play_dx_btl_1004_01_2"] {
            let target = pack(1004, name);
            let (output, count) = replace_battle_voice("Japanese(JP)", &target, &donor).unwrap();
            assert_eq!(count, 1);
            assert_eq!(events(&output, 1004).unwrap().len(), 1);
        }
    }

    #[test]
    fn mismatch_reports_language_and_both_origins_without_guessing_by_position() {
        let target = pack(1004, "Play_dx_btl_1004_01_1");
        for (name, recognized) in [("Play_dx_btl_1001_01_1", 0), ("Play_dx_btl_1234_02_1", 1)] {
            let mut donor = pack(1234, name);
            donor.backup = true;
            let err = replace_battle_voice("English(US)", &target, &donor)
                .unwrap_err()
                .to_string();
            assert!(err.contains("无法匹配对战语音（English(US)）"));
            assert!(err.contains("目标 1004（游戏目录）识别到 1 个事件，2 段音频"));
            assert!(err.contains(&format!(
                "来源 1234（备份）识别到 {recognized} 个事件，2 段音频"
            )));
        }
    }
}
