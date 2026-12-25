//! 离线资源编辑与差分验证入口。
mod card;
mod pack;
mod tex;
mod unity;
mod voice;
mod workshop;

use atelier_master::{
    battle_field::{self, Coordinates, FieldEdit, Target},
    catalog::load_catalog,
    crypto,
    master_memory::MasterMemory,
    rename,
    schema::{CardMaster, CardText, MasterTextLabel},
};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(version = atelier_core::VERSION, about = "离线资源与 MasterMemory 工具")]
struct Args {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// 卡牌目录、槽位与原子编辑
    #[command(subcommand)]
    Card(card::Card),
    #[command(subcommand)]
    Foil(workshop::Foil),
    #[command(subcommand)]
    Stage(workshop::Stage),
    #[command(subcommand)]
    Home(workshop::Home),
    Cross(workshop::Cross),
    /// 配置包导出、导入、还原与加解密
    #[command(subcommand)]
    Pack(pack::Pack),
    /// 加解密资源，跳过前 0x100 字节
    Xor {
        #[arg(long = "in")]
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        base_hex: String,
        #[arg(long, allow_negative_numbers = true)]
        seed: i64,
    },
    /// 查看和编辑 MasterMemory
    #[command(subcommand)]
    Master(Master),
    /// 纹理编解码、天空盒投影和横幅合成
    #[command(subcommand)]
    Tex(tex::Tex),
    /// 查看、编辑和合并 UnityFS 资源包
    #[command(subcommand)]
    Unity(unity::Unity),
    /// 查看和替换 Wwise 语音包中的音轨
    #[command(subcommand)]
    Voice(voice::Voice),
}
#[derive(Subcommand)]
enum Master {
    /// 输出表行数、各状态卡牌名与取景坐标、聚合卡库 JSON
    Inspect { input: PathBuf },
    /// 写入以逗号分隔的十二个坐标
    PatchFields {
        input: PathBuf,
        #[arg(long)]
        card: i64,
        #[arg(long, allow_hyphen_values = true, value_parser = parse_coordinates)]
        values: Coordinates,
        #[arg(long)]
        out: PathBuf,
    },
    /// 修改卡名和相关说明，可同时修改召唤物名
    Rename {
        input: PathBuf,
        #[arg(long)]
        card: i64,
        #[arg(long)]
        name: String,
        #[arg(long)]
        summon: Option<String>,
        #[arg(long)]
        out: PathBuf,
    },
}

fn parse_coordinates(input: &str) -> Result<Coordinates, String> {
    input
        .split(',')
        .map(|part| {
            // 与旧版一致，先检查输入范围，再舍入到 float32。
            part.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.abs() <= 10.)
                .map(|v| v as f32)
                .ok_or_else(|| format!("无效坐标 {part}"))
        })
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| "需要 12 个坐标".into())
}

fn inspect(data: &[u8]) -> atelier_master::Result<serde_json::Value> {
    let master = MasterMemory::parse(data)?;
    let tables = master
        .toc()
        .keys()
        .map(|name| Ok((name, master.row_count(name)?)))
        .collect::<atelier_master::Result<BTreeMap<_, _>>>()?;
    let coords = battle_field::resource_fields(&master)?;
    let labels: BTreeMap<_, _> = MasterTextLabel::read(&master)?
        .into_iter()
        .map(|r| (r.key, r.text))
        .collect();
    let texts: BTreeMap<_, _> = CardText::read(&master)?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let rows = CardMaster::read(&master)?;
    let cards = rows
        .iter()
        .map(|c| {
            let name = texts
                .get(&c.text)
                .and_then(|text| labels.get(&text.name))
                .or_else(|| labels.get(&format!("CN_{}", c.id)))
                .cloned()
                .unwrap_or_else(|| c.id.to_string());
            json!({"id":c.id,"name":name,"resourceId":c.resource,"fields":coords.get(&c.resource)})
        })
        .collect::<Vec<_>>();
    let by_id: BTreeMap<_, _> = rows.iter().map(|c| (c.id, c)).collect();
    let description = |id: i64| {
        by_id
            .get(&id)
            .and_then(|card| texts.get(&card.text))
            .and_then(|text| labels.get(&text.description))
            .or_else(|| labels.get(&format!("SD_{id}_01")))
            .map(String::as_str)
            .unwrap_or_default()
    };
    let mut catalog = Vec::new();
    for entry in load_catalog(data)? {
        let mut row = serde_json::to_value(&entry)?;
        let mut effects = vec![description(entry.id)];
        if let Some(pair) = by_id.get(&entry.id).map(|c| c.pair).filter(|&id| id != 0) {
            let evolved = description(pair);
            if !evolved.is_empty() && evolved != effects[0] {
                effects.push(evolved);
            }
        }
        row["printingId"] = json!(entry.printing_id);
        row["effects"] = json!(effects);
        catalog.push(row);
    }
    Ok(json!({"tables":tables,"cards":cards,"catalog":catalog}))
}
fn run(matches: &clap::ArgMatches) -> Result<(), Box<dyn std::error::Error>> {
    match Args::from_arg_matches(matches)?.command {
        Command::Card(card) => card.run()?,
        Command::Foil(foil) => foil.run()?,
        Command::Stage(stage) => stage.run()?,
        Command::Home(home) => home.run()?,
        Command::Cross(cross) => cross.run()?,
        Command::Pack(pack) => pack.run()?,
        Command::Tex(tex) => tex.run()?,
        Command::Unity(unity) => unity.run()?,
        Command::Voice(voice) => voice.run(matches)?,
        Command::Xor {
            input,
            out,
            base_hex,
            seed,
        } => {
            let mut bytes = fs::read(input)?;
            crypto::xor_in_place(
                &mut bytes,
                &crypto::build_keystream(&hex::decode(base_hex)?, seed)?,
            )?;
            fs::write(out, bytes)?;
        }
        Command::Master(Master::Inspect { input }) => println!("{}", inspect(&fs::read(input)?)?),
        Command::Master(Master::PatchFields {
            input,
            card,
            values,
            out,
        }) => {
            let data = fs::read(input)?;
            let target = Target::Card(card);
            let edit = FieldEdit::new(battle_field::fields(&data, target)?, values);
            fs::write(out, battle_field::patch_fields(&data, target, &edit)?)?;
        }
        Command::Master(Master::Rename {
            input,
            card,
            name,
            summon,
            out,
        }) => {
            let mut data = rename::rename_card(&fs::read(input)?, card, &name, None)?;
            if let Some(title) = summon {
                data = rename::rename_summon(&data, &title)?;
            }
            fs::write(out, data)?;
        }
    }
    Ok(())
}
fn main() -> ExitCode {
    if std::env::args_os().len() == 1 {
        return match Args::command().print_help() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if let Err(err) = run(&Args::command().get_matches()) {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[test]
fn coordinates_checked_before_rounding() {
    for bad in ["NaN", "inf", "-10.00000001", "10.01"] {
        assert!(parse_coordinates(&[bad; 12].join(",")).is_err());
    }
    assert!(parse_coordinates("1,2").is_err());
    assert_eq!(
        parse_coordinates(&["-10"; 12].join(",")).unwrap(),
        [-10.; 12]
    );
}

#[test]
fn inspect_resolves_shared_card_text() {
    let data = include_bytes!("../../../shared/fixtures/generated/master_memory.bytes");
    let report = inspect(data).unwrap();
    let row = report["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == 10734121)
        .unwrap();
    assert_eq!(row["name"], "测试随从");
    let entry = &report["catalog"][0];
    assert!(entry.get("printingId").is_some());
    assert_eq!(entry["effects"], json!(["召唤『纸偶』。"]));
}

#[test]
fn version_matches_core() {
    assert_eq!(env!("CARGO_PKG_VERSION"), atelier_core::VERSION);
}
