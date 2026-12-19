//! overlay-anything core: schema types, pack loading, search and `where_is()`.
//!
//! No UI and no network dependencies. A pack is a read-only SQLite file.

pub mod model;
pub mod pack;

pub use model::*;
pub mod fuzzy;
pub mod query;
pub mod schedule;

pub use query::{
    Direction, Error, MatchKind, Pack, PackStats, RelationView, SearchHit, WhereIs, WhereIsQuery,
};
pub use schedule::{format_time, parse_time};
