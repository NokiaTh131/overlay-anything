//! What the resident process and the UI process say to each other.
//!
//! The resident starts the UI with piped stdin/stdout. Every message is one
//! text line; a handoff is followed by the bar's raw RGBA pixels.
//!
//! resident -> UI: the [`Session`] to resume (or `null`), then any number of
//! `toggle`, then `release` (or end of file) to make the UI exit.
//! UI -> resident: `ready` once the first frame is on screen, and `handoff`
//! when it has been folded long enough to be unloaded.

use crate::state::WhereNowInputs;
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

pub const TOGGLE: &str = "toggle";
pub const RELEASE: &str = "release";
const READY: &str = "ready";
const HANDOFF: &str = "handoff ";
/// Larger than any real bar; only guards against a garbled header.
const MAX_PIXELS: u64 = 64 << 20;

/// Everything needed to reopen the UI exactly as it was folded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The open game's pack (`None` on the first "Choose a game" screen).
    pub pack: Option<PathBuf>,
    pub picking: bool,
    pub game_sel: usize,
    pub query: String,
    pub selected: usize,
    /// Entity ids of the open cards, bottom first.
    pub cards: Vec<String>,
    pub where_now: WhereNowInputs,
    /// Unfolded window size in points.
    pub size: [f32; 2],
    /// Top-left corner in points. The resident updates it when the bar is dragged.
    pub pos: [f32; 2],
}

/// Geometry of the folded bar in physical pixels.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BarShape {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// Clicks at or right of this x close the overlay; left of it they unfold.
    pub close_from: u32,
    /// Width of the game's colour band, which does not react to hovering.
    pub band: u32,
    /// Physical pixels per point.
    pub scale: f32,
}

/// The folded bar as the UI last drew it.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub shape: BarShape,
    /// `w * h * 4` bytes, top row first.
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    /// How many toggles the UI had seen. If the resident has sent more, the
    /// handoff is out of date and is dropped.
    pub toggles: u32,
    pub session: Session,
    pub bar: BarShape,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FromUi {
    Ready,
    Handoff(Box<Header>, Vec<u8>),
}

pub fn write_ready(w: &mut impl Write) -> io::Result<()> {
    writeln!(w, "{READY}")?;
    w.flush()
}

pub fn write_handoff(w: &mut impl Write, header: &Header, rgba: &[u8]) -> io::Result<()> {
    writeln!(w, "{HANDOFF}{}", serde_json::to_string(header)?)?;
    w.write_all(rgba)?;
    w.flush()
}

/// Next message from the UI; `None` at end of file.
pub fn read_from_ui(r: &mut impl BufRead) -> io::Result<Option<FromUi>> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_owned());
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let line = line.trim_end();
    if line == READY {
        return Ok(Some(FromUi::Ready));
    }
    let json = line
        .strip_prefix(HANDOFF)
        .ok_or_else(|| bad("unknown message"))?;
    let header: Header = serde_json::from_str(json)?;
    let len = u64::from(header.bar.w) * u64::from(header.bar.h) * 4;
    if len == 0 || len > MAX_PIXELS {
        return Err(bad("bad bar size"));
    }
    let mut rgba = vec![0; len as usize];
    r.read_exact(&mut rgba)?;
    Ok(Some(FromUi::Handoff(Box::new(header), rgba)))
}

#[cfg(test)]
pub mod sample {
    use super::*;

    pub fn header(toggles: u32) -> Header {
        Header {
            toggles,
            session: Session {
                pack: Some("data/x.pack.sqlite".into()),
                picking: false,
                game_sel: 0,
                query: "abi\n\"gail\"".into(),
                selected: 2,
                cards: vec!["npc:abigail".into(), "item:amethyst".into()],
                where_now: WhereNowInputs::default(),
                size: [520.0, 640.0],
                pos: [10.0, 20.0],
            },
            bar: BarShape {
                x: 20,
                y: 40,
                w: 100,
                h: 20,
                close_from: 80,
                band: 20,
                scale: 2.0,
            },
        }
    }

    pub fn bar() -> Bar {
        Bar {
            shape: header(0).bar,
            rgba: [0x1a, 0x1a, 0x1a, 0xff].repeat(100 * 20),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let h = sample::header(3);
        // Pixels that look like line breaks must not confuse the reader.
        let px = vec![b'\n'; 100 * 20 * 4];
        let mut wire = Vec::new();
        write_ready(&mut wire).unwrap();
        write_handoff(&mut wire, &h, &px).unwrap();
        write_ready(&mut wire).unwrap();
        let mut r = &wire[..];
        assert_eq!(read_from_ui(&mut r).unwrap(), Some(FromUi::Ready));
        assert_eq!(
            read_from_ui(&mut r).unwrap(),
            Some(FromUi::Handoff(Box::new(h), px))
        );
        assert_eq!(read_from_ui(&mut r).unwrap(), Some(FromUi::Ready));
        assert_eq!(read_from_ui(&mut r).unwrap(), None);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(read_from_ui(&mut &b"hello\n"[..]).is_err());
        assert!(read_from_ui(&mut &b"handoff {}\n"[..]).is_err());
        let mut wire = Vec::new();
        write_handoff(&mut wire, &sample::header(0), &[0; 8]).unwrap();
        assert!(read_from_ui(&mut &wire[..]).is_err(), "truncated pixels");
    }
}
