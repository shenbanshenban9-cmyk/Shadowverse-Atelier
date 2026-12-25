use atelier_core::{
    cards::{self, CardApplyRequest, CropEdit, ImageEdit, Rename},
    AtelierContext, Result,
};
use clap::{Args, Subcommand};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct Client {
    #[arg(long)]
    data_dir: PathBuf,
    #[arg(long)]
    game_dir: PathBuf,
    #[arg(long)]
    key_file: PathBuf,
}
impl Client {
    pub fn connect(&self) -> Result<AtelierContext> {
        let mut ctx = AtelierContext::open(self.data_dir.clone(), fs::read(&self.key_file)?)?;
        ctx.connect_game(Some(&self.game_dir))?;
        Ok(ctx)
    }
}
#[derive(Subcommand)]
pub enum Card {
    List {
        #[command(flatten)]
        client: Client,
    },
    Slots {
        #[command(flatten)]
        client: Client,
        #[arg(long)]
        card: i64,
    },
    /// JSON changes 的键为从 0 开始的槽位编号，文件路径相对于 spec 所在目录
    Apply {
        #[command(flatten)]
        client: Client,
        #[arg(long)]
        card: i64,
        #[arg(long)]
        spec: PathBuf,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    file: PathBuf,
    donor_asset: Option<String>,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Spec {
    foils: BTreeMap<String, String>,
    changes: BTreeMap<usize, Change>,
    headers: BTreeMap<String, PathBuf>,
    voice_variant: Option<u32>,
    field: Option<CropEdit>,
    variant_fields: BTreeMap<u32, CropEdit>,
    source_variant: Option<u32>,
    name: Option<String>,
    restore: bool,
}
fn request(ctx: &AtelierContext, id: i64, path: &Path) -> Result<CardApplyRequest> {
    let spec: Spec = serde_json::from_slice(&fs::read(path)?)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let rename = match (spec.name, spec.restore) {
        (Some(_), true) => return Err(std::io::Error::other("不能同时改名和还原").into()),
        (_, true) => Some(Rename::Restore),
        (name, false) => name.map(Rename::Set),
    };
    let mut req = CardApplyRequest {
        rename,
        voice_variant: spec.voice_variant,
        field: spec.field,
        variant_fields: spec.variant_fields,
        source_variant: spec.source_variant,
        ..Default::default()
    };
    for (art, action) in spec.foils {
        req.foils
            .insert(art, action.parse().map_err(std::io::Error::other)?);
    }
    if !spec.changes.is_empty() {
        let slots = cards::describe_slots(
            ctx,
            ctx.cards
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| std::io::Error::other("未找到卡牌"))?,
        )?;
        for (index, change) in spec.changes {
            let slot = slots
                .get(index)
                .ok_or_else(|| std::io::Error::other("无效的槽位编号"))?;
            let bytes = fs::read(dir.join(change.file))?;
            if let Some(key) = slot.media_key {
                req.voices.insert(key, bytes);
            } else {
                req.images.insert(
                    slot.asset.clone(),
                    ImageEdit {
                        png: bytes,
                        donor_asset: change.donor_asset,
                    },
                );
            }
        }
    }
    for (art, file) in spec.headers {
        let png = cards::generate_card_header(ctx, id, &art, &fs::read(dir.join(file))?)?;
        if req
            .images
            .insert(
                format!("Card/Header/log_{art}"),
                ImageEdit {
                    png,
                    donor_asset: None,
                },
            )
            .is_some()
        {
            return Err(std::io::Error::other("重复指定横幅").into());
        }
    }
    Ok(req)
}
impl Card {
    pub fn run(self) -> Result<()> {
        let client = match &self {
            Self::List { client } | Self::Slots { client, .. } | Self::Apply { client, .. } => {
                client
            }
        };
        let mut ctx = client.connect()?;
        let result = match self {
            Self::List { .. } => {
                let modified = cards::modified_card_ids(&ctx)?;
                let mut rows = vec![];
                for card in &ctx.cards {
                    let mut row = serde_json::to_value(card)?;
                    row["has_variants"] = ctx.has_variants.contains(&card.id).into();
                    row["modified"] = modified.binary_search(&card.id).is_ok().into();
                    rows.push(row);
                }
                serde_json::Value::Array(rows)
            }
            Self::Slots { card, .. } => {
                let entry = ctx
                    .cards
                    .iter()
                    .find(|c| c.id == card)
                    .ok_or_else(|| std::io::Error::other("未找到卡牌"))?;
                serde_json::to_value(cards::describe_slots(&ctx, entry)?)?
            }
            Self::Apply { card, spec, .. } => {
                let req = request(&ctx, card, &spec)?;
                serde_json::to_value(cards::apply_card_edits(&mut ctx, card, req)?)?
            }
        };
        println!("{result}");
        Ok(())
    }
}
