//! Offline maintenance. Pass the exact scan ticket to confirm an atomic merge.
use atelier_core::{backup::duplicates, Result};
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let root = PathBuf::from(args.next().expect("backup directory required"));
    let token = args
        .next()
        .map(|x| x.into_string().expect("invalid ticket"));
    anyhow::ensure!(
        root.is_dir() && args.next().is_none(),
        "invalid directory or arguments"
    );
    println!("{}", duplicates(&root, token.as_deref())?);
    Ok(())
}
