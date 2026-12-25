use atelier_core::{
    diagnostics::{DiagnosticStore, Redactor, MAX_EXPORT},
    Result,
};
use serde_json::{json, Value};
use std::{fs, io::Read, path::Path};
use zip::ZipArchive;

#[test]
fn redact_paths_credentials_and_identifiers() {
    let mut r = Redactor::default();
    r.register_path(Path::new(r"C:\Alice"));
    r.register_path(Path::new(r"C:\Alice\games[2]"));
    let clean = r.redact(r"C:\Alice\games[2] c:/ALICE/GAMES[2] c:\\Alice\\games[2]");
    let words: Vec<_> = clean.split_whitespace().collect();
    assert_eq!(words.len(), 3);
    assert!(words.iter().all(|w| *w == words[0] && w.ends_with('>')));
    let text=r.redact(r#"/deadc0de000011112222333344445555/ Bearer XYZ.abc== password="XYZ test" 密码:XYZ API_Key=XYZ data:image/png;base64,XYZ +86-13912345678 11010119990101321X 1391234567891234"#);
    for label in [
        "<会话令牌>",
        "<已隐藏>",
        "<证件号码>",
        "<长号码>",
        "<手机号>",
        "<data-url>",
    ] {
        assert!(text.contains(label), "{text}");
    }
    assert!(!text.contains("XYZ"));
    let clean=r.safe(&json!({"refresh_token":"XYZ","nested":[{"pwd":"XYZ","image":"data:image/png;base64,XYZ","number":13912345678_u64}]}));
    assert!(!clean.to_string().contains("XYZ"));
    assert_eq!(clean["nested"][0]["image"]["type"], "data-url");
}
#[test]
fn concurrent_jsonl_and_lifecycle() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = DiagnosticStore::new(tmp.path())?;
    store.lifecycle(false)?;
    store.lifecycle(false)?;
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..12 {
                    store
                        .record("hello", "INFO", "test", "I_TEST", json!({}))
                        .unwrap();
                }
            });
        }
    });
    store.lifecycle(true)?;
    let text = fs::read_to_string(tmp.path().join("app.log"))?;
    let mut ids = std::collections::HashSet::new();
    for line in text.lines() {
        let row: Value = serde_json::from_str(line)?;
        ids.insert(row["event_id"].as_str().unwrap().to_owned());
    }
    assert_eq!(ids.len(), 50);
    assert!(text.contains("W_UNCLEAN"));
    let state: Value = serde_json::from_slice(&fs::read(tmp.path().join("session-state.json"))?)?;
    assert_eq!(state["clean"], true);
    assert_eq!(
        store.preview(&json!({}))?["recent_records"]
            .as_array()
            .unwrap()
            .len(),
        25
    );
    Ok(())
}
#[test]
fn rotates_and_exports_redacted_recent_records() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let store = DiagnosticStore::new(dir)?;
    for i in 0..6 {
        let path = dir.join("app.log");
        fs::File::create(&path)?.set_len(2 * 1024 * 1024)?;
        store.record("rotate", "DEBUG", "test", "D_TEST", json!(i))?;
    }
    assert!(dir.join("app.log.5").is_file());
    assert!(!dir.join("app.log.6").exists());
    fs::write(
        dir.join("app.log"),
        b"{\"level\":\"ERROR\",\"time\":\"2000-01-01T00:00:00Z\",\"message\":\"OLD\"}\ninvalid\n",
    )?;
    fs::write(dir.join("resource-errors.log"), "token=LEAK")?;
    store.lifecycle(false)?;
    store.record("skip", "INFO", "test", "I_SKIP", json!({}))?;
    store.record(
        "include",
        "ERROR",
        "test",
        "E_KEEP",
        json!({"password":"LEAK"}),
    )?;
    let env = store.environment(&json!({"api_key":"LEAK","path":dir}), &json!({"cards":4}));
    let path = dir.join("diagnostics.zip");
    store.export(&path, "password=LEAK", "WARN", &env)?;
    assert!(path.metadata()?.len() <= MAX_EXPORT as u64);
    let mut archive = ZipArchive::new(fs::File::open(path)?)?;
    for name in [
        "manifest.txt",
        "env.json",
        "settings.json",
        "问题描述.txt",
        "legacy/resource-errors.log",
        "session-state.json",
        "app.log",
    ] {
        let mut value = String::new();
        archive.by_name(name)?.read_to_string(&mut value)?;
        assert!(!value.contains("LEAK") && !value.contains(dir.to_str().unwrap()));
        if name == "app.log" {
            let row: Value = serde_json::from_str(&value)?;
            assert_eq!(row["code"], "E_KEEP");
        }
        if name == "manifest.txt" {
            let manifest: Value = serde_json::from_str(&value)?;
            assert_eq!(manifest["limit_bytes"], MAX_EXPORT);
        }
    }
    Ok(())
}
