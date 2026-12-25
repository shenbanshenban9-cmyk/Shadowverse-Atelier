use atelier_audio::pck::{self, MediaKey};
use clap::{ArgMatches, Subcommand};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, error::Error, fs, path::PathBuf};

#[derive(Subcommand)]
pub enum Voice {
    /// 输出目录、物理顺序的音轨摘要和事件标签
    Inspect {
        input: PathBuf,
        #[arg(long, value_name = "NAME=LABEL", value_parser = parse_event)]
        event: Vec<(String, String)>,
    },
    /// 每个替换项按 --bank ID [--media ID] --wem FILE 排列，可重复指定
    Replace {
        input: PathBuf,
        #[arg(long, required = true)]
        bank: Vec<u32>,
        #[arg(long)]
        media: Vec<u32>,
        #[arg(long, required = true)]
        wem: Vec<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
}

fn parse_event(arg: &str) -> Result<(String, String), String> {
    arg.split_once('=')
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, label)| (name.into(), label.into()))
        .ok_or_else(|| "事件需写成 NAME=LABEL".into())
}

impl Voice {
    pub fn run(self, matches: &ArgMatches) -> Result<(), Box<dyn Error>> {
        match self {
            Self::Inspect { input, event } => {
                let bytes = fs::read(input)?;
                let entries = pck::entries(&bytes)
                    .into_iter()
                    .map(|r| (r.start, r.size, r.offset, r.media_id, r.align))
                    .collect::<Vec<_>>();
                let slots = pck::ordered_media(&bytes)?
                    .into_iter()
                    .map(|(key, value)| {
                        let sha256 = hex::encode(Sha256::digest(value));
                        json!({"key": [key.bank, key.media], "sha256": sha256})
                    })
                    .collect::<Vec<_>>();
                let labels = pck::labels(&bytes, &event.into_iter().collect());
                println!(
                    "{}",
                    json!({"entries": entries, "slots": slots, "labels": labels})
                );
            }
            Self::Replace {
                input,
                bank,
                media,
                wem,
                out,
            } => {
                let args = matches
                    .subcommand_matches("voice")
                    .and_then(|m| m.subcommand_matches("replace"))
                    .ok_or("缺少替换参数")?;
                let keys = replacement_keys(args, bank, media)?;
                let mut changes = BTreeMap::new();
                for (key, file) in keys.into_iter().zip(wem) {
                    if changes.insert(key, fs::read(file)?).is_some() {
                        return Err(format!("重复的语音资源 {key:?}").into());
                    }
                }
                fs::write(out, pck::replace_media(&fs::read(input)?, &changes)?)?;
            }
        }
        Ok(())
    }
}

// clap 按参数名收集值。按出现位置把可选的 --media 归入对应的 --bank 和 --wem 之间。
fn replacement_keys(
    args: &ArgMatches,
    banks: Vec<u32>,
    media: Vec<u32>,
) -> Result<Vec<MediaKey>, &'static str> {
    const USAGE: &str = "每个替换项需按 --bank ID [--media ID] --wem FILE 排列";
    let starts = args.indices_of("bank").ok_or(USAGE)?;
    let mut ends = args.indices_of("wem").ok_or(USAGE)?;
    let mut ids = args
        .indices_of("media")
        .into_iter()
        .flatten()
        .zip(media)
        .peekable();
    let mut keys = Vec::new();
    let mut previous = 0;
    for (start, bank) in starts.zip(banks) {
        let end = ends.next().ok_or(USAGE)?;
        if previous >= start || start >= end {
            return Err(USAGE);
        }
        let media = ids
            .next_if(|&(pos, _)| start < pos && pos < end)
            .map(|(_, id)| id);
        keys.push(MediaKey { bank, media });
        previous = end;
    }
    if ends.next().is_some() || ids.next().is_some() {
        return Err(USAGE);
    }
    Ok(keys)
}

#[test]
fn group_optional_media_by_argument_position() {
    use clap::{CommandFactory, FromArgMatches};
    let keys = |options: &str| {
        let command = crate::Args::command();
        let prefix = [
            "atelier-cli",
            "voice",
            "replace",
            "sample.pck",
            "--out",
            "out.pck",
        ];
        let args = command
            .try_get_matches_from(prefix.into_iter().chain(options.split_whitespace()))
            .unwrap();
        let voice = args.subcommand_matches("voice").unwrap();
        let Voice::Replace { bank, media, .. } = Voice::from_arg_matches(voice).unwrap() else {
            unreachable!()
        };
        replacement_keys(voice.subcommand_matches("replace").unwrap(), bank, media)
    };
    assert_eq!(
        keys("--bank 101 --media 202 --wem a --bank 201 --wem b").unwrap(),
        [
            MediaKey {
                bank: 101,
                media: Some(202)
            },
            MediaKey {
                bank: 201,
                media: None
            },
        ]
    );
    for bad in [
        "--bank 1 --wem a --media 2",
        "--bank 1 --bank 2 --wem a --wem b",
        "--bank 1 --wem a --bank 2",
        "--bank 1 --media 2 --media 3 --wem a",
    ] {
        assert!(keys(bad).is_err());
    }
}
