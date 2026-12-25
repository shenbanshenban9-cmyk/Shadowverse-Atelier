//! Per-leader resources for slots absent from the original client.
//! Only edit a temporary copy of a closed, ordinary SQLite database.
use super::*;
use atelier_master::index::Asset;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn hash(name: &str) -> String {
    let digest = Sha256::digest(name.as_bytes());
    let mut s = "SZBL".to_string();
    for b in &digest[..22] {
        s.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[(b & 31) as usize] as char);
    }
    s
}
pub(super) fn owned(ctx: &AtelierContext, name: &str) -> bool {
    ctx.assets
        .get(name)
        .is_some_and(|a| a.path.file_name().and_then(|s| s.to_str()) == Some(hash(name).as_str()))
}
fn visual(n: &str) -> bool {
    [
        "UI/LeaderSkinFrame/",
        "UI/BattleLeaderSkinBG/",
        "Battle/Timeline/",
        "Battle/Effect/Prefab/",
        "Battle/Textures/LeaderSkin/Mask/",
    ]
    .iter()
    .any(|prefix| n.starts_with(prefix))
}
pub(super) struct Changes {
    pub remove: Vec<(String, PathBuf)>,
    pub add: Vec<(String, Asset)>,
}
impl Changes {
    pub fn apply(self, ctx: &mut AtelierContext) {
        for (name, path) in self.remove {
            ctx.assets.remove(&name);
            if !self.add.iter().any(|(_, v)| v.path == path)
                && !ctx.assets.values().any(|v| v.path == path)
                && crate::backup::reject_links(&path).is_ok()
            {
                let _ = fs::remove_file(path);
            }
        }
        ctx.assets.extend(self.add)
    }
}
fn closed(root: &Path) -> Result<()> {
    for file in ["meta-wal", "meta-journal", "meta-shm"] {
        if let Ok(meta) = fs::metadata(root.join(file)) {
            ensure!(meta.len() == 0, "游戏资源索引正在使用，请退出游戏后重试")
        }
    }
    Ok(())
}
pub(super) fn prepare(
    ctx: &AtelierContext,
    tx: &mut Transaction,
    dir: &Path,
    ids: &std::collections::BTreeSet<u32>,
) -> Result<Changes> {
    let root = ctx.persistent.as_ref().context("未连接游戏")?;
    let mut changes = Changes {
        remove: vec![],
        add: vec![],
    };
    for (n, a) in &ctx.assets {
        if visual(n)
            && ids.iter().any(|id| {
                n.split_once(&format!("_{id}"))
                    .is_some_and(|(_, tail)| tail.is_empty() || tail.starts_with('_'))
            })
            && owned(ctx, n)
        {
            changes.remove.push((n.clone(), a.path.clone()));
        }
    }
    if changes.remove.is_empty() {
        return Ok(changes);
    }
    let path = root.join("meta");
    closed(root)?;
    let bytes = fs::read(&path)?;
    ensure!(
        bytes.starts_with(b"SQLite format 3\0"),
        "此客户端的资源索引不支持新增专属槽位，未写入游戏"
    );
    let tmp = dir.join("leader-meta");
    fs::write(&tmp, &bytes)?;
    let mut db = Connection::open(&tmp)?;
    let sql = db.transaction()?;
    for (n, _) in &changes.remove {
        let i: i64 = sql.query_row(
            "SELECT i FROM a WHERE n=? AND h=?",
            params![n, hash(n)],
            |r| r.get(0),
        )?;
        let other: i64 =
            sql.query_row("SELECT count(*) FROM r WHERE t=? AND f<>?", [i, i], |r| {
                r.get(0)
            })?;
        ensure!(other == 0, "其他资源引用此条目，已停止还原");
        sql.execute("DELETE FROM r WHERE f=?", [i])?;
        sql.execute("DELETE FROM ln WHERE i=?", [i])?;
        sql.execute("DELETE FROM a WHERE i=?", [i])?;
    }
    sql.commit()?;
    ensure!(
        db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? == "ok",
        "索引校验失败"
    );
    drop(db);
    closed(root)?;
    for id in ids {
        let backup = ctx
            .settings
            .path
            .join(format!("主战者-{id}"))
            .join("meta.original");
        tx.add_backup(backup, path.clone());
    }
    tx.put(path.clone(), fs::read(tmp)?)?;
    ensure!(tx.original(&path)? == bytes, "游戏索引已变化，请重新读取");
    Ok(changes)
}

// Global rows omit the CN display-order field before the internal name.
pub(super) fn name_col(row: &[rmpv::Value]) -> Option<usize> {
    match row {
        [_, name, ..] if name.is_str() && row.len() >= 10 => Some(1),
        [_, _, name, ..] if name.is_str() && row.len() >= 11 => Some(2),
        _ => None,
    }
}
pub(super) fn style(data: &[u8], id: u32) -> Result<u64> {
    let rows = MasterMemory::parse(data)?.table("LeaderSkinMaster")?;
    rows.iter()
        .filter_map(|r| r.as_array())
        .find(|r| r.first().and_then(|v| v.as_u64()) == Some(id.into()))
        .and_then(|r| r.get(name_col(r)? + 4))
        .and_then(|v| v.as_u64())
        .filter(|n| *n <= 2)
        .context("不支持此版本的主战者样式")
}
pub(super) fn set_style(data: Vec<u8>, id: u32, kind: u64) -> Result<Vec<u8>> {
    if style(&data, id)? == kind {
        return Ok(data);
    }
    let m = MasterMemory::parse(&data)?;
    let mut rows = m.table("LeaderSkinMaster")?;
    let mut hits = 0;
    for row in &mut rows {
        if let rmpv::Value::Array(r) = row {
            if r.first().and_then(|v| v.as_u64()) == Some(id.into()) {
                let col = name_col(r).context("未知的主战者表格式")? + 4;
                r[col] = kind.into();
                hits += 1;
            }
        }
    }
    ensure!(hits == 1, "主战者编号不唯一");
    let mut raw = vec![];
    rmpv::encode::write_value(&mut raw, &rmpv::Value::Array(rows))?;
    let result = m.replace_table_block("LeaderSkinMaster", &raw)?;
    ensure!(style(&result, id)? == kind, "样式校验失败");
    Ok(result)
}
