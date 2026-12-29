//! Turn a reviewed card or collection into one ordinary Windows manifest.
//! Only read the target installation. Import and backup stay in Mod Manager.
use super::*;
use crate::{cards::VariantFace, cross_server, foil, texture_io};
use atelier_audio::pck::{self, MediaKey};
use atelier_master::{
    master_memory::MasterMemory,
    schema::{CardMaster, CardResourceMaster},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

fn read(zip: &mut ZipArchive<File>, path: &str, limit: u64) -> Result<Vec<u8>> {
    let file = zip
        .by_name(path)
        .with_context(|| format!("缺少模组条目 {path}"))?;
    let n = file.size();
    ensure!(n <= limit, "模组条目过大");
    let mut out = Vec::new();
    file.take(n + 1).read_to_end(&mut out)?;
    ensure!(out.len() as u64 == n, "模组数据长度不符");
    Ok(out)
}

fn string(v: &Value) -> Result<&str> {
    v.as_str().context("模组清单字段无效")
}
fn number(v: &Value) -> Result<u32> {
    v.as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| v.as_str()?.parse().ok())
        .context("模组编号无效")
}

// Android exports a flat media id, including for clips embedded in a bank.
fn android_slot<'a>(keys: impl Iterator<Item = &'a MediaKey>, id: u32) -> Result<MediaKey> {
    let mut matching = keys.filter(|key| key.media.unwrap_or(key.bank) == id);
    let key = matching.next().context("目标区服缺少该卡语音槽位")?;
    ensure!(
        matching.next().is_none(),
        "目标语音编号对应多个音轨，已取消转换"
    );
    Ok(*key)
}

#[cfg(test)]
#[test]
fn android_audio_distinguishes_nested_and_loose_media() {
    let keys = [
        MediaKey {
            bank: 7,
            media: Some(3),
        },
        MediaKey {
            bank: 4,
            media: None,
        },
    ];
    assert_eq!(android_slot(keys.iter(), 3).unwrap(), keys[0]);
    assert_eq!(android_slot(keys.iter(), 4).unwrap(), keys[1]);
    assert!(android_slot(keys.iter(), 7).is_err());
    assert!(android_slot(keys.iter().chain(keys.iter()), 3).is_err());
}

// Android serializes each modified artwork. A single Windows field edit can
// cover several of those rows, including foil and special printings. Mirror
// battle_field::resolve using the destination master, never an ID offset.
#[derive(Default)]
struct FieldLinks {
    groups: BTreeMap<i64, (i64, i64)>,
    primary: BTreeMap<(i64, i64), BTreeSet<String>>,
    variants: BTreeMap<i64, BTreeSet<String>>,
}
impl FieldLinks {
    fn from_master(bytes: &[u8]) -> Result<Self> {
        let master = MasterMemory::parse(bytes)?;
        let mut links = Self::default();
        let mut arts = BTreeMap::new();
        for row in CardResourceMaster::read(&master)? {
            let art = row.art_name();
            if let Some(base) = row.base_uv.as_i64().filter(|id| *id > 0) {
                links.variants.entry(base).or_default().insert(art.clone());
            }
            arts.insert(row.id, art);
        }
        for card in CardMaster::read(&master)? {
            let key = (card.group, card.base);
            links.groups.insert(card.id, key);
            if let Some(art) = arts.get(&card.resource) {
                links.primary.entry(key).or_default().insert(art.clone());
            }
        }
        Ok(links)
    }

    fn group(&self, owner: i64, faces: &[VariantFace], art: &str) -> Result<u32> {
        let id = art.parse::<i64>().context("取景卡面编号无效")?;
        ensure!(id > 0 && art == id.to_string(), "取景卡面编号无效");
        let mut found = None;
        for face in faces.iter().filter(|f| f.state == 0) {
            let aliases = if face.variant == 0 {
                self.groups.get(&owner).and_then(|k| self.primary.get(k))
            } else {
                self.variants.get(&face.resource_id()?)
            };
            if face.art == art
                || face.resource == Some(id)
                || aliases.is_some_and(|a| a.contains(art))
            {
                ensure!(found.is_none(), "卡面 {art} 对应多个取景分组");
                found = Some(face.variant);
            }
        }
        found.with_context(|| format!("目标区服缺少卡面 {art} 对应的战场取景或异画"))
    }
}

fn field_values(value: &Value) -> Result<battle_field::Coordinates> {
    ensure!(
        value.as_array().is_some_and(
            |v| v.len() == 12 && v.iter().all(|e| e.as_f64().is_some_and(|x| x.abs() <= 10.))
        ),
        "取景参数无效"
    );
    Ok(serde_json::from_value(value.clone())?)
}

fn record_field(
    seen: &mut BTreeMap<u32, battle_field::Coordinates>,
    group: u32,
    value: &Value,
) -> Result<bool> {
    let values = field_values(value)?;
    if let Some(previous) = seen.get(&group) {
        ensure!(
            *previous == values,
            "同一取景分组 {group} 的关联卡面坐标不一致，无法合并"
        );
        return Ok(false);
    }
    seen.insert(group, values);
    Ok(true)
}

struct Writer<'a> {
    owner: &'a str,
    ctx: &'a AtelierContext,
    zip: ZipWriter<&'a mut File>,
    rows: Vec<Value>,
    names: BTreeSet<(String, String)>,
    allowed: BTreeSet<String>,
    faces: Vec<VariantFace>,
    links: &'a FieldLinks,
    fields: BTreeMap<u32, battle_field::Coordinates>,
    voices: BTreeSet<String>,
    slots: Option<(String, BTreeMap<MediaKey, Vec<u8>>)>,
    selection: Option<&'a WorkshopSelection>,
    part: &'static str,
}

fn component(kind: &str, name: &str) -> Result<&'static str> {
    Ok(match kind {
        "card-name" => "卡名",
        "summon-name" => "召唤物",
        "field" => "战场取景",
        "voice" => "语音",
        "foil" => "闪卡",
        "image" | "resource" | "portable-bundle" => {
            if name.starts_with("Card/Header/log_") {
                "横幅"
            } else if name.starts_with("Card/IconCrest/CRT_")
                || name.starts_with("UI/Emblem/utx_tex_em_")
            {
                "纹章与信仰"
            } else {
                "卡面"
            }
        }
        _ => bail!("无法识别选装资源 {name}"),
    })
}

impl Writer<'_> {
    fn select(&mut self, part: &'static str) -> bool {
        self.part = part;
        self.selection.is_none_or(|s| s.wants(self.owner, part))
    }

    fn file(&mut self, key: &str, bytes: &[u8]) -> Result<()> {
        self.zip.start_file(
            key,
            SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .compression_level(Some(2)),
        )?;
        self.zip.write_all(bytes)?;
        Ok(())
    }
    fn validate(&self, name: &str) -> Result<()> {
        ensure!(
            self.allowed.contains(name)
                && self.ctx.assets.get(name).is_some_and(|a| a.path.is_file()),
            "目标区服缺少该卡对应资源 {name}"
        );
        Ok(())
    }
    fn append(
        &mut self,
        name: &str,
        mut row: Value,
        raw: &[u8],
        image: Option<&[u8]>,
    ) -> Result<()> {
        self.validate(name)?;
        let part = if name == MASTER {
            format!("{}:{}:{}", self.owner, row["kind"], row["group"])
        } else {
            row["media"].to_string()
        };
        ensure!(
            self.names.insert((name.to_string(), part)),
            "同一资源存在多份改动 {name}"
        );
        let i = self.rows.len();
        row["name"] = json!(name);
        row["owner"] = json!(self.owner);
        row["sourcePlatform"] = json!("pc");
        row["sourceServer"] = json!(self.ctx.server);
        if self.selection.is_some() {
            row["workshopPart"] = json!(self.part);
        }
        self.file(&i.to_string(), raw)?;
        if let Some(bytes) = image {
            let key = format!("images/{i}.png");
            self.file(&key, bytes)?;
            row["image"] = json!(key);
        }
        self.rows.push(row);
        Ok(())
    }
    fn edit(
        &mut self,
        kind: &str,
        value: &Value,
        art: Option<&str>,
        group: Option<u32>,
    ) -> Result<()> {
        let mut row = json!({"kind":kind});
        let target = if kind == "field" {
            let n = match art {
                Some(a) => self.links.group(self.owner.parse()?, &self.faces, a)?,
                None => group.unwrap_or(0),
            };
            let face = self
                .faces
                .iter()
                .find(|f| f.state == 0 && f.variant == n)
                .with_context(|| format!("目标区服缺少取景分组 {n} 对应的卡面"))?;
            if !record_field(&mut self.fields, n, value)? {
                return Ok(());
            }
            row["group"] = json!(n);
            row["art"] = json!(face.art);
            Some(n)
        } else {
            ensure!(
                kind == "card-name" || (kind == "summon-name" && self.owner == "10734120"),
                "不支持的名称改动"
            );
            let text = string(value)?;
            ensure!(
                !text.trim().is_empty() && text.chars().count() <= 512,
                "卡名无效"
            );
            None
        };
        // Validate against the target schema without ever writing its master.
        patch(
            self.ctx,
            &fs::read(self.ctx.master_path()?)?,
            self.owner,
            kind,
            target,
            value,
        )?;
        self.append(MASTER, row, &serde_json::to_vec(value)?, None)
    }
    fn image(&mut self, source: &str, png: Vec<u8>) -> Result<()> {
        ensure!(
            [
                TEXTURES,
                MATERIALS,
                "Card/Header/log_",
                "Card/IconCrest/CRT_",
                "UI/Emblem/utx_tex_em_"
            ]
            .iter()
            .any(|p| source.starts_with(p)),
            "图片类型无效"
        );
        let mut name = source.to_owned();
        if let Some(art) = source
            .strip_prefix(TEXTURES)
            .or_else(|| source.strip_prefix(MATERIALS)?.strip_suffix("_M"))
        {
            if self.faces.iter().any(|f| f.art == art) {
                name = [format!("{TEXTURES}{art}"), format!("{MATERIALS}{art}_M")]
                    .into_iter()
                    .find(|n| self.ctx.assets.get(n).is_some_and(|a| a.path.is_file()))
                    .context("目标区服缺少这张卡面")?;
            }
        }
        self.validate(&name)?;
        let original = fs::read(original_path(self.ctx, &name)?)?;
        let result = texture_io::import_texture_image(self.ctx, &name, &original, png.clone())?;
        self.append(
            &name,
            json!({"kind":"resource","base":digest(&original)}),
            &result,
            Some(&png),
        )
    }
    fn audio(&mut self, name: &str, platform: &str, media: &Value, clip: &[u8]) -> Result<()> {
        let here = if platform == "android" {
            "sound/Android/"
        } else {
            "sound/Windows/"
        };
        let token = name.strip_prefix(here).context("语音平台错误")?;
        let target = format!("sound/Windows/{token}");
        ensure!(self.voices.contains(&target), "语音包与目标卡牌不符");
        self.validate(&target)?;
        if self.slots.as_ref().is_none_or(|(pack, _)| pack != &target) {
            self.slots = Some((
                target.clone(),
                pck::media_slots(&fs::read(original_path(self.ctx, &target)?)?)?,
            ));
        }
        let slots = &self.slots.as_ref().context("缺少目标语音包")?.1;
        let key = if platform == "android" {
            android_slot(slots.keys(), number(media)?)?
        } else {
            let (bank, media) = serde_json::from_value(media.clone())?;
            MediaKey { bank, media }
        };
        let old = slots.get(&key).context("目标区服缺少该卡语音槽位")?;
        pck::validate_wem(clip)?;
        self.append(
            &target,
            json!({"kind":"voice","media":[key.bank,key.media],"base":digest(old)}),
            clip,
            None,
        )
    }
    fn effect(&mut self, art: &str, mode: &str) -> Result<()> {
        ensure!(
            self.faces.iter().any(|f| f.art == art),
            "此卡没有对应的闪卡卡面"
        );
        let name = cards::foil_name(self.ctx, art).context("缺少目标闪卡材质")?;
        self.validate(&name)?;
        let action = mode
            .parse::<foil::FoilAction>()
            .map_err(anyhow::Error::msg)?;
        match &action {
            foil::FoilAction::Current => bail!("缺少可转换的闪卡配方"),
            foil::FoilAction::DonorArt(a) => ensure!(
                self.faces.iter().any(|f| &f.art == a),
                "缺少对应异画的闪卡效果"
            ),
            _ => {}
        }
        let bytes = foil::build_workshop_foil(self.ctx, art, &action)?;
        let (payload, shaders) = cross_server::pack_material(self.ctx, &name, &bytes)?;
        self.append(
            &name,
            json!({"kind":"portable-bundle","art":art,"mode":mode,"shaders":shaders}),
            &payload,
            None,
        )
    }
    fn android(
        &mut self,
        zip: &mut ZipArchive<File>,
        server: &str,
        doc: &Value,
        owners: &BTreeSet<&str>,
    ) -> Result<()> {
        ensure!(
            doc["format"] == "atelier-android"
                && doc["schema"] == 1
                && doc["usb"] == 1
                && doc["workshop"] == true
                && doc["count"] == owners.len()
                && doc["sourceServer"] == server
                && doc.get("sourcePlatform").is_none_or(|p| p == "android"),
            "安卓模组来源不符"
        );
        let edits = &doc["edits"];
        ensure!(
            edits.as_object().is_some_and(|m| m.keys().all(|k| matches!(
                k.as_str(),
                "schema" | "names" | "fields" | "homes" | "stages"
            ))) && ["fields", "homes", "stages"]
                .iter()
                .all(|k| edits[*k] == json!({}))
                && doc.get("warnings").is_none_or(|x| x == &json!([])),
            "安卓模组含无法转换的改动"
        );
        for (id, title) in edits["names"].as_object().context("卡名格式错误")? {
            ensure!(owners.contains(id.as_str()), "卡名不属于所选卡牌");
            if id != self.owner || !self.select("卡名") {
                continue;
            }
            self.edit("card-name", title, None, None)?;
            if id == "10734120" {
                self.edit("summon-name", title, None, None)?;
            }
        }
        if doc.get("artFields").is_some() || doc.get("fieldOwners").is_some() {
            let fields = doc["artFields"].as_object().context("取景清单无效")?;
            ensure!(
                doc["fieldOwners"]
                    .as_object()
                    .is_some_and(|m| m.len() == fields.len())
                    && fields.len() <= owners.len() * 32,
                "取景清单不匹配"
            );
            for (art, values) in fields {
                let owner = string(&doc["fieldOwners"][art])?;
                ensure!(owners.contains(owner), "取景不属于所选卡牌");
                if owner != self.owner || !self.select("战场取景") {
                    continue;
                }
                self.edit("field", values, Some(art), None)?;
            }
        }
        let rows = doc["resources"].as_array().context("缺少安卓资源清单")?;
        ensure!(rows.len() + 1 == zip.len(), "安卓资源数不符");
        let mut seen = BTreeSet::new();
        for row in rows {
            let name = string(&row["name"])?;
            let file = string(&row["file"])?;
            ensure!(
                owners.contains(string(&row["owner"])?)
                    && seen.insert(file)
                    && file.strip_prefix("payload/").is_some_and(
                        |n| (1..=3).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit())
                    ),
                "安卓资源归属或路径无效"
            );
            if row["owner"] != self.owner || !self.select(component(string(&row["kind"])?, name)?) {
                continue;
            }
            let raw = read(zip, file, 64 << 20)?;
            ensure!(row["sha256"] == digest(&raw), "安卓资源校验失败 {name}");
            match string(&row["kind"])? {
                "image" if !name.starts_with(MATERIALS) => self.image(name, raw),
                "voice" => self.audio(name, "android", &row["media"], &raw),
                "foil" if raw.is_empty() && name.starts_with(MATERIALS) => {
                    self.effect(string(&row["art"])?, string(&row["mode"])?)
                }
                _ => bail!("无法转换安卓资源 {name}"),
            }
            .with_context(|| format!("转换失败 {name}"))?;
        }
        Ok(())
    }
    fn pc(
        &mut self,
        zip: &mut ZipArchive<File>,
        server: &str,
        doc: &Value,
        owners: &BTreeSet<&str>,
    ) -> Result<()> {
        let rows = doc.as_array().context("缺少电脑资源清单")?;
        let mut count = 1;
        for (i, row) in rows.iter().enumerate() {
            ensure!(
                owners.contains(string(&row["owner"])?)
                    && row.get("sourcePlatform").is_none_or(|p| p == "pc")
                    && row.get("sourceServer").is_none_or(|v| v == server),
                "电脑模组来源或卡牌编号不符"
            );
            let portable = row["portableOnly"] == true;
            count += usize::from(!portable) + usize::from(row.get("image").is_some());
            if row["owner"] != self.owner {
                continue;
            }
            let name = string(&row["name"])?;
            let kind = string(&row["kind"])?;
            if portable {
                ensure!(self.selection.is_some(), "需要选装清单");
                let recipe = row.get("mode").is_some();
                ensure!(!recipe || name.starts_with(MATERIALS), "闪卡来源不符");
                if let Some(image) = row.get("image") {
                    let key = format!("images/{i}.png");
                    ensure!(*image == key, "图片条目不匹配");
                    if self.select(if recipe {
                        "卡面"
                    } else {
                        component(kind, name)?
                    }) {
                        let source = if recipe {
                            format!("{TEXTURES}{}", string(&row["art"])?)
                        } else {
                            name.to_owned()
                        };
                        self.image(&source, read(zip, &key, 64 << 20)?)?;
                    }
                }
                if recipe && self.select("闪卡") {
                    self.effect(string(&row["art"])?, string(&row["mode"])?)?;
                }
                continue;
            }
            if self.selection.is_some()
                && name.starts_with("Card/MaterialsLow/")
                && row.get("image").is_none()
            {
                // Import::sync_layers rebuilds only the copies referenced by selected
                // high-resolution layers, using the destination's dependencies.
                continue;
            }
            if self.selection.is_some()
                && name.starts_with(MATERIALS)
                && matches!(kind, "resource" | "portable-bundle")
            {
                // Some PC packages carry a face and an effect in one material. Split the
                // portable versions so the unselected half never overwrites a local edit.
                let effect = row.get("mode").is_some()
                    || self
                        .faces
                        .iter()
                        .any(|face| cards::foil_name(self.ctx, &face.art).as_deref() == Some(name));
                if effect && row.get("image").is_some() {
                    let art = string(&row["art"])?;
                    if self.select("卡面") {
                        let key = format!("images/{i}.png");
                        ensure!(row["image"] == key, "图片条目不匹配");
                        self.image(&format!("{TEXTURES}{art}"), read(zip, &key, 64 << 20)?)?;
                    }
                    if self.select("闪卡") {
                        self.effect(art, string(&row["mode"])?)?;
                    }
                    continue;
                }
                if !self.select(if effect { "闪卡" } else { "卡面" }) {
                    continue;
                }
            } else if !self.select(component(kind, name)?) {
                continue;
            }
            let raw = read(zip, &i.to_string(), 128 << 20)?;
            let image = if let Some(key) = row.get("image") {
                ensure!(*key == format!("images/{i}.png"), "图片条目不匹配");
                Some(read(zip, string(key)?, 64 << 20)?)
            } else {
                None
            };
            match kind {
                "card-name" | "summon-name" | "field" if name == MASTER => {
                    let group = row.get("group").map(number).transpose()?;
                    self.edit(
                        kind,
                        &serde_json::from_slice(&raw)?,
                        row["art"].as_str(),
                        group,
                    )
                }
                "voice" => self.audio(name, "pc", &row["media"], &raw),
                "resource" => self.image(name, image.context("旧版资源缺少可转换图片")?),
                "portable-bundle"
                    if name.starts_with(MATERIALS) || name.starts_with("Card/MaterialsLow/") =>
                {
                    self.validate(name)?;
                    let shaders = serde_json::from_value(
                        row.get("shaders").cloned().unwrap_or_else(|| json!({})),
                    )?;
                    let bytes = cross_server::rebind_material(self.ctx, &raw, &shaders)?;
                    self.append(
                        name,
                        json!({"kind":"portable-bundle","shaders":{}}),
                        &bytes,
                        image.as_deref(),
                    )
                }
                _ => bail!("无法转换电脑资源 {name}"),
            }
            .with_context(|| format!("转换失败 {name}"))?;
        }
        ensure!(zip.len() == count, "电脑模组包含额外文件");
        Ok(())
    }
}

pub fn convert_workshop_card(
    ctx: &AtelierContext,
    source: &Path,
    target: &mut File,
    owner: &str,
    platform: &str,
    server: &str,
) -> Result<()> {
    convert_workshop_cards(ctx, source, target, &[owner], platform, server)
}

pub fn convert_workshop_cards(
    ctx: &AtelierContext,
    source: &Path,
    target: &mut File,
    ordered: &[&str],
    platform: &str,
    server: &str,
) -> Result<()> {
    convert_selected(ctx, source, target, ordered, platform, server, None)
}

pub(super) fn convert_selected(
    ctx: &AtelierContext,
    source: &Path,
    target: &mut File,
    ordered: &[&str],
    platform: &str,
    server: &str,
    selection: Option<&WorkshopSelection>,
) -> Result<()> {
    ensure!(
        matches!(server, "cn" | "global") && matches!(platform, "android" | "pc"),
        "无效来源"
    );
    let _guard = ctx.operation_lock.lock().unwrap_or_else(|e| e.into_inner());
    let owners: BTreeSet<_> = ordered.iter().copied().collect();
    ensure!(
        (1..=100).contains(&ordered.len()) && owners.len() == ordered.len(),
        "下载的卡牌数量或编号无效"
    );
    let mut archive = ZipArchive::new(File::open(source)?)?;
    let mut total = 0;
    let mut names = BTreeSet::new();
    ensure!(archive.len() <= 512, "模组文件过多");
    for i in 0..archive.len() {
        let f = archive.by_index(i)?;
        ensure!(
            f.is_file() && names.insert(f.name().to_owned()) && f.size() <= 128 << 20,
            "压缩包条目无效"
        );
        total += f.size();
        ensure!(total <= 256 << 20, "解压后的卡牌模组过大");
    }
    let manifest = if platform == "android" {
        "atelier-android.json"
    } else {
        "manifest"
    };
    let doc: Value = serde_json::from_slice(&read(&mut archive, manifest, 4 << 20)?)?;
    let wants_fields = ordered
        .iter()
        .any(|owner| selection.is_none_or(|s| s.wants(owner, "战场取景")));
    let links = if wants_fields
        && (doc
            .get("artFields")
            .and_then(Value::as_object)
            .is_some_and(|v| !v.is_empty())
            || doc
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["kind"] == "field")))
    {
        FieldLinks::from_master(&fs::read(ctx.master_path()?)?)?
    } else {
        FieldLinks::default()
    };
    let mut output = ZipWriter::new(target);
    let mut converted = Vec::new();
    let mut used = BTreeSet::new();
    // Share the destination and numbering, but never the resource bindings or voice bank.
    for &owner in ordered {
        if selection.is_some_and(|s| !s.includes(owner)) {
            continue;
        }
        let card = ctx
            .cards
            .iter()
            .find(|c| c.id.to_string() == owner)
            .with_context(|| format!("当前区服缺少卡牌 {owner}，请检查游戏资源"))?;
        let mut out = Writer {
            ctx,
            owner,
            allowed: allowed(ctx, owner)?,
            zip: output,
            rows: converted,
            names: used,
            faces: cards::variant_faces(ctx, card),
            links: &links,
            fields: BTreeMap::new(),
            voices: cards::voice_banks(ctx, card).into_values().collect(),
            slots: None,
            selection,
            part: "",
        };
        let start = out.rows.len();
        if platform == "android" {
            out.android(&mut archive, server, &doc, &owners)
        } else {
            out.pc(&mut archive, server, &doc, &owners)
        }
        .with_context(|| format!("转换卡牌 {owner} 失败"))?;
        ensure!(out.rows.len() > start, "卡牌 {owner} 没有可转换的改动");
        for row in &mut out.rows[start..] {
            row["publishedPlatform"] = json!(platform);
            row["publishedServer"] = json!(server);
        }
        if let Some(selection) = selection {
            selection.annotate(owner, &mut out.rows[start..])?;
        }
        (output, converted, used) = (out.zip, out.rows, out.names);
    }
    let bytes = serde_json::to_vec(&converted)?;
    ensure!(bytes.len() <= 4 << 20, "转换后模组清单过大");
    output.start_file(
        "manifest",
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
    )?;
    output.write_all(&bytes)?;
    output.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use atelier_master::index::Asset;

    const SAMPLE: &[u8] =
        include_bytes!("../../../../shared/fixtures/generated/master_memory.bytes");

    // Exercise the same archive, lookup, texture encoder and decoder used by workshop
    // downloads. The reader never imports the output into the game directory.
    #[test]
    #[ignore = "read-only local game assets required"]
    fn portable_portrait_archive_roundtrip() -> Result<()> {
        let scratch = crate::test_tempdir()?;
        let game = std::path::PathBuf::from(std::env::var("ATELIER_SNOW_GAME")?);
        let key = fs::read(std::env::var("ATELIER_FOIL_KEY")?)?;
        let ctx = AtelierContext::open(scratch.path().join("data"), key)?.reader(&game)?;
        let cases = [
            ("90061110", "900611100", 570, 689),
            ("10374120", "103741200", 762, 923),
        ];
        for count in [1, 2] {
            let inputs = &cases[..count];
            let src = scratch.path().join("source.zip");
            let dest = scratch.path().join("converted.zip");
            let mut z = ZipWriter::new(File::create(&src)?);
            let mut rows = vec![];
            let mut ids = vec![];
            for (i, &(owner, art, w, h)) in inputs.iter().enumerate() {
                ids.push(owner);
                let image = atelier_tex::RgbaImage::from_fn(w, h, |x, y| {
                    image::Rgba([
                        (x * 240 / (w - 1)) as u8,
                        (y * 240 / (h - 1)) as u8,
                        60 + 100 * i as u8,
                        255,
                    ])
                });
                let key = format!("images/{i}.png");
                rows.push(
                    json!({"owner":owner, "sourcePlatform":"pc", "sourceServer":"global",
                    "name":format!("{TEXTURES}{art}"), "image":key, "kind":"resource"}),
                );
                z.start_file(i.to_string(), SimpleFileOptions::default())?;
                z.write_all(b"portable artwork has precedence")?;
                z.start_file(key, SimpleFileOptions::default())?;
                z.write_all(&atelier_tex::write_png(&image)?)?;
            }
            z.start_file("manifest", SimpleFileOptions::default())?;
            z.write_all(&serde_json::to_vec(&rows)?)?;
            z.finish()?;
            convert_workshop_cards(&ctx, &src, &mut File::create(&dest)?, &ids, "pc", "global")?;
            let mut output = ZipArchive::new(File::open(dest)?)?;
            let doc: Vec<Value> = serde_json::from_slice(&read(&mut output, "manifest", 65536)?)?;
            assert_eq!(doc.len(), count);
            for (i, row) in doc.iter().enumerate() {
                assert_eq!(row["owner"], ids[i]);
                let name = string(&row["name"])?;
                let bytes = read(&mut output, &i.to_string(), 128 << 20)?;
                let bundle = texture_io::unpack(&ctx, name, &bytes)?;
                let actual = texture_io::texture(&ctx, name, &bundle, false)?.rgba()?;
                let (w, h) = texture_io::original_rgba(&ctx, name)?.dimensions();
                eprintln!("{}: {}x{} -> {w}x{h}", ids[i], inputs[i].2, inputs[i].3);
                assert_eq!(actual.dimensions(), (w, h));
                for (x, y) in [
                    (0, 0),
                    (w - 1, 0),
                    (0, h - 1),
                    (w - 1, h - 1),
                    (w / 2, h / 2),
                ] {
                    let expected = [
                        (x * 240 / (w - 1)) as u8,
                        (y * 240 / (h - 1)) as u8,
                        60 + 100 * i as u8,
                        255,
                    ];
                    for (a, b) in actual[(x, y)].0.into_iter().zip(expected) {
                        assert!(a.abs_diff(b) < 16, "{name} at {x},{y}: {a} vs {b}");
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn selection_is_explicit_and_invalid_parts_never_expand_to_the_entire_package() {
        let id = "a".repeat(32);
        for value in [
            json!(null),
            json!({}),
            json!({"10734120":[]}),
            json!({"10734120":["横幅","横幅"]}),
            json!({"10734120":["不存在"]}),
            json!({"10124110":["卡面"]}),
            json!({"10734120":"全部"}),
        ] {
            assert!(WorkshopSelection::new(&id, 1, &["10734120"], Some(&value)).is_err());
        }
        assert!(WorkshopSelection::new(&id, 0, &["10734120"], None).is_err());
        assert!(WorkshopSelection::new("invalid", 1, &["10734120"], None).is_err());
    }

    #[test]
    fn mixed_sources_keep_only_the_last_owner_of_each_installed_part() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let ctx = AtelierContext::open(tmp.path().join("data"), vec![])?;
        let selected = BTreeSet::from(["10734120".to_owned()]);
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        let record = |id: &str, part: &str, owner: &str| {
            json!({
                "workshop":{"id":id,"modVersion":1},"owner":owner,"workshopPart":part
            })
        };
        let mut batch = Transaction::new(tmp.path());
        workshop_install::stage(
            &ctx,
            &mut batch,
            &[
                record(&a, "卡面", "10734120"),
                record(&a, "语音", "10734120"),
                record(&a, "卡面", "10244110"),
            ],
            &selected,
        )?;
        assert_eq!(workshop_installed(&ctx)?, json!({"items":[]}));
        batch.commit(|_| {})?;
        workshop_install::stage(
            &ctx,
            &mut batch,
            &[record(&b, "卡面", "10734120")],
            &selected,
        )?;
        batch.commit(|_| {})?;
        let data = workshop_installed(&ctx)?;
        assert_eq!(data["items"][0]["id"], a);
        assert_eq!(data["items"][0]["selection"], json!({"10734120":["语音"]}));
        assert_eq!(data["items"][1]["id"], b);
        assert_eq!(data["items"][1]["selection"], json!({"10734120":["卡面"]}));
        workshop_install::forget(&ctx, &mut batch, &selected)?;
        batch.commit(|_| {})?;
        assert_eq!(workshop_installed(&ctx)?, json!({"items":[]}));
        Ok(())
    }

    #[test]
    fn subset_import_does_not_resolve_skipped_members_or_replace_other_parts() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), vec![])?;
        ctx.settings.path = tmp.path().join("backup");
        ctx.persistent = Some(tmp.path().join("game"));
        fs::create_dir_all(tmp.path().join("game"))?;
        let master = tmp.path().join("master");
        fs::write(&master, SAMPLE)?;
        ctx.assets.insert(
            MASTER.into(),
            Asset {
                path: master.clone(),
                seed: 0,
            },
        );
        ctx.cards = load_catalog(SAMPLE)?;
        // First member is unavailable on the target. Only the second card's
        // framing can be installed; the unselected voice intentionally lacks a slot.
        let ordered = ["99999999", "10734120"];
        let id = "b".repeat(32);
        let source = tmp.path().join("android.zip");
        let coords = [0.6_f32; 12];
        let mut zip = ZipWriter::new(File::create(&source)?);
        zip.start_file("payload/0", SimpleFileOptions::default())?;
        zip.write_all(b"unsupported")?;
        zip.start_file("atelier-android.json", SimpleFileOptions::default())?;
        serde_json::to_writer(
            &mut zip,
            &json!({
                "format":"atelier-android","schema":1,"usb":1,"workshop":true,
                "count":2,"sourceServer":"global","resources":[{
                    "owner":"10734120","file":"payload/0","name":"sound/Android/missing.pck",
                    "kind":"voice","media":"1","sha256":digest(b"unsupported")
                }],
                "edits":{"names":{"99999999":"不存在","10734120":"未选卡名"},"fields":{},"homes":{},"stages":{}},
                "artFields":{"107341200":coords,"107341210":coords},
                "fieldOwners":{"107341200":"10734120","107341210":"10734120"}
            }),
        )?;
        zip.finish()?;
        let fields = json!({"10734120":["战场取景"]});
        let choose =
            |version, parts: &Value| WorkshopSelection::new(&id, version, &ordered, Some(parts));
        let selection = choose(1, &fields)?;
        let hash = digest(&fs::read(&source)?);
        let queue = |ctx: &AtelierContext, plan: &WorkshopSelection| {
            queue_workshop_selection(
                ctx,
                &source,
                &ordered,
                "android",
                "global",
                &hash,
                Some(plan),
            )
        };
        assert!(queue(&ctx, &selection)?);
        assert!(!queue(&ctx, &selection)?);
        assert!(queue(&ctx, &choose(1, &json!({"10734120":["语音"]}))?).is_err());
        assert!(queue(&ctx, &choose(1, &json!({"10734120":["横幅","战场取景"]}))?).is_err());
        let token = || -> Result<String> {
            let paths = fs::read_dir(tmp.path().join("data").join("待导入"))?
                .collect::<std::io::Result<Vec<_>>>()?;
            ensure!(paths.len() == 1, "待导入数量不符");
            Ok(paths[0]
                .path()
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .into_owned())
        };
        let chosen = BTreeSet::from(["cards-10734120".to_owned()]);
        let before = |ctx: &AtelierContext| {
            ctx.cards
                .iter()
                .find(|c| c.id == 10734120)
                .unwrap()
                .name
                .clone()
        };
        let old_name = before(&ctx);
        assert_eq!(workshop_installed(&ctx)?, json!({"items":[]}));
        assert_eq!(fs::read(&master)?, SAMPLE);
        let first = token()?;
        assert!(apply_android_inbox(
            &mut ctx,
            &first,
            &BTreeSet::from(["cards-99999999".to_owned()])
        )
        .is_err());
        assert_eq!(workshop_installed(&ctx)?, json!({"items":[]}));
        apply_android_inbox(&mut ctx, &first, &chosen)?;
        assert_eq!(before(&ctx), old_name);
        assert_eq!(
            battle_field::fields(&fs::read(&master)?, Target::Card(10734120))?,
            coords
        );
        assert_eq!(workshop_installed(&ctx)?["items"][0]["selection"], fields);

        // Updating the name from a PC package must keep the earlier Android framing.
        let pc = tmp.path().join("pc.zip");
        let mut zip = ZipWriter::new(File::create(&pc)?);
        let rows = json!([
            {"owner":"99999999","name":MASTER,"kind":"card-name"},
            {"owner":"10734120","name":MASTER,"kind":"card-name"},
            {"owner":"10734120","name":MASTER,"kind":"field","group":0}
        ]);
        for (i, value) in [json!("跳过"), json!("单项更新"), json!(vec![0.3; 12])]
            .iter()
            .enumerate()
        {
            zip.start_file(i.to_string(), SimpleFileOptions::default())?;
            serde_json::to_writer(&mut zip, value)?;
        }
        zip.start_file("manifest", SimpleFileOptions::default())?;
        serde_json::to_writer(&mut zip, &rows)?;
        zip.finish()?;
        let names = choose(2, &json!({"10734120":["卡名"]}))?;
        queue_workshop_selection(
            &ctx,
            &pc,
            &ordered,
            "pc",
            "cn",
            &digest(&fs::read(&pc)?),
            Some(&names),
        )?;
        apply_android_inbox(&mut ctx, &token()?, &chosen)?;
        assert_eq!(before(&ctx), "单项更新");
        assert_eq!(
            battle_field::fields(&fs::read(&master)?, Target::Card(10734120))?,
            coords
        );
        assert_eq!(
            workshop_installed(&ctx)?["items"][0]["versions"],
            json!({"10734120":{"卡名":2,"战场取景":1}})
        );
        assert!(queue(&ctx, &choose(2, &fields)?)?);
        apply_android_inbox(&mut ctx, &token()?, &chosen)?;
        assert_eq!(workshop_installed(&ctx)?["items"][0]["modVersion"], 2);
        let expected = fs::read(&master)?;
        // An unchanged selected component still acknowledges its newer version.
        let same_name = choose(3, &json!({"10734120":["卡名"]}))?;
        queue_workshop_selection(
            &ctx,
            &pc,
            &ordered,
            "pc",
            "cn",
            &digest(&fs::read(&pc)?),
            Some(&same_name),
        )?;
        apply_android_inbox(&mut ctx, &token()?, &chosen)?;
        assert_eq!(fs::read(&master)?, expected);
        let updated = workshop_installed(&ctx)?;
        assert_eq!(
            updated["items"][0]["versions"],
            json!({"10734120":{"卡名":3,"战场取景":2}})
        );
        assert!(queue(&ctx, &selection)?);
        assert!(apply_android_inbox(&mut ctx, &token()?, &chosen).is_err());
        assert_eq!(fs::read(&master)?, expected);
        assert_eq!(workshop_installed(&ctx)?, updated);
        let mut target = tempfile::tempfile()?;
        let android_name = choose(4, &json!({"10734120":["卡名"]}))?;
        convert_selected(
            &ctx,
            &source,
            &mut target,
            &ordered,
            "android",
            "global",
            Some(&android_name),
        )?;
        let view = workshop_inbox_view(&ctx, &mut ZipArchive::new(target)?)?;
        assert_eq!(view["items"][0]["kind"], "name");
        assert_eq!(view["items"][0]["title"], "未选卡名");
        assert_eq!(view["items"][1]["kind"], "summon-name");

        // The latest completed import only changed the version stamp, so
        // restoring it must restore both the card and its previous ledger.
        let list = json!({"action":"versions","key":"10734120"});
        let history = library::request(&mut ctx, &list)?;
        let old = history["previousId"].clone();
        assert!(!old.as_str().unwrap().is_empty());
        let saved = library::request(
            &mut ctx,
            &json!({"action":"save","key":"10734120","name":"组合 A"}),
        )?;
        assert_eq!(library::request(&mut ctx, &list)?["previousId"], old);
        library::request(
            &mut ctx,
            &json!({"action":"switch","key":"10734120","id":old}),
        )?;
        assert_eq!(
            workshop_installed(&ctx)?["items"][0]["versions"],
            json!({"10734120":{"卡名":2,"战场取景":2}})
        );
        let rollback = library::request(&mut ctx, &list)?["previousId"].clone();
        library::request(
            &mut ctx,
            &json!({"action":"switch","key":"10734120","id":rollback}),
        )?;
        assert_eq!(workshop_installed(&ctx)?, updated);
        let first_version = history["versions"].as_array().unwrap().last().unwrap()["id"].clone();
        library::request(
            &mut ctx,
            &json!({"action":"switch","key":"10734120","id":first_version}),
        )?;
        assert_eq!(before(&ctx), old_name);
        assert_eq!(workshop_installed(&ctx)?["items"][0]["selection"], fields);
        library::request(
            &mut ctx,
            &json!({"action":"switch","key":"10734120","id":saved["id"]}),
        )?;
        assert_eq!(before(&ctx), "单项更新");
        assert_eq!(workshop_installed(&ctx)?, updated);
        assert!(library::request(
            &mut ctx,
            &json!({"action":"switch","key":"10734120","id":"../outside"})
        )
        .is_err());
        assert_eq!(workshop_installed(&ctx)?, updated);
        let data = json!({"plans":[{"name":"组合 A"}],"groups":["收藏"]});
        library::request(&mut ctx, &json!({"action":"write","data":data}))?;
        let result = library::request(&mut ctx, &json!({"action":"read"}))?;
        assert_eq!(result["data"], data);
        assert_eq!(result["archived"][0]["key"], "10734120");
        let conflicts = import_conflicts(&ctx, &pc, PackScope::default(), None)?;
        assert!(conflicts
            .iter()
            .any(|s| s.contains("卡名") && s.contains("战场取景")));
        Ok(())
    }

    #[test]
    fn android_normal_and_foil_become_one_native_field_edit() -> Result<()> {
        let tmp = crate::test_tempdir()?;
        let mut ctx = AtelierContext::open(tmp.path().join("data"), vec![])?;
        let path = tmp.path().join("master");
        fs::write(&path, SAMPLE)?;
        ctx.assets.insert(MASTER.into(), Asset { path, seed: 0 });
        ctx.cards = load_catalog(SAMPLE)?;
        let source = tmp.path().join("source.zip");
        let coords = [0.5_f32; 12];
        let mut zip = ZipWriter::new(File::create(&source)?);
        zip.start_file("atelier-android.json", SimpleFileOptions::default())?;
        serde_json::to_writer(
            &mut zip,
            &json!({
                "format":"atelier-android","schema":1,"usb":1,"workshop":true,
                "count":1,"sourceServer":"cn","resources":[],
                "edits":{"names":{},"fields":{},"homes":{},"stages":{}},
                "artFields":{"107341200":coords,"107341210":coords},
                "fieldOwners":{"107341200":"10734120","107341210":"10734120"}
            }),
        )?;
        zip.finish()?;
        let mut output = tempfile::tempfile()?;
        convert_workshop_card(&ctx, &source, &mut output, "10734120", "android", "cn")?;
        let mut converted = ZipArchive::new(output)?;
        assert_eq!(converted.len(), 2);
        let rows: Vec<Value> = serde_json::from_reader(converted.by_name("manifest")?)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["group"], 0);
        assert_eq!(rows[0]["art"], "107341200");
        let field: Value = serde_json::from_reader(converted.by_name("0")?)?;
        let patched = patch(&ctx, SAMPLE, "10734120", "field", Some(0), &field)?;
        for id in [10734120, 10734121] {
            assert_eq!(battle_field::fields(&patched, Target::Card(id))?, coords);
        }
        assert_eq!(fs::read(ctx.master_path()?)?, SAMPLE);
        Ok(())
    }

    #[test]
    fn aliases_are_card_scoped_and_conflicting_values_fail() -> Result<()> {
        let mut links = FieldLinks::from_master(SAMPLE)?;
        let face = |art: &str, variant| VariantFace {
            art: art.into(),
            variant,
            state: 0,
            resource: None,
            label: String::new(),
        };
        let faces = [face("107341200", 0), face("107341202", 1)];
        links
            .variants
            .entry(107341202)
            .or_default()
            .insert("107341212".into());
        assert_eq!(links.group(10734120, &faces, "107341210")?, 0);
        assert_eq!(links.group(10734120, &faces, "107341212")?, 1);
        assert!(links.group(10734120, &faces, "990000010").is_err());
        assert!(links.group(10734120, &faces, "107341214").is_err());
        let mut fields = BTreeMap::new();
        let a = json!(vec![0.5; 12]);
        let b = json!(vec![0.7; 12]);
        assert!(record_field(&mut fields, 0, &a)?);
        assert!(!record_field(&mut fields, 0, &a)?);
        assert!(record_field(&mut fields, 0, &b).is_err());
        assert!(record_field(&mut fields, 1, &b)?);
        assert!(record_field(&mut fields, 1, &json!([1, 2])).is_err());
        Ok(())
    }
}
