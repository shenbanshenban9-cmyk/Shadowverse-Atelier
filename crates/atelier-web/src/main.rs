//! Private stdio transport. No network listener or paths supplied by the web page.
pub(crate) mod catalog;
pub(crate) mod commit;
mod foil_preview;
mod home_preview;
pub(crate) mod inbox;
mod leader_view;
mod legacy;
mod link;
mod settings;
pub(crate) mod updates;
pub(crate) mod usb;
use anyhow::{bail, ensure, Context, Result};
use atelier_audio::{codec::ExternalTools, pck};
use atelier_core::{cards, home, stages, texture_io as tex, AtelierContext};
use atelier_master::battle_field::{fields, Target};
use atelier_tex::write_png;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, to_vec, Value};
use std::{
    env, fs,
    io::{self, BufRead, Write},
    path::PathBuf,
};

pub(crate) fn request(ctx: &AtelierContext, tools: &ExternalTools, req: &Value) -> Result<Vec<u8>> {
    let op = req["op"].as_str().context("missing op")?;
    let number = |key: &str| -> Result<u32> {
        Ok(req[key].as_u64().context("missing integer")?.try_into()?)
    };
    let text = |key: &str| req[key].as_str().context("missing name");
    let card = || {
        ctx.cards
            .get(req["i"].as_u64().context("missing card")? as usize)
            .context("unknown card")
    };
    match op {
        "leader-list" | "leader-picture" | "leader-detail" | "leader-wav" | "leader-spine" => {
            leader_view::read(ctx, tools, req)
        }
        "voice-original" | "listen" | "audio-convert" => {
            let mut slots = cards::slot_index(ctx, card()?)?;
            cards::append_style_voices(ctx, card()?, &mut slots);
            let s = slots
                .get(number("slot")? as usize)
                .context("语音槽不存在")?;
            let key = s.media_key.as_ref().context("不是语音槽")?;
            let file = if op == "listen" {
                ctx.assets[&s.asset].path.clone()
            } else {
                tex::original_path(ctx, &s.asset)?
            };
            let wem = pck::media_slots(&fs::read(file)?)?
                .remove(key)
                .context("找不到语音")?;
            if op == "listen" {
                return Ok(tools.decode_wem_to_wav(&wem)?);
            }
            if op == "audio-convert" {
                let output = tools.convert_wav_to_wem(&B64.decode(text("audio")?)?, &wem)?;
                return Ok(to_vec(&json!({"wem":B64.encode(output)}))?);
            }
            Ok(wem)
        }
        "audio-preview" => Ok(tools.decode_wem_to_wav(&B64.decode(text("audio")?)?)?),
        "variant-audio" => cards::load_variant_voice_plan(ctx, card()?, number("group")?)?
            .audio
            .remove(&(number("slot")? as usize))
            .context("无对应的异画语音"),
        "foil-library" => {
            use atelier_core::foil::custom;
            let art = text("art")?;
            ensure!(
                cards::variant_faces(ctx, card()?)
                    .iter()
                    .any(|f| f.art == art),
                "卡面不属于当前卡牌"
            );
            Ok(to_vec(
                &json!({"textures":custom::library(ctx),"mode":custom::installed(ctx,art)?}),
            )?)
        }
        "foil-texture" => Ok(write_png(&atelier_core::foil::custom::image(
            ctx,
            text("tex")?,
        )?)?),
        "foil-native" => foil_preview::native(ctx, req),
        "foil-preview" => foil_preview::material(ctx, req),
        "foil-check" => {
            use atelier_core::foil::{foil_requires_common_fallback, FoilAction};
            let art = text("art")?;
            let faces = cards::variant_faces(ctx, card()?);
            ensure!(faces.iter().any(|f| f.art == art));
            let action = text("action")?
                .parse::<FoilAction>()
                .map_err(anyhow::Error::msg)?;
            if let FoilAction::DonorArt(d) = &action {
                ensure!(faces.iter().any(|f| f.art == *d));
            }
            Ok(to_vec(
                &json!({"requiresCommon":foil_requires_common_fallback(ctx,art,&action)?}),
            )?)
        }
        "inbox-summary" | "inbox-list-item" | "inbox-preview" => inbox::request(ctx, req),
        "hero-asset" => {
            use atelier_unity::{ClassId, SerializedFile};
            let filename = text("file")?;
            let bundle = tex::load_original_bundle(ctx, "Prefabs/LeaderSkin/class_1223")?;
            for entry in bundle.files.iter().filter(|entry| entry.is_serialized()) {
                let file = SerializedFile::parse(&entry.data)?;
                for (&id, object) in file.objects() {
                    if !matches!(object.class_id, ClassId::TEXTURE_2D | ClassId::TEXT_ASSET) {
                        continue;
                    }
                    let value = file.read_tree(id)?;
                    let name = value.get("m_Name")?.as_str()?;
                    if name == "class_1223" && filename == "hero.png" {
                        return Ok(write_png(&tex::read_texture_rgba(&bundle, name)?.0)?);
                    }
                    if (name == "class_1223.atlas" && filename == "hero.atlas")
                        || (name == "class_1223.skel" && filename == name)
                    {
                        let raw = value.get("m_Script")?.bytes()?;
                        return Ok(if filename.ends_with(".atlas") {
                            String::from_utf8(raw.to_vec())?
                                .replace("class_1223.png", "hero.png")
                                .into_bytes()
                        } else {
                            raw.to_vec()
                        });
                    }
                }
            }
            bail!("游戏立绘资源不完整")
        }
        "home-tile" => {
            let filename = text("file")?;
            let name = match filename {
                "tile0.webp" => "Assets/_Wizard2Resources/Card/Textures/108441203",
                "tile1.webp" => "Battle/Textures/FieldLow/Field03",
                _ => bail!("无效主页图"),
            };
            let image = tex::original_rgba(ctx, name)?;
            let image = if filename == "tile0.webp" {
                atelier_tex::resize_lanczos3(&image, 848, 1024)?
            } else {
                image
            };
            Ok(write_png(&image)?)
        }
        "catalog" => catalog::catalog(ctx),
        "mod-disabled" => atelier_core::packs::suspended::preview(ctx, text("key")?),
        "mod-version-cover" => {
            atelier_core::packs::library::preview(ctx, text("key")?, text("version")?)
        }
        "mod-list" => catalog::shelf(ctx, req["key"].as_str()),
        "stages" => Ok(to_vec(&stages::discover_stage_ids(&ctx.assets))?),
        "stage-cover" => stages::stage_cover_png(ctx, number("stage")?),
        "stage-layers" | "stage-image" => {
            let layer = req["layer"].as_u64().unwrap_or(0) as usize;
            let layers =
                stages::stage_layers(ctx, number("stage")?, layer >= 2 || req["detail"] == true)?;
            if op == "stage-layers" {
                return Ok(to_vec(&layers.iter().map(|x| &x.1).collect::<Vec<_>>())?);
            }
            let (asset, name) = layers.get(layer).context("unknown layer")?;
            Ok(write_png(
                &tex::read_texture_rgba(&tex::load_bundle(ctx, asset)?, name)?.0,
            )?)
        }
        "home-list" => {
            let pending = home::recovery::pending(ctx)?;
            let items: Vec<_> = home::list_home_entries(ctx)?
                .into_iter()
                .map(|h| {
                    json!({
                        "id":h.id, "name":h.name, "available":h.available, "voice":h.has_voice,
                        "modified":h.modified, "pending":pending.contains(&h.id)
                    })
                })
                .collect();
            Ok(to_vec(&items)?)
        }
        "mod-stage" => {
            let stage = number("stage")?;
            if req["original"] == true {
                let name = format!("Battle/Textures/FieldLow/Field{stage:02}");
                return Ok(write_png(&tex::original_rgba(ctx, &name)?)?);
            }
            if let Some(recipe) = stages::installed_recipe(ctx, stage)? {
                return stages::crop_stage_source(&recipe, 16. / 9.);
            }
            if let Ok(image) = stages::installed_backdrop(ctx, stage, 1280) {
                return Ok(write_png(&image)?);
            }
            let name = format!("Battle/Textures/FieldLow/Field{stage:02}");
            Ok(write_png(&tex::current_rgba(ctx, &name)?)?)
        }
        "mod-home" => home::home_preview_png(ctx, number("id")?, req["original"] == true),
        "stage-recipe" => {
            ensure!(number("layer")? == 0);
            Ok(to_vec(
                &stages::installed_recipe(ctx, number("stage")?)?.map_or(json!({}), |r| json!(r)),
            )?)
        }
        "card-hover" => {
            let c = card()?;
            let mut choices = vec![];
            for face in cards::variant_faces(ctx, c)
                .iter()
                .filter(|f| f.variant == 0 && (c.typ == 1 || f.state == 0))
            {
                let plain = format!("Assets/_Wizard2Resources/Card/Textures/{}", face.art);
                let material = format!("Card/Materials/{}_M", face.art);
                let name = if ctx.assets.contains_key(&plain) {
                    &plain
                } else {
                    &material
                };
                if ctx.assets.get(name).is_some_and(|a| a.path.is_file()) {
                    choices.push(
                        json!({"label":face.label,"url":format!("card-hover-image?i={}&art={}",
                        number("i")?,face.art)}),
                    );
                }
            }
            Ok(to_vec(&json!({"name":c.name,"faces":choices}))?)
        }
        "card-hover-image" => cards::card_comparison_png(
            ctx,
            card()?.id,
            text("art")?,
            req["large"] == true,
            req["original"] == true,
        ),
        "home-preview" | "home-file" => home_preview::get(ctx, req),
        "home-cover" if req["original"] == true => {
            home::original_home_cover_png(ctx, number("id")?)
        }
        "home-cover" => home::home_cover_png(ctx, number("id")?),
        "home-still" => home::home_preview_png(ctx, number("id")?, req["original"] == true),
        "modified-cards" => {
            let mut ids: Vec<_> = cards::modified_card_ids_for(ctx, req["id"].as_i64())?
                .iter()
                .map(ToString::to_string)
                .collect();
            ids.sort();
            Ok(to_vec(&ids)?)
        }
        "slots" => {
            card()?;
            catalog::slots(ctx, number("i")? as usize)
        }
        "variant-voice" => Ok(to_vec(&cards::variant_voice_plan(
            ctx,
            card()?,
            number("group")?,
        )?)?),
        "field" | "field-default" | "variant-field" => {
            let c = card()?;
            let data = if op == "field-default" {
                fs::read(tex::original_path(ctx, atelier_core::context::MASTER)?)?
            } else {
                fs::read(ctx.master_path()?)?
            };
            let group = number("variant")?;
            let base = Target::Card(c.id);
            let target = if group == 0 {
                base
            } else {
                Target::Resource(cards::variant_resource(ctx, c, group)?)
            };
            let after = fields(&data, target)?;
            if op != "variant-field" {
                return Ok(to_vec(&after.map(f64::from))?);
            }
            Ok(to_vec(
                &json!({"before":fields(&data,base)?.map(f64::from),"after":after.map(f64::from)}),
            )?)
        }
        "alignment" | "header" => {
            let c = card()?;
            let slots = cards::slot_index(ctx, c)?;
            let entry = slots
                .get(number("slot")? as usize)
                .context("横幅槽不存在")?;
            if op == "header" {
                ensure!(entry.kind == cards::SlotKind::Face);
                return cards::generate_card_header(
                    ctx,
                    c.id,
                    &entry.art,
                    &B64.decode(text("image")?)?,
                );
            }
            ensure!(entry.kind == cards::SlotKind::Header);
            let face = slots
                .iter()
                .find(|s| s.kind == cards::SlotKind::Face && s.art == entry.art)
                .context("无对应卡面")?;
            let source = tex::original_rgba(ctx, &face.asset)?;
            let header = tex::original_rgba(ctx, &entry.asset)?;
            Ok(to_vec(
                &atelier_tex::header::header_transform(&source, &header).0,
            )?)
        }
        "art" => {
            let img = tex::current_rgba(ctx, &format!("Card/Header/log_{}", card()?.art))?;
            Ok(atelier_tex::header::trim_png(&write_png(&img)?)?)
        }
        "texture" => {
            let asset = text("asset")?;
            if asset.starts_with("Card/Materials/") {
                let img = if req["original"] == true {
                    tex::original_rgba(ctx, asset)?
                } else {
                    tex::current_rgba(ctx, asset)?
                };
                return Ok(write_png(&img)?);
            }
            let bundle = if req["original"] == true {
                tex::load_original_bundle(ctx, asset)?
            } else {
                tex::load_bundle(ctx, asset)?
            };
            Ok(write_png(
                &tex::read_texture_rgba(&bundle, text("name")?)?.0,
            )?)
        }
        "fieldpic" => {
            let filename = text("file")?.strip_suffix(".png").context("无效边框")?;
            let (mask, filename) = filename
                .strip_prefix("mask_")
                .map_or((false, filename), |name| (true, name));
            let filename = filename
                .strip_prefix("frame2d_field_follower_")
                .context("无效边框")?;
            let (state, rarity) = if let Some(rarity) = filename.strip_prefix("super_evol_") {
                (2, rarity)
            } else if let Some(rarity) = filename.strip_prefix("evol_") {
                (1, rarity)
            } else {
                (0, filename)
            };
            let rarity = match rarity {
                "bronze" => 1,
                "silver" => 2,
                "gold" => 3,
                "legend" => 4,
                _ => bail!("无效边框"),
            };
            let (frame, alpha) = cards::load_field_frame(ctx, rarity, state)?;
            Ok(write_png(if mask { &alpha } else { &frame })?)
        }
        "card-frame" => {
            let kind = match card()?.typ {
                1 => "follower",
                2 | 3 => "amulet",
                4 => "spell",
                _ => bail!("unsupported card"),
            };
            let style = text("style")?;
            ensure!(matches!(
                style,
                "bronze" | "silver" | "gold" | "legend" | "style_101"
            ));
            Ok(write_png(&tex::current_rgba(
                ctx,
                &format!("UI/Card2D/frame2d_{kind}_{style}"),
            )?)?)
        }
        _ => bail!("unknown request"),
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() == 3 && args[0] == std::path::Path::new("--import-classic") {
        let count = atelier_core::leaders::classic::archive::install(&args[1], &args[2])?;
        println!("{}", json!({"count":count}));
        return Ok(());
    }
    if args.len() == 2 && args[0] == std::path::Path::new("--updates") {
        return updates::serve(&args[1]);
    }
    if args.len() == 2 && args[0] == std::path::Path::new("--usb") {
        return usb::invoke(&args[1]);
    }
    if args.len() == 2 && args[0] == std::path::Path::new("--settings") {
        return settings::invoke(&args[1]);
    }
    if args.len() == 3 && args[0] == std::path::Path::new("--link") {
        return link::serve(&args[1], &args[2]);
    }
    ensure!(args.len() == 3);
    let mut ctx = AtelierContext::open(args[0].clone(), fs::read(&args[1])?)?.reader(&args[2])?;
    catalog::order_links(&mut ctx)?;
    let audio = args[1].parent().context("缺少资源目录")?.join("audio");
    let tools = ExternalTools {
        wav2wem: audio.join("wav2wem.exe"),
        vgmstream: audio.join("vgmstream-cli.exe"),
    };
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        ensure!(line.len() <= 128 * 1024 * 1024);
        let result = serde_json::from_str(&line)
            .map_err(anyhow::Error::from)
            .and_then(|q: Value| {
                if q.get("params").is_some() {
                    commit::commit(&mut ctx, &q)
                } else {
                    request(&ctx, &tools, &q)
                }
            });
        let (code, bytes) = match result {
            Ok(b) => (0, b),
            Err(e) => (1, format!("{e:#}").into_bytes()),
        };
        writeln!(out, "{} {}", code, bytes.len())?;
        out.write_all(&bytes)?;
        out.flush()?;
    }
    Ok(())
}
