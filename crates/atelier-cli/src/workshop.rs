use crate::card::Client;
use atelier_core::{
    cards::{apply_card_edits, CardApplyRequest},
    cross_server::{cross_server_transfer, CrossServerKind},
    foil::FoilAction,
    home,
    stages::{self, StageRecipe},
    Result,
};
use clap::{Args, Subcommand};
use std::{fs, path::PathBuf};

#[derive(Subcommand)]
pub enum Foil {
    Apply {
        #[command(flatten)]
        client: Client,
        #[arg(long)]
        card: i64,
        #[arg(long)]
        art: String,
        #[arg(long)]
        action: FoilAction,
    },
}
impl Foil {
    pub fn run(self) -> Result<()> {
        let Self::Apply {
            client,
            card,
            art,
            action,
        } = self;
        let mut req = CardApplyRequest::default();
        req.foils.insert(art, action);
        println!(
            "{}",
            serde_json::to_string(&apply_card_edits(&mut client.connect()?, card, req)?)?
        );
        Ok(())
    }
}
#[derive(Subcommand)]
pub enum Stage {
    Apply {
        #[command(flatten)]
        client: Client,
        #[arg(long)]
        stage: u32,
        #[arg(long)]
        image: PathBuf,
        #[arg(long)]
        compatibility: bool,
        #[arg(long, default_value_t = 1024)]
        compatibility_size: u32,
        #[arg(long)]
        neutral_post: bool,
        #[arg(long, allow_negative_numbers = true, default_value_t = 0.)]
        post_exposure: f32,
        #[arg(long, hide = true)]
        max_face_size: Option<u32>,
    },
    Restore {
        #[command(flatten)]
        client: Client,
        #[arg(long)]
        stage: u32,
    },
}
impl Stage {
    pub fn run(self) -> Result<()> {
        let n = match self {
            Self::Apply {
                client,
                stage,
                image,
                compatibility,
                compatibility_size,
                neutral_post,
                post_exposure,
                max_face_size,
            } => stages::apply_stage_backdrop(
                &client.connect()?,
                stage,
                &fs::read(image)?,
                &StageRecipe {
                    compatibility,
                    compatibility_size,
                    neutral_post,
                    post_exposure,
                    max_face_size,
                    ..Default::default()
                },
            )?,
            Self::Restore { client, stage } => stages::restore_stage(&client.connect()?, stage)?,
        };
        println!("{n}");
        Ok(())
    }
}
#[derive(Subcommand)]
pub enum Home {
    Apply {
        #[command(flatten)]
        client: Client,
        #[arg(long)]
        target: u32,
        #[arg(long)]
        donor: u32,
    },
    Restore {
        #[command(flatten)]
        client: Client,
        #[arg(long)]
        target: u32,
    },
    List {
        #[command(flatten)]
        client: Client,
    },
}
impl Home {
    pub fn run(self) -> Result<()> {
        match self {
            Self::Apply {
                client,
                target,
                donor,
            } => println!(
                "{}",
                home::commit_home_replacement(&client.connect()?, target, donor)?
            ),
            Self::Restore { client, target } => {
                println!("{}", home::restore_home(&client.connect()?, target)?)
            }
            Self::List { client } => println!(
                "{}",
                serde_json::to_string(&home::list_home_entries(&client.connect()?)?)?
            ),
        }
        Ok(())
    }
}
#[derive(Args)]
pub struct Cross {
    #[command(flatten)]
    client: Client,
    #[arg(long,value_parser=["card","stage","home"])]
    kind: String,
    #[arg(long)]
    id: i64,
}
impl Cross {
    pub fn run(self) -> Result<()> {
        let kind = match self.kind.as_str() {
            "stage" => CrossServerKind::Stage(self.id.try_into()?),
            "home" => CrossServerKind::Home(self.id.try_into()?),
            _ => CrossServerKind::Card(self.id),
        };
        println!("{}", cross_server_transfer(&self.client.connect()?, kind)?);
        Ok(())
    }
}
