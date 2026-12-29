use super::*;
use std::{collections::HashMap, fs::File, io::Read};
use zip::ZipArchive;

fn open(ctx: &AtelierContext, id: &str) -> Result<(ZipArchive<File>, Value, u64, u128)> {
    ensure!(
        id.len() == 32 && id.bytes().all(|b| matches!(b,b'a'..=b'f'|b'0'..=b'9')),
        "无效编号"
    );
    let path = ctx.data_dir.join("待导入").join(format!("{id}.zip"));
    let file = File::open(path)?;
    let stat = file.metadata()?;
    let stamp = stat
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as u128
        * 1000;
    let mut zip = ZipArchive::new(file)?;
    if zip.index_for_name("atelier-pc.json").is_none() {
        let view = atelier_core::packs::workshop_inbox_view(ctx, &mut zip)?;
        return Ok((zip, view, stat.len(), stamp));
    }
    let manifest = {
        let raw = zip.by_name("atelier-pc.json")?;
        ensure!(raw.size() <= 4 * 1024 * 1024, "清单过大");
        let manifest: Value = serde_json::from_reader(raw.take(4 * 1024 * 1024 + 1))?;
        ensure!(
            manifest["schema"] == 1
                && manifest["count"]
                    .as_u64()
                    .is_some_and(|n| (1..=10000).contains(&n)),
            "模组格式错误"
        );
        manifest
    };
    Ok((zip, manifest, stat.len(), stamp))
}

pub fn request(ctx: &AtelierContext, req: &Value) -> Result<Vec<u8>> {
    let id = req["id"].as_str().context("无效文件编号")?;
    let (mut zip, manifest, size, stamp) = open(ctx, id)?;
    if req["op"] == "inbox-summary" {
        return Ok(to_vec(&summary(id, &manifest, size))?);
    }
    let resources = manifest["items"].as_array().context("缺少模组清单")?;
    if req["op"] == "inbox-preview" {
        let number = req["item"].as_u64().context("无效资源编号")?;
        let entry = resources.get(number as usize).context("无效资源编号")?;
        ensure!(
            matches!(entry["kind"].as_str(), Some("image" | "stage")),
            "无效预览资源"
        );
        let file = zip.by_name(entry["file"].as_str().context("缺少文件路径")?)?;
        ensure!(file.size() <= 64_000_000, "资源过大");
        let mut data = Vec::new();
        file.take(64_000_001).read_to_end(&mut data)?;
        ensure!(data.starts_with(b"\x89PNG\r\n\x1a\n"), "无效预览资源");
        return Ok(data);
    }
    let cards: Vec<Value> = serde_json::from_slice(&catalog::catalog(ctx)?)?;
    let by_id = cards
        .iter()
        .enumerate()
        .map(|(i, c)| (c["id"].as_i64(), (i, c)))
        .collect::<HashMap<_, _>>();
    let mut indices = HashMap::new();
    let mut items: Vec<Value> = vec![];
    for (i, resource) in resources.iter().enumerate() {
        let kind = resource["kind"].as_str().context("无效资源类型")?;
        let cid = positive_id(&resource["id"])?;
        let group = match kind {
            "home" => "homes",
            "leader" => "leaders",
            "stage" => "stages",
            _ => "cards",
        };
        let (index, card) = by_id
            .get(&Some(cid))
            .map(|(i, c)| (Some(*i), *c))
            .unwrap_or((None, &Value::Null));
        let position=*indices.entry((group,cid)).or_insert_with(||{
            let name=match group {
                "homes"=>format!("主界面 {cid}"),
                "leaders"=>format!("主战者 {cid}"),
                "stages"=>format!("场地 {cid}"),
                _=>card["name"].as_str().map(str::to_owned).unwrap_or_else(||cid.to_string()),
            };
            items.push(json!({"id":cid.to_string(),"name":name,"group":group,"typ":card["typ"].as_i64().unwrap_or(0),"tags":[],"cover":""}));
            items.len()-1
        });
        let item = &mut items[position];
        let name = resource["name"].as_str().unwrap_or("");
        let tag = match kind {
            "image" if name.contains("Header/") => "横幅",
            "image" if name.contains("IconCrest/") => "纹章",
            "image" if name.contains("UI/Emblem/") => "信仰",
            "image" => "卡图",
            "name" => "卡名",
            "summon-name" => "召唤物",
            "voice" => "语音",
            "foil" => "闪卡",
            "field" => "战场取景",
            "home" => "主界面",
            "leader" => "主战者",
            "stage" => "背景",
            _ => "其他",
        };
        let tags = item["tags"].as_array_mut().unwrap();
        if !tags.iter().any(|value| value == tag) {
            tags.push(json!(tag));
        }
        if kind == "name" {
            item["name"] = json!(resource["title"].as_str().context("无效卡名")?);
        }
        if kind == "leader" {
            let donor = positive_id(&resource["donor"])?;
            let classic = resource["classic"] == true;
            item["cover"] = json!(if classic {
                format!("classic-thumb?id={donor}")
            } else {
                format!("leader-picture?slot=0&id={donor}&original=1")
            });
            item["name"] = json!(format!(
                "主战者 {cid} → {}{donor}",
                if classic { "一代 " } else { "" }
            ));
        }
        if kind == "home" {
            item["cover"] = json!(format!(
                "home-cover?id={}&original=1",
                positive_id(&resource["donor"])?
            ));
        }
        if matches!(kind, "image" | "stage")
            && (item["cover"] == ""
                || card["art"]
                    .as_str()
                    .is_some_and(|art| name.ends_with(&format!("/{art}"))))
        {
            item["cover"] = json!(format!("mod-inbox?id={id}&item={i}"));
        }
        if let Some(index) = index.filter(|_| group == "cards") {
            item["original"] = card["originalName"].clone();
            item["fallback"] = json!(format!("art?i={index}"));
        }
    }
    let mut reply = summary(id, &manifest, size);
    reply["items"] = json!(items);
    reply["time"] = json!(stamp);
    Ok(to_vec(&reply)?)
}

fn summary(id: &str, manifest: &Value, size: u64) -> Value {
    json!({"id":id,"count":manifest["count"],"size":size,
        "workshop":manifest["workshop"]==true,
        "publishedPlatform":manifest["publishedPlatform"],"publishedServer":manifest["publishedServer"],
        "targetServer":manifest["targetServer"],
        "labels":manifest["labels"].as_array().into_iter().flatten().take(50).collect::<Vec<_>>(),
        "warnings":manifest["warnings"].as_array().into_iter().flatten().take(50).collect::<Vec<_>>()})
}
fn positive_id(value: &Value) -> Result<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| *n > 0)
        .context("无效模组编号")
}
