//! `oa-pipeline`: turns wiki pages and seed candidate files into a validated,
//! human-reviewed pack.
//!
//! Flow: `fetch` (MediaWiki API -> on-disk cache) -> `build` (cache + seeds ->
//! extract -> per-fact JSON Schema validation -> merge -> diff -> staging +
//! review report) -> `approve` (human) -> `compile` (SQLite pack).
//!
//! See `docs/pipeline.md`.

pub mod build;
pub mod cli;
pub mod llm;
pub mod merge;
pub mod parse;
pub mod review;
pub mod seed;
pub mod stardew;
pub mod util;
pub mod validate;
pub mod vits;
pub mod wiki;
