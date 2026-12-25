//! Android never passes live paths to the engine. Only the app's private
//! staging directory is writable. Shizuku publishes after Java backs up files.
#![cfg(target_os = "android")]
mod leader_view;
use anyhow::{bail, ensure, Context, Result};
use atelier_audio::codec::ExternalTools;
use atelier_core::{context::MASTER, leaders, texture_io as tex, AtelierContext};
use atelier_master::index::Asset;
use atelier_tex::write_png;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use jni_sys::{jbyteArray, jclass, JNIEnv};
use serde_json::{json, to_vec, Value};
use std::{fs, path::PathBuf};

fn run(request: &[u8]) -> Result<()> {
    let r: Value = serde_json::from_slice(request)?;
    let dir = PathBuf::from(r["stage"].as_str().context("缺少临时路径")?).canonicalize()?;
    ensure!(
        dir.file_name()
            .and_then(|p| p.to_str())
            .is_some_and(|n| n.starts_with("leader-job-")),
        "临时目录无效"
    );
    let parent = dir.parent().context("临时路径无效")?;
    let classic = PathBuf::from(r["library"].as_str().context("缺少资源库路径")?);
    leaders::classic::set_mobile_library(classic.clone());
    let mut ctx = AtelierContext::open(dir.join("session"), fs::read(parent.join("bundle.bin"))?)?;
    ctx.settings.path = dir.join("original");
    ctx.settings.previous.clear();
    ctx.persistent = Some(parent.into());
    for row in r["assets"].as_array().context("资源索引无效")? {
        let (name, hash, seed): (String, String, i64) = serde_json::from_value(row.clone())?;
        ensure!(
            (16..=128).contains(&hash.len()) && hash.bytes().all(|c| c.is_ascii_alphanumeric()),
            "文件编号无效"
        );
        ctx.assets.insert(
            name,
            Asset {
                path: dir.join("current").join(hash),
                seed,
            },
        );
    }
    let op = r["op"].as_str().context("操作无效")?;
    let number =
        |key: &str| -> Result<u32> { Ok(r[key].as_u64().context("编号无效")?.try_into()?) };
    let tools = ExternalTools {
        vgmstream: PathBuf::new(),
        wav2wem: PathBuf::new(),
    };
    let response = match op {
        "leader-list" => to_vec(
            &leaders::indexed_list(&ctx)?
                .into_values()
                .collect::<Vec<_>>(),
        )?,
        "leader-picture" | "leader-detail" | "leader-spine" => leader_view::read(&ctx, &tools, &r)?,
        "leader-wav" => {
            let id = number("id")?;
            let mut events =
                leaders::events(&leaders::voice(&ctx, id, r["original"] == true)?, id)?;
            events.remove(&number("slot")?).context("此动作无语音")?.1
        }
        "classic-page" => write_png(&leaders::classic::page(
            &classic,
            number("id")?,
            number("slot")?.into(),
        )?)?,
        "classic-list" => to_vec(&leaders::classic::catalog(&classic)?)?,
        "leader-apply" | "leader-restore" => {
            let id = number("target")?;
            let donor = if op == "leader-apply" {
                Some(number("donor")?)
            } else {
                None
            };
            let is_classic = r["classic"] == true;
            let message = leaders::apply(
                &mut ctx,
                id,
                donor.filter(|_| !is_classic),
                donor.filter(|_| is_classic),
            )?;
            let master = fs::read(ctx.master_path()?)?;
            to_vec(&json!({"message":message,"record":leaders::text_record(&master,id)?}))?
        }
        "leader-replay" => {
            let mut raw = fs::read(ctx.master_path()?)?;
            let mut total = 0;
            for (id, entry) in r["records"].as_object().context("主战者修改记录无效")? {
                let id = id.parse::<u32>()?;
                let frames = [4, 6, 7]
                    .iter()
                    .all(|s| leaders::picture(id, *s).is_ok_and(|n| ctx.assets.contains_key(&n)));
                let next = if r["restore"] == true {
                    let baseline = fs::read(tex::original_path(&ctx, MASTER)?)?;
                    leaders::replay_record(&raw, id, &leaders::text_record(&baseline, id)?, frames)?
                } else {
                    leaders::replay_record(&raw, id, &entry["record"], frames)?
                };
                if next != raw {
                    total += 1;
                    raw = next;
                }
            }
            if total > 0 {
                fs::write(ctx.master_path()?, raw)?;
            }
            to_vec(&json!({"count":total}))?
        }
        _ => bail!("不支持的主战者操作"),
    };
    fs::write(dir.join("response"), response)?;
    Ok(())
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_atelier_android_LeaderEngine_execute(
    env: *mut JNIEnv,
    _class: jclass,
    input: jbyteArray,
) -> jbyteArray {
    let j = &**env;
    let outcome = std::panic::catch_unwind(|| -> Result<()> {
        let len = (j.GetArrayLength.unwrap())(env, input);
        ensure!((1..=16777216).contains(&len), "请求过大");
        let mut request = vec![0u8; len as usize];
        (j.GetByteArrayRegion.unwrap())(env, input, 0, len, request.as_mut_ptr().cast());
        run(&request)
    });
    let text = match outcome {
        Ok(Ok(())) => String::new(),
        Ok(Err(e)) => format!("{e:#}"),
        Err(_) => "此资源格式暂不支持，未写入游戏".into(),
    };
    let out = (j.NewByteArray.unwrap())(env, text.len() as i32);
    if !out.is_null() && !text.is_empty() {
        (j.SetByteArrayRegion.unwrap())(env, out, 0, text.len() as i32, text.as_ptr().cast());
    }
    out
}
