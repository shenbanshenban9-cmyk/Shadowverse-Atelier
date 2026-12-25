use anyhow::{Context, Result};
use atelier_core::profiles::{self, ServerMode};
use serde_json::{json, Value};
use std::{io, path::Path};

pub fn invoke(base: &Path) -> Result<()> {
    let request: Value = serde_json::from_reader(io::stdin().lock())?;
    let result = (|| {
        let server: ServerMode = serde_json::from_value(request["server"].clone())?;
        let game = request["gamePath"]
            .as_str()
            .filter(|path| !path.is_empty())
            .map(Path::new);
        let backup = Path::new(request["path"].as_str().context("备份路径不能为空")?.trim());
        let open_game = request["openGame"].as_str().map(Path::new);
        let settings = profiles::save_paths(base, server, game, backup, open_game)?;
        Ok(json!({"path":settings.path}))
    })()
    .unwrap_or_else(|error: anyhow::Error| json!({"error":format!("{error:#}")}));
    serde_json::to_writer(io::stdout().lock(), &result)?;
    Ok(())
}
