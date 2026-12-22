//! Command-line flags and pack path resolution (hand-rolled: no clap, smaller binary).

use std::path::{Path, PathBuf};

/// Relative location of the default pack.
pub const DEFAULT_PACK_REL: &str = "data/stardew/stardew.pack.sqlite";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub pack: Option<PathBuf>,
    /// `Some(true)` = `--show`, `Some(false)` = `--start-folded`, `None` = default (unfolded).
    pub start_unfolded: Option<bool>,
    /// Scripted measurement run (see docs/overlay.md).
    pub measure: bool,
    /// Seconds folded before the UI is unloaded; `None` = never (`--keep-loaded`).
    pub unload_after: Option<u64>,
    /// Internal: this is the UI process, started by the resident.
    pub ui_process: bool,
    pub help: bool,
    pub version: bool,
}

/// Internal flag the resident adds when it starts the UI process.
pub const UI_PROCESS: &str = "--ui-process";

/// Folded this long, the UI is unloaded. Long enough that a quick peek away
/// and back is instant, short enough to free the memory for the game.
pub const DEFAULT_UNLOAD_AFTER: u64 = 10;

impl Default for Args {
    fn default() -> Self {
        Self {
            pack: None,
            start_unfolded: None,
            measure: false,
            unload_after: Some(DEFAULT_UNLOAD_AFTER),
            ui_process: false,
            help: false,
            version: false,
        }
    }
}

impl Args {
    pub fn unfolded_at_start(&self) -> bool {
        self.start_unfolded.unwrap_or(true)
    }
}

pub const USAGE: &str = "\
overlay-anything - searchable game knowledge overlay

USAGE: overlay-anything [--pack PATH] [--show | --start-folded]
                        [--unload-after SECS | --keep-loaded] [--measure]

  --pack PATH      pack file (default: $OA_PACK, else data/stardew/stardew.pack.sqlite
                   next to the executable, else in the current directory)
  --show           start unfolded (default)
  --start-folded   start folded to the compact bar (--start-hidden is an old alias)
  --unload-after SECS
                   free the UI's memory after SECS seconds folded (default 10);
                   the bar stays on screen and unfolding starts the UI again
  --keep-loaded    never free it: unfolding is always instant, uses more RAM
  --measure        scripted unfold/search/fold run that prints timings, then exits
  -h, --help       this help
  -V, --version    print version

Hotkey: Ctrl+Shift+Space folds/unfolds the overlay. Esc goes back / folds.
The overlay never hides; it folds to a small always-on-top bar.";

pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--pack" => out.pack = Some(PathBuf::from(it.next().ok_or("--pack needs a path")?)),
            s if s.starts_with("--pack=") => out.pack = Some(PathBuf::from(&s["--pack=".len()..])),
            "--show" => out.start_unfolded = Some(true),
            "--start-folded" | "--start-hidden" => out.start_unfolded = Some(false),
            "--unload-after" => {
                let v = it
                    .next()
                    .ok_or("--unload-after needs a number of seconds")?;
                out.unload_after = Some(parse_secs(&v)?);
            }
            s if s.starts_with("--unload-after=") => {
                out.unload_after = Some(parse_secs(&s["--unload-after=".len()..])?)
            }
            "--keep-loaded" => out.unload_after = None,
            UI_PROCESS => out.ui_process = true,
            "--measure" => out.measure = true,
            "-h" | "--help" => out.help = true,
            "-V" | "--version" => out.version = true,
            other => return Err(format!("unknown argument: {other}\n\n{USAGE}")),
        }
    }
    Ok(out)
}

fn parse_secs(s: &str) -> Result<u64, String> {
    s.parse()
        .map_err(|_| format!("--unload-after needs a number of seconds, got {s:?}"))
}

/// Pick the pack path: `--pack`, else `$OA_PACK`, else the default path next
/// to the executable, else in the current directory. The returned path may
/// not exist (the UI then shows a friendly message).
pub fn resolve_pack(
    flag: Option<&Path>,
    env: Option<&str>,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(p) = flag {
        return p.to_path_buf();
    }
    if let Some(e) = env.filter(|e| !e.is_empty()) {
        return PathBuf::from(e);
    }
    let candidates: Vec<PathBuf> = [exe_dir, cwd]
        .into_iter()
        .flatten()
        .map(|d| d.join(DEFAULT_PACK_REL))
        .collect();
    candidates
        .iter()
        .find(|p| exists(p))
        .cloned()
        .or_else(|| candidates.last().cloned())
        .unwrap_or_else(|| PathBuf::from(DEFAULT_PACK_REL))
}

/// Every `data/<game>/*.pack.sqlite` under the base dirs (exe dir first, then
/// the current directory), one per game folder, sorted by folder name.
pub fn discover_packs(bases: &[&Path]) -> Vec<PathBuf> {
    let mut found: std::collections::BTreeMap<std::ffi::OsString, PathBuf> = Default::default();
    for base in bases {
        let Ok(games) = std::fs::read_dir(base.join("data")) else {
            continue;
        };
        for game in games.flatten() {
            let Ok(files) = std::fs::read_dir(game.path()) else {
                continue;
            };
            let mut packs: Vec<PathBuf> = files
                .flatten()
                .map(|f| f.path())
                .filter(|p| p.to_string_lossy().ends_with(".pack.sqlite"))
                .collect();
            packs.sort();
            if let Some(p) = packs.into_iter().next() {
                found.entry(game.file_name()).or_insert(p);
            }
        }
    }
    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Result<Args, String> {
        parse(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn flags() {
        assert_eq!(p(&[]).unwrap(), Args::default());
        assert!(p(&[]).unwrap().unfolded_at_start());
        assert!(!p(&["--start-folded"]).unwrap().unfolded_at_start());
        assert!(!p(&["--start-hidden"]).unwrap().unfolded_at_start());
        assert!(
            p(&["--start-folded", "--show"])
                .unwrap()
                .unfolded_at_start(),
            "last one wins"
        );
        assert_eq!(
            p(&["--pack", "x.sqlite"]).unwrap().pack,
            Some(PathBuf::from("x.sqlite"))
        );
        assert_eq!(
            p(&["--pack=y.sqlite"]).unwrap().pack,
            Some(PathBuf::from("y.sqlite"))
        );
        assert!(p(&["--pack"]).is_err());
        assert!(p(&["--bogus"]).is_err());
        assert!(p(&["--measure"]).unwrap().measure);
        assert!(p(&["-h"]).unwrap().help);
        assert_eq!(p(&["--unload-after", "3"]).unwrap().unload_after, Some(3));
        assert_eq!(p(&["--unload-after=0"]).unwrap().unload_after, Some(0));
        assert_eq!(p(&["--keep-loaded"]).unwrap().unload_after, None);
        assert!(p(&["--unload-after"]).is_err());
        assert!(p(&["--unload-after", "soon"]).is_err());
    }

    #[test]
    fn pack_resolution_order() {
        let exe = Path::new("/opt/oa");
        let cwd = Path::new("/home/me");
        let none = |_: &Path| false;
        assert_eq!(
            resolve_pack(
                Some(Path::new("/a.sqlite")),
                Some("/b"),
                Some(exe),
                Some(cwd),
                none
            ),
            PathBuf::from("/a.sqlite")
        );
        assert_eq!(
            resolve_pack(None, Some("/b"), Some(exe), Some(cwd), none),
            PathBuf::from("/b")
        );
        // Empty env var is ignored.
        let in_cwd = |q: &Path| q.starts_with("/home/me");
        assert_eq!(
            resolve_pack(None, Some(""), Some(exe), Some(cwd), in_cwd),
            cwd.join(DEFAULT_PACK_REL)
        );
        let both = |_: &Path| true;
        assert_eq!(
            resolve_pack(None, None, Some(exe), Some(cwd), both),
            exe.join(DEFAULT_PACK_REL),
            "exe dir wins"
        );
        // Nothing exists: report the cwd path so the message is useful.
        assert_eq!(
            resolve_pack(None, None, Some(exe), Some(cwd), none),
            cwd.join(DEFAULT_PACK_REL)
        );
        assert_eq!(
            resolve_pack(None, None, None, None, none),
            PathBuf::from(DEFAULT_PACK_REL)
        );
    }

    #[test]
    fn discovers_one_pack_per_game_folder() {
        let root = std::env::temp_dir().join(format!("oa-discover-{}", std::process::id()));
        let (exe, cwd) = (root.join("exe"), root.join("cwd"));
        for (dir, file) in [
            (exe.join("data/stardew"), "stardew.pack.sqlite"),
            (exe.join("data/stardew"), "notes.txt"),
            (exe.join("data/empty"), "readme.txt"),
            (cwd.join("data/stardew"), "other.pack.sqlite"),
            (cwd.join("data/village_in_the_shade"), "vits.pack.sqlite"),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(file), b"").unwrap();
        }
        let got = discover_packs(&[&exe, &cwd, &root.join("missing")]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            got,
            vec![
                exe.join("data/stardew/stardew.pack.sqlite"),
                cwd.join("data/village_in_the_shade/vits.pack.sqlite"),
            ],
            "exe dir wins per game; folders without a pack are ignored"
        );
    }
}
