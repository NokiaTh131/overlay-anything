//! `oa`: command-line front end for overlay-anything packs.
//!
//! Arguments are parsed by hand (no clap): the grammar is a handful of
//! subcommands with a few flags, and a hand-rolled parser keeps the binary
//! small, compiles in a second and adds no dependency tree to audit. The
//! overlay is the product; this is a debugging and scripting tool.

use oa_core::{format_time, parse_time, EntityKind, Error, Pack, Season, Weather, WhereIsQuery};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "\
oa - query an overlay-anything game pack

USAGE:
  oa [--pack PATH] [--json] <command> [args]

COMMANDS:
  search <query...> [--limit N]     ranked search (exact > prefix > full text > typo)
  get <id|name>                     one entity
  rel <id|name>                     relations, both directions
  where <npc> <season> <day> <time> [--weather sun|rain|storm|snow|wind] [--hearts N] [--year N]
                                    where an NPC is; time as 1330, 13:30 or 1:30pm
  rules <npc>                       all schedule rules of an NPC, by priority
  info                              pack metadata and counts
  bench-startup                     time from main() to pack open and first query

OPTIONS:
  --pack PATH   pack file (default: $OA_PACK, else data/stardew/stardew.pack.sqlite
                under the current directory, else next to the executable)
  --json        print JSON instead of text
  -h, --help    this help
  -V, --version version
";

/// Parsed command line.
#[derive(Debug, Default, PartialEq)]
struct Args {
    pack: Option<PathBuf>,
    json: bool,
    help: bool,
    version: bool,
    limit: Option<usize>,
    weather: Option<String>,
    hearts: Option<u8>,
    year: Option<u32>,
    /// Command first, then its positional arguments.
    positional: Vec<String>,
}

fn parse_args(raw: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = raw.into_iter();
    let mut only_positional = false;
    while let Some(arg) = it.next() {
        if only_positional || !arg.starts_with('-') || arg == "-" || is_negative_number(&arg) {
            a.positional.push(arg);
            continue;
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            inline
                .clone()
                .or_else(|| it.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match flag.as_str() {
            "--" => only_positional = true,
            "--json" => a.json = true,
            "-h" | "--help" => a.help = true,
            "-V" | "--version" => a.version = true,
            "--pack" => a.pack = Some(PathBuf::from(value("--pack")?)),
            "--limit" | "-n" => {
                a.limit = Some(
                    value("--limit")?
                        .parse()
                        .map_err(|_| "--limit needs a number")?,
                )
            }
            "--weather" => a.weather = Some(value("--weather")?),
            "--hearts" => {
                a.hearts = Some(
                    value("--hearts")?
                        .parse()
                        .map_err(|_| "--hearts needs a number 0-14")?,
                )
            }
            "--year" => {
                a.year = Some(
                    value("--year")?
                        .parse()
                        .map_err(|_| "--year needs a number")?,
                )
            }
            _ => return Err(format!("unknown option {arg}")),
        }
    }
    Ok(a)
}

fn is_negative_number(s: &str) -> bool {
    s.len() > 1 && s[1..].chars().all(|c| c.is_ascii_digit())
}

/// `--pack`, then `$OA_PACK`, then `./data/stardew/stardew.pack.sqlite`, then next to the executable.
fn find_pack(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    if let Some(p) = std::env::var_os("OA_PACK").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let mut tried = Vec::new();
    let rel = Path::new("data/stardew/stardew.pack.sqlite");
    tried.push(rel.to_path_buf());
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            tried.push(dir.join("stardew.pack.sqlite"));
            tried.push(dir.join(rel));
        }
    }
    tried.iter().find(|p| p.is_file()).cloned().ok_or_else(|| {
        let list: Vec<String> = tried.iter().map(|p| format!("  {}", p.display())).collect();
        format!(
            "no pack found; pass --pack PATH or set OA_PACK. Tried:\n{}",
            list.join("\n")
        )
    })
}

enum Fail {
    Usage(String),
    NotFound(String),
    Other(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        match e {
            Error::NotFound(s) => Fail::NotFound(format!("not found: {s}")),
            e => Fail::Other(e.to_string()),
        }
    }
}

fn main() -> ExitCode {
    let t0 = Instant::now();
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("oa: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.help || args.positional.is_empty() {
        print!("{USAGE}");
        return if args.help {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        };
    }
    if args.version {
        println!("oa {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    match run(&args, t0) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail::Usage(m)) => {
            eprintln!("oa: {m}\n(see oa --help)");
            ExitCode::from(2)
        }
        Err(Fail::NotFound(m)) => {
            eprintln!("oa: {m}");
            ExitCode::from(1)
        }
        Err(Fail::Other(m)) => {
            eprintln!("oa: {m}");
            ExitCode::from(1)
        }
    }
}

fn run(args: &Args, t0: Instant) -> Result<(), Fail> {
    let cmd = args.positional[0].as_str();
    let rest = &args.positional[1..];
    let path = find_pack(args.pack.as_deref()).map_err(Fail::Other)?;
    let t_open = Instant::now();
    let pack = Pack::open(&path).map_err(|e| Fail::Other(format!("{}: {e}", path.display())))?;
    let opened = t_open.elapsed();
    match cmd {
        "search" | "s" => {
            if rest.is_empty() {
                return Err(Fail::Usage("search needs a query".into()));
            }
            cmd_search(&pack, &rest.join(" "), args.limit.unwrap_or(10), args.json)
        }
        "get" => cmd_get(&pack, &one_arg(rest, "get <id|name>")?, args.json),
        "rel" | "relations" => cmd_rel(&pack, &one_arg(rest, "rel <id|name>")?, args.json),
        "where" | "where-is" => cmd_where(&pack, rest, args),
        "rules" => cmd_rules(&pack, &one_arg(rest, "rules <npc>")?, args.json),
        "info" => cmd_info(&pack, &path, args.json),
        "bench-startup" => {
            let t_q = Instant::now();
            let hits = pack.search("abigail", 10)?;
            let q = t_q.elapsed();
            let total = t0.elapsed();
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            if args.json {
                println!(
                    "{}",
                    serde_json::json!({ "open_ms": ms(opened), "first_query_ms": ms(q), "total_ms": ms(total), "hits": hits.len() })
                );
            } else {
                println!("pack open:    {:8.3} ms", ms(opened));
                println!("first query:  {:8.3} ms  ({} hits)", ms(q), hits.len());
                println!(
                    "main -> done: {:8.3} ms  (time since main(); add exec/loader time on top)",
                    ms(total)
                );
            }
            Ok(())
        }
        other => Err(Fail::Usage(format!("unknown command {other:?}"))),
    }
}

fn one_arg(rest: &[String], usage: &str) -> Result<String, Fail> {
    if rest.is_empty() {
        return Err(Fail::Usage(format!("usage: oa {usage}")));
    }
    Ok(rest.join(" "))
}

fn print_json<T: serde::Serialize + ?Sized>(v: &T) -> Result<(), Fail> {
    println!(
        "{}",
        serde_json::to_string_pretty(v).map_err(|e| Fail::Other(e.to_string()))?
    );
    Ok(())
}

fn ellipsize(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn resolve(pack: &Pack, q: &str, kind: Option<EntityKind>) -> Result<String, Fail> {
    pack.resolve(q, kind)?
        .ok_or_else(|| Fail::NotFound(format!("no match for {q:?}")))
}

fn cmd_search(pack: &Pack, q: &str, limit: usize, json: bool) -> Result<(), Fail> {
    let t = Instant::now();
    let hits = pack.search(q, limit)?;
    let took = t.elapsed();
    if json {
        return print_json(&hits);
    }
    if hits.is_empty() {
        println!("no results for {q:?}");
        return Ok(());
    }
    let w = hits
        .iter()
        .map(|h| h.name.chars().count())
        .max()
        .unwrap_or(0)
        .min(36);
    for (i, h) in hits.iter().enumerate() {
        let m = serde_json::to_value(h.matched_by)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        println!(
            "{:>2}. {:<w$}  {:<8}  {}  [{m}]",
            i + 1,
            h.name,
            h.kind.as_str(),
            h.id
        );
        if let Some(s) = h.summary.as_deref().filter(|s| !s.is_empty()) {
            println!("    {}", ellipsize(s, 96));
        }
    }
    println!(
        "({} hits in {:.2} ms)",
        hits.len(),
        took.as_secs_f64() * 1000.0
    );
    Ok(())
}

fn cmd_get(pack: &Pack, q: &str, json: bool) -> Result<(), Fail> {
    let id = resolve(pack, q, None)?;
    let e = pack.get(&id)?.ok_or_else(|| Fail::NotFound(id.clone()))?;
    if json {
        return print_json(&e);
    }
    println!("{}  ({}, {})", e.name, e.kind.as_str(), e.id);
    if !e.aliases.is_empty() {
        println!("aliases: {}", e.aliases.join(", "));
    }
    if let Some(s) = &e.summary {
        println!("\n{s}\n");
    }
    if e.ext.as_object().is_some_and(|m| !m.is_empty()) {
        println!(
            "ext: {}",
            serde_json::to_string_pretty(&e.ext).unwrap_or_default()
        );
    }
    println!(
        "source: {} ({}, confidence {:.2}, retrieved {})",
        e.provenance.source_url,
        e.provenance.source_type.as_str(),
        e.provenance.confidence,
        e.provenance.retrieved_at
    );
    Ok(())
}

fn cmd_rel(pack: &Pack, q: &str, json: bool) -> Result<(), Fail> {
    let id = resolve(pack, q, None)?;
    let rels = pack.relations(&id)?;
    if json {
        return print_json(&rels);
    }
    let name = pack.name_of(&id)?.unwrap_or_else(|| id.clone());
    println!("{name} ({id}): {} relations", rels.len());
    let w = rels.iter().map(|r| r.label().len()).max().unwrap_or(0);
    for r in &rels {
        let data = if r.data.is_null() || r.data.as_object().is_some_and(|m| m.is_empty()) {
            String::new()
        } else {
            format!("  {}", r.data)
        };
        println!(
            "  {:<w$}  {} [{}]{data}",
            r.label(),
            r.other_name,
            r.other_id
        );
    }
    Ok(())
}

fn cmd_where(pack: &Pack, rest: &[String], args: &Args) -> Result<(), Fail> {
    const U: &str =
        "usage: oa where <npc> <season> <day> <time> [--weather W] [--hearts N] [--year N]";
    if rest.len() < 4 {
        return Err(Fail::Usage(U.into()));
    }
    // The NPC name may contain spaces: the last three positionals are season/day/time.
    let n = rest.len();
    let npc = rest[..n - 3].join(" ");
    let season = Season::parse(&rest[n - 3]).ok_or_else(|| {
        Fail::Usage(format!(
            "bad season {:?} (spring|summer|fall|winter)",
            rest[n - 3]
        ))
    })?;
    let day: u8 = rest[n - 2]
        .parse()
        .ok()
        .filter(|d| (1..=28).contains(d))
        .ok_or_else(|| Fail::Usage(format!("bad day {:?} (1-28)", rest[n - 2])))?;
    let time = parse_time(&rest[n - 1]).ok_or_else(|| {
        Fail::Usage(format!(
            "bad time {:?} (e.g. 1330, 13:30, 1:30pm)",
            rest[n - 1]
        ))
    })?;
    let weather = match &args.weather {
        Some(w) => Weather::parse(w)
            .ok_or_else(|| Fail::Usage(format!("bad weather {w:?} (sun|rain|storm|snow|wind)")))?,
        None => Weather::Sun,
    };
    let q = WhereIsQuery {
        season,
        day,
        time,
        weather,
        hearts: args.hearts,
        year: args.year,
    };
    let w = pack.where_is_with(&npc, &q)?;
    if args.json {
        return print_json(&w);
    }
    let Some(w) = w else {
        println!(
            "{npc}: no schedule rule matches {} {day} {}",
            season.as_str(),
            format_time(time)
        );
        return Ok(());
    };
    let mut line = format!("{} is at {}", w.npc_name, w.location_name);
    if let (Some(x), Some(y)) = (w.x, w.y) {
        line.push_str(&format!(" ({x}, {y})"));
    }
    if let Some(note) = &w.note {
        line.push_str(&format!(" - {note}"));
    }
    println!("{line}");
    match (w.since, w.until) {
        (Some(s), Some(u)) => println!("  from {} until {}", format_time(s), format_time(u)),
        (Some(s), None) => println!("  from {} for the rest of the day", format_time(s)),
        (None, Some(u)) => println!("  at home until {}", format_time(u)),
        (None, None) => {}
    }
    println!(
        "  rule: {} ({}, priority {})",
        w.rule_label, w.rule_id, w.rule_priority
    );
    if let Some(f) = &w.festival {
        println!("  festival: {f}");
    }
    println!(
        "  source: {} ({}, confidence {:.2})",
        w.source_url,
        w.source_type.as_str(),
        w.confidence
    );
    Ok(())
}

fn cmd_rules(pack: &Pack, q: &str, json: bool) -> Result<(), Fail> {
    let id = resolve(pack, q, Some(EntityKind::Npc))?;
    let rules = pack.schedule_rules(&id)?;
    if json {
        return print_json(&rules);
    }
    println!(
        "{} ({id}): {} schedule rules",
        pack.name_of(&id)?.unwrap_or_else(|| id.clone()),
        rules.len()
    );
    for r in &rules {
        let cond = serde_json::to_string(&r.conditions).unwrap_or_default();
        println!(
            "\n[{}] {}  ({})  when {}",
            r.priority,
            r.label,
            r.id,
            if cond == "{}" { "always".into() } else { cond }
        );
        for e in &r.entries {
            let name = pack
                .name_of(&e.location)?
                .unwrap_or_else(|| e.location.clone());
            let note = e
                .note
                .as_deref()
                .map(|n| format!(" - {n}"))
                .unwrap_or_default();
            println!("  {:>8}  {name}{note}", format_time(e.time));
        }
    }
    Ok(())
}

fn cmd_info(pack: &Pack, path: &Path, json: bool) -> Result<(), Fail> {
    let meta = pack.meta_all()?;
    let stats = pack.stats()?;
    let review = pack
        .meta("review_status")?
        .unwrap_or_else(|| "unknown".into());
    if review != "approved" {
        eprintln!("warning: this pack's review_status is {review:?}: its facts have not been approved by a human reviewer");
    }
    if json {
        let meta: serde_json::Map<String, serde_json::Value> =
            meta.into_iter().map(|(k, v)| (k, v.into())).collect();
        return print_json(
            &serde_json::json!({ "path": path.display().to_string(), "meta": meta, "stats": stats }),
        );
    }
    println!("pack: {}", path.display());
    for (k, v) in &meta {
        println!("  {k:<20} {v}");
    }
    println!("entities: {}", stats.total_entities());
    for (k, n) in &stats.entities {
        println!("  {:<20} {n}", k.as_str());
    }
    println!("relations:              {}", stats.relations);
    println!("schedule rules:         {}", stats.schedule_rules);
    println!("festivals:              {}", stats.festivals);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Result<Args, String> {
        parse_args(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_flags_anywhere() {
        let a = p(&[
            "--pack", "x.sqlite", "search", "blue", "jazz", "--limit", "3", "--json",
        ])
        .unwrap();
        assert_eq!(a.pack.as_deref(), Some(Path::new("x.sqlite")));
        assert_eq!(a.limit, Some(3));
        assert!(a.json);
        assert_eq!(a.positional, vec!["search", "blue", "jazz"]);
        let a = p(&[
            "where",
            "abigail",
            "spring",
            "1",
            "9:30am",
            "--weather=rain",
            "--hearts",
            "6",
            "--year",
            "2",
        ])
        .unwrap();
        assert_eq!(
            (a.weather.as_deref(), a.hearts, a.year),
            (Some("rain"), Some(6), Some(2))
        );
        assert_eq!(a.positional.len(), 5);
    }

    #[test]
    fn double_dash_and_errors() {
        let a = p(&["search", "--", "--json"]).unwrap();
        assert_eq!(a.positional, vec!["search", "--json"]);
        assert!(!a.json);
        assert!(p(&["--limit"]).is_err());
        assert!(p(&["--limit", "x"]).is_err());
        assert!(p(&["--bogus"]).is_err());
        assert!(p(&["-h"]).unwrap().help);
    }

    #[test]
    fn explicit_pack_wins() {
        assert_eq!(
            find_pack(Some(Path::new("/a/b.sqlite"))).unwrap(),
            PathBuf::from("/a/b.sqlite")
        );
    }

    #[test]
    fn ellipsis() {
        assert_eq!(ellipsize("a  b", 10), "a b");
        assert_eq!(ellipsize("abcdefghij", 5), "abcd…");
    }
}
