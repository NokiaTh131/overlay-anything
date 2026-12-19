//! Command-line flags and pack path resolution (hand-rolled: no clap, smaller binary).

use std::path::{Path, PathBuf};

/// Relative location of the default pack.
pub const DEFAULT_PACK_REL: &str = "data/stardew/stardew.pack.sqlite";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Args {
    pub pack: Option<PathBuf>,
    /// `Some(true)` = `--show`, `Some(false)` = `--start-folded`, `None` = default (unfolded).
    pub start_unfolded: Option<bool>,
    /// Scripted measurement run (see docs/overlay.md).
    pub measure: bool,
    pub help: bool,
    pub version: bool,
}

impl Args {
    pub fn unfolded_at_start(&self) -> bool {
        self.start_unfolded.unwrap_or(true)
    }
}

pub const USAGE: &str = "\
overlay-anything - searchable game knowledge overlay

USAGE: overlay-anything [--pack PATH] [--show | --start-folded] [--measure]

  --pack PATH      pack file (default: $OA_PACK, else data/stardew/stardew.pack.sqlite
                   next to the executable, else in the current directory)
  --show           start unfolded (default)
  --start-folded   start folded to the compact bar (--start-hidden is an old alias)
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
            "--measure" => out.measure = true,
            "-h" | "--help" => out.help = true,
            "-V" | "--version" => out.version = true,
            other => return Err(format!("unknown argument: {other}\n\n{USAGE}")),
        }
    }
    Ok(out)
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
}
