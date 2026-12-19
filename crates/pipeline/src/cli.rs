//! Hand-rolled command line (no clap).
//!
//! ```text
//! oa-pipeline [--root DIR] fetch    --game stardew [--scope FILE] [--refresh]
//! oa-pipeline [--root DIR] build    --game stardew [--scope FILE]
//! oa-pipeline [--root DIR] approve  --game stardew --reviewer NAME
//! oa-pipeline [--root DIR] compile  --input pack.json --out pack.sqlite [--allow-unreviewed]
//! oa-pipeline [--root DIR] validate pack.json
//! oa-pipeline [--root DIR] import-vits --repo DIR [--out pack.json]
//! ```

use crate::build::{build, BuildConfig, Layout, Scope};
use crate::llm::DisabledLlm;
use crate::util::{now_rfc3339, write_file};
use crate::validate::{validate_pack_value, Schemas};
use crate::wiki::{CurlHttp, SystemClock, WikiClient};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
oa-pipeline: build overlay-anything data packs from the wiki and seed files

USAGE:
  oa-pipeline [--root DIR] fetch    --game <game> [--scope FILE | --smoke] [--refresh]
  oa-pipeline [--root DIR] build    --game <game> [--scope FILE | --smoke] [--wiki-only]
  oa-pipeline [--root DIR] approve  --game <game> --reviewer <name>
  oa-pipeline [--root DIR] compile  --input <pack.json> --out <file.sqlite> [--allow-unreviewed]
  oa-pipeline [--root DIR] validate <pack.json>
  oa-pipeline [--root DIR] import-vits --repo <guide checkout> [--out <pack.json>]
      Village in the Shade: convert a checkout of github.com/KrisCris/village-in-the-shade-guide
      (pinned commit, see src/vits.rs) into data/village_in_the_shade/pack.json; then compile it.

--root defaults to the current directory (data/, staging/, cache/, schema/ live under it).
";

const BOOL_FLAGS: &[&str] = &["refresh", "allow-unreviewed", "help", "smoke", "wiki-only"];

/// Parsed arguments: flags (`--k v` / `--k=v` / boolean) and positionals.
#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub flags: HashMap<String, Option<String>>,
    pub positional: Vec<String>,
}

impl Args {
    pub fn parse(args: &[String]) -> Result<Args, String> {
        let mut a = Args::default();
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            if let Some(name) = arg.strip_prefix("--") {
                if let Some((k, v)) = name.split_once('=') {
                    a.flags.insert(k.to_string(), Some(v.to_string()));
                } else if BOOL_FLAGS.contains(&name) {
                    a.flags.insert(name.to_string(), None);
                } else {
                    let v = args
                        .get(i + 1)
                        .filter(|v| !v.starts_with("--"))
                        .ok_or(format!("--{name} needs a value"))?;
                    a.flags.insert(name.to_string(), Some(v.clone()));
                    i += 1;
                }
            } else if arg == "-h" {
                a.flags.insert("help".into(), None);
            } else {
                a.positional.push(arg.clone());
            }
            i += 1;
        }
        Ok(a)
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.flags.get(k).and_then(|v| v.as_deref())
    }
    pub fn has(&self, k: &str) -> bool {
        self.flags.contains_key(k)
    }
    fn require(&self, k: &str) -> Result<&str, String> {
        self.get(k)
            .filter(|v| !v.trim().is_empty())
            .ok_or(format!("missing --{k}"))
    }
}

/// Entry point; returns the process exit code (0 ok, 1 failure, 2 usage).
pub fn run(argv: &[String]) -> i32 {
    let args = match Args::parse(argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return 2;
        }
    };
    if args.has("help") || args.positional.is_empty() {
        print!("{USAGE}");
        return if args.has("help") { 0 } else { 2 };
    }
    let root = PathBuf::from(args.get("root").unwrap_or("."));
    let cmd = args.positional[0].as_str();
    let result = match cmd {
        "fetch" => cmd_fetch(&root, &args),
        "build" => cmd_build(&root, &args),
        "approve" => cmd_approve(&root, &args),
        "compile" => cmd_compile(&root, &args),
        "validate" => cmd_validate(&root, &args),
        "import-vits" => cmd_import_vits(&root, &args),
        other => Err(CliError::Usage(format!("unknown command `{other}`"))),
    };
    match result {
        Ok(()) => 0,
        Err(CliError::Usage(m)) => {
            eprintln!("error: {m}\n\n{USAGE}");
            2
        }
        Err(CliError::Failed(m)) => {
            eprintln!("error: {m}");
            1
        }
    }
}

#[derive(Debug)]
pub enum CliError {
    Usage(String),
    Failed(String),
}

impl From<String> for CliError {
    fn from(m: String) -> Self {
        CliError::Usage(m)
    }
}

fn failed(m: impl std::fmt::Display) -> CliError {
    CliError::Failed(m.to_string())
}

fn layout(root: &Path, args: &Args) -> Result<Layout, CliError> {
    let game = args.require("game")?;
    if game.is_empty()
        || !game
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(CliError::Usage(format!("bad --game `{game}`")));
    }
    Ok(Layout::new(root, game))
}

fn schemas_for(root: &Path, game: &str) -> Result<Schemas, CliError> {
    Schemas::for_game(Some(&root.join("schema")), game).map_err(failed)
}

/// Pack `game` id -> schema key (`stardew_valley` -> `stardew`).
pub fn schema_key_for_pack_game(game: &str) -> &str {
    match game {
        "stardew_valley" => "stardew",
        other => other,
    }
}

/// `--scope FILE`, or `--smoke` (= data/<game>/scope.smoke.json: one NPC, one item), or the default scope.
fn scope_arg(l: &Layout, args: &Args) -> PathBuf {
    if let Some(s) = args.get("scope") {
        PathBuf::from(s)
    } else if args.has("smoke") {
        l.data_dir().join("scope.smoke.json")
    } else {
        l.scope_path()
    }
}

fn cmd_fetch(root: &Path, args: &Args) -> Result<(), CliError> {
    let l = layout(root, args)?;
    let scope_path = scope_arg(&l, args);
    let scope = Scope::load(&scope_path).map_err(failed)?;
    let titles = scope.all_titles();
    let http = CurlHttp::new();
    let clock = SystemClock::new();
    let mut client = WikiClient::new(&http, &clock, l.cache_dir());
    client.api_url = scope.api();
    client.wiki_base = scope.base();
    client.refresh = args.has("refresh");
    let report = client.fetch_pages(&titles).map_err(failed)?;
    println!(
        "fetch: {} titles in scope; {} cache hits, {} fetched, {} missing, {} requests",
        titles.len(),
        report.cache_hits.len(),
        report.fetched.len(),
        report.missing.len(),
        report.requests
    );
    for m in &report.missing {
        println!("  missing on wiki: {m}");
    }
    // Pictures only for the pages the build turns into cards.
    let picture_titles: Vec<String> = scope.npcs.iter().chain(&scope.items).cloned().collect();
    let pics = client.fetch_images(&picture_titles).map_err(failed)?;
    println!(
        "pictures: {} cache hits, {} fetched, {} pages without one, {} requests",
        pics.cache_hits.len(),
        pics.fetched.len(),
        pics.missing.len(),
        pics.requests
    );
    Ok(())
}

fn cmd_build(root: &Path, args: &Args) -> Result<(), CliError> {
    let l = layout(root, args)?;
    let schemas = schemas_for(root, &l.game)?;
    let llm = DisabledLlm;
    let mut cfg = BuildConfig::from_layout(&l, &schemas, &llm);
    cfg.scope_path = scope_arg(&l, args);
    cfg.use_seeds = !args.has("wiki-only");
    cfg.log_pages = true;
    let out = build(&cfg).map_err(failed)?;
    let s = &out.report.summary;
    println!(
        "build {}: {} entities, {} relations, {} schedule rules, {} festivals (unreviewed)",
        l.game, s.entities, s.relations, s.schedules, s.festivals
    );
    println!(
        "  vs approved: {} added, {} changed, {} removed; {} rejected, {} duplicates, {} skipped",
        s.added, s.changed, s.removed, s.rejected, s.duplicates, s.skipped
    );
    for r in out.report.rejected.iter().take(20) {
        eprintln!(
            "  rejected {} {} from {}: {}",
            r.kind,
            r.key.as_deref().unwrap_or("-"),
            r.origin,
            r.reason
        );
    }
    if out.report.rejected.len() > 20 {
        eprintln!(
            "  ... {} more rejections in the review report",
            out.report.rejected.len() - 20
        );
    }
    println!("  staging pack: {}", out.pack_path.display());
    println!("  review report: {}", out.report_md.display());
    println!(
        "Review the report, then run: oa-pipeline approve --game {} --reviewer <name>",
        l.game
    );
    Ok(())
}

fn read_json(path: &Path) -> Result<Value, CliError> {
    let text =
        std::fs::read_to_string(path).map_err(|e| failed(format!("{}: {e}", path.display())))?;
    serde_json::from_str(&text).map_err(|e| failed(format!("{}: {e}", path.display())))
}

fn cmd_approve(root: &Path, args: &Args) -> Result<(), CliError> {
    let l = layout(root, args)?;
    let reviewer = args
        .get("reviewer")
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .ok_or_else(|| {
            CliError::Usage(
                "approve needs --reviewer <name> (a human must review the report first)".into(),
            )
        })?
        .to_string();
    let staging = l.staging_dir().join("pack.json");
    let mut value = read_json(&staging)?;
    let schemas = schemas_for(root, &l.game)?;
    validate_pack_value(&schemas, &value)
        .map_err(|e| failed(format!("staging pack is invalid:\n  {}", e.join("\n  "))))?;
    value["review_status"] = Value::from("approved");
    let doc = validate_pack_value(&schemas, &value).map_err(|e| failed(e.join("; ")))?;
    let dest = l.approved_pack();
    write_file(
        &dest,
        &(serde_json::to_string_pretty(&doc).expect("json") + "\n"),
    )
    .map_err(failed)?;
    let pictures = copy_images(
        &l.staging_dir().join("images"),
        &dest.with_file_name("images"),
    )
    .map_err(failed)?;
    let log = serde_json::json!({
        "approved_at": now_rfc3339(),
        "reviewer": reviewer,
        "pack_version": doc.pack_version,
        "entities": doc.entities.len(),
        "relations": doc.relations.len(),
        "schedules": doc.schedules.len(),
        "festivals": doc.festivals.len(),
        "pictures": pictures,
    });
    let log_path = l.data_dir().join("approvals.jsonl");
    let mut prev = std::fs::read_to_string(&log_path).unwrap_or_default();
    prev.push_str(&(log.to_string() + "\n"));
    write_file(&log_path, &prev).map_err(failed)?;
    println!(
        "approved by {reviewer}: {} -> {}",
        staging.display(),
        dest.display()
    );
    Ok(())
}

/// Replace `to` with the PNGs in `from` (none if `from` is missing). Returns the count.
fn copy_images(from: &Path, to: &Path) -> std::io::Result<usize> {
    if to.is_dir() {
        std::fs::remove_dir_all(to)?;
    }
    let Ok(files) = std::fs::read_dir(from) else {
        return Ok(0);
    };
    std::fs::create_dir_all(to)?;
    let mut n = 0;
    for f in files.flatten() {
        let path = f.path();
        if path.extension().is_some_and(|e| e == "png") {
            std::fs::copy(&path, to.join(f.file_name()))?;
            n += 1;
        }
    }
    Ok(n)
}

fn cmd_compile(root: &Path, args: &Args) -> Result<(), CliError> {
    let input = PathBuf::from(args.require("input")?);
    let out = PathBuf::from(args.require("out")?);
    let value = read_json(&input)?;
    let status = value
        .get("review_status")
        .and_then(Value::as_str)
        .unwrap_or("");
    if status == "unreviewed" && !args.has("allow-unreviewed") {
        return Err(failed(format!(
            "{} is unreviewed; approve it first (oa-pipeline approve) or pass --allow-unreviewed",
            input.display()
        )));
    }
    let game = value.get("game").and_then(Value::as_str).unwrap_or("");
    let schemas = schemas_for(root, schema_key_for_pack_game(game))?;
    let doc = validate_pack_value(&schemas, &value)
        .map_err(|e| failed(format!("invalid pack:\n  {}", e.join("\n  "))))?;
    oa_core::pack::compile(&doc, &out).map_err(failed)?;
    // Pictures live next to the pack JSON: <dir>/images/<id>.png.
    let images = input.with_file_name("images");
    let pictures = if images.is_dir() {
        oa_core::pack::add_images(&doc, &out, &images).map_err(failed)?
    } else {
        0
    };
    println!(
        "compiled {} ({} entities, {} pictures, {}) -> {}",
        input.display(),
        doc.entities.len(),
        pictures,
        doc.review_status,
        out.display()
    );
    Ok(())
}

fn cmd_import_vits(root: &Path, args: &Args) -> Result<(), CliError> {
    let repo = PathBuf::from(args.require("repo")?);
    let out = args.get("out").map(PathBuf::from).unwrap_or_else(|| {
        root.join("data")
            .join(crate::vits::GAME_ID)
            .join("pack.json")
    });
    let (doc, report) = crate::vits::import(&repo).map_err(failed)?;
    oa_core::pack::check_integrity(&doc).map_err(failed)?;
    let schemas = schemas_for(root, crate::vits::GAME_ID)?;
    let value = serde_json::to_value(&doc).map_err(failed)?;
    validate_pack_value(&schemas, &value)
        .map_err(|e| failed(format!("invalid pack:\n  {}", e.join("\n  "))))?;
    let text = serde_json::to_string_pretty(&value).map_err(failed)?;
    write_file(&out, &text).map_err(failed)?;
    for s in &report.skipped {
        println!("[skip] {s}");
    }
    // Pictures go next to pack.json, where `compile` looks for them.
    let images = out.with_file_name("images");
    if images.is_dir() {
        std::fs::remove_dir_all(&images).map_err(failed)?;
    }
    let mut pictures = 0;
    for (id, item_id) in &report.icons {
        let Ok(bytes) = std::fs::read(crate::vits::icon_path(&repo, item_id)) else {
            continue; // the guide has no icon for this item
        };
        match crate::util::save_thumbnail(&images, id, &bytes) {
            Ok(()) => pictures += 1,
            Err(e) => println!("[skip] picture for {id}: {e}"),
        }
    }
    println!(
        "imported {} entities, {} relations, {} pictures ({} skipped) from commit {} -> {}",
        doc.entities.len(),
        doc.relations.len(),
        pictures,
        report.skipped.len(),
        crate::vits::PINNED_COMMIT,
        out.display()
    );
    Ok(())
}

fn cmd_validate(root: &Path, args: &Args) -> Result<(), CliError> {
    let path = args
        .positional
        .get(1)
        .map(PathBuf::from)
        .or_else(|| args.get("input").map(PathBuf::from))
        .ok_or_else(|| CliError::Usage("validate needs a pack.json path".into()))?;
    let value = read_json(&path)?;
    let game = value.get("game").and_then(Value::as_str).unwrap_or("");
    let schemas = schemas_for(root, schema_key_for_pack_game(game))?;
    match validate_pack_value(&schemas, &value) {
        Ok(doc) => {
            println!(
                "{}: valid ({} entities, {} relations, {} schedule rules, {} festivals, {})",
                path.display(),
                doc.entities.len(),
                doc.relations.len(),
                doc.schedules.len(),
                doc.festivals.len(),
                doc.review_status
            );
            Ok(())
        }
        Err(errs) => Err(failed(format!(
            "{}: invalid\n  {}",
            path.display(),
            errs.join("\n  ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parses_flags() {
        let a = Args::parse(&s(&[
            "build",
            "--game",
            "stardew",
            "--refresh",
            "--scope=x.json",
        ]))
        .unwrap();
        assert_eq!(a.positional, vec!["build"]);
        assert_eq!(a.get("game"), Some("stardew"));
        assert!(a.has("refresh"));
        assert_eq!(a.get("scope"), Some("x.json"));
        assert!(Args::parse(&s(&["build", "--game"])).is_err());
    }

    #[test]
    fn approve_requires_reviewer() {
        let dir = std::env::temp_dir().join(format!("oa-cli-approve-{}", std::process::id()));
        let code = run(&s(&[
            "--root",
            dir.to_str().unwrap(),
            "approve",
            "--game",
            "stardew",
        ]));
        assert_eq!(code, 2);
        assert!(!dir.join("data/stardew/pack.json").exists());
    }
}
