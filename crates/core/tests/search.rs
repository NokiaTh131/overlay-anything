//! Search over a small synthetic pack compiled to a temp file.
mod common;

use oa_core::{EntityKind, MatchKind, Pack};

fn pack() -> (common::TempPack, Pack) {
    let tmp = common::compile_temp(&common::small_doc(), "search");
    let pack = Pack::open(&tmp.0).expect("open");
    (tmp, pack)
}

fn top(p: &Pack, q: &str) -> (String, MatchKind) {
    let hits = p.search(q, 10).unwrap();
    let h = hits.first().unwrap_or_else(|| panic!("no hits for {q:?}"));
    (h.id.clone(), h.matched_by)
}

#[test]
fn exact_name_and_case() {
    let (_t, p) = pack();
    assert_eq!(
        top(&p, "Parsnip"),
        ("item:parsnip".into(), MatchKind::Exact)
    );
    assert_eq!(
        top(&p, "  pArSnIp "),
        ("item:parsnip".into(), MatchKind::Exact)
    );
    // Exact beats prefix: Parsnip Seeds comes second.
    let hits = p.search("parsnip", 10).unwrap();
    assert_eq!(hits[1].id, "item:parsnip_seeds");
    assert_eq!(hits[1].matched_by, MatchKind::Prefix);
    assert!(hits[0].score > hits[1].score);
}

#[test]
fn exact_alias_and_id() {
    let (_t, p) = pack();
    assert_eq!(top(&p, "abby"), ("npc:abigail".into(), MatchKind::Exact));
    assert_eq!(
        top(&p, "saloon"),
        ("location:saloon".into(), MatchKind::Exact)
    );
    assert_eq!(top(&p, "npc:gus"), ("npc:gus".into(), MatchKind::Exact));
}

#[test]
fn typo_tolerance() {
    let (_t, p) = pack();
    assert_eq!(top(&p, "parsnp"), ("item:parsnip".into(), MatchKind::Fuzzy));
    assert_eq!(top(&p, "abigial"), ("npc:abigail".into(), MatchKind::Fuzzy));
    assert_eq!(top(&p, "amethist").0, "item:amethyst");
    assert_eq!(top(&p, "blue jazzz").0, "item:blue_jazz");
    // Nothing close: no hits rather than garbage.
    assert!(p.search("zzzzzzzz", 10).unwrap().is_empty());
}

#[test]
fn partial_and_multi_word() {
    let (_t, p) = pack();
    assert_eq!(top(&p, "blue jazz").0, "item:blue_jazz");
    assert_eq!(top(&p, "blue jaz").0, "item:blue_jazz");
    assert_eq!(
        top(&p, "blue ja"),
        ("item:blue_jazz".into(), MatchKind::Prefix)
    );
    assert_eq!(top(&p, "jazz").0, "item:blue_jazz");
    // An alias prefix counts as a prefix match.
    assert_eq!(top(&p, "jaz"), ("item:blue_jazz".into(), MatchKind::Prefix));
    // A word prefix inside a name goes through full text, name above alias.
    assert_eq!(
        top(&p, "seed"),
        ("item:parsnip_seeds".into(), MatchKind::FullText)
    );
}

#[test]
fn npc_ranks_before_location() {
    let (_t, p) = pack();
    let hits = p.search("pierre", 10).unwrap();
    assert_eq!(hits[0].id, "npc:pierre");
    assert_eq!(hits[0].kind, EntityKind::Npc);
    assert!(hits
        .iter()
        .any(|h| h.id == "location:pierres_general_store"));
    let pos = |id: &str| hits.iter().position(|h| h.id == id).unwrap();
    assert!(pos("npc:pierre") < pos("location:pierres_general_store"));
}

#[test]
fn full_text_name_beats_summary() {
    let (_t, p) = pack();
    // "pumpkin": exact item, then recipe by prefix.
    let hits = p.search("pumpkin", 10).unwrap();
    assert_eq!(hits[0].id, "item:pumpkin");
    assert_eq!(hits[1].id, "recipe:pumpkin_soup");
    // The NPC's name outranks summaries that mention her.
    let hits = p.search("abigail", 10).unwrap();
    assert_eq!(hits[0].id, "npc:abigail");
    assert!(hits
        .iter()
        .any(|h| h.id == "item:amethyst" && h.matched_by == MatchKind::FullText));
    assert_eq!(
        top(&p, "family"),
        ("npc:abigail".into(), MatchKind::FullText)
    );
    // Summary-only hit.
    assert_eq!(top(&p, "butterflies").0, "item:blue_jazz");
}

#[test]
fn no_duplicates_and_limit() {
    let (_t, p) = pack();
    for q in [
        "pierre",
        "parsnip",
        "store",
        "a",
        "abigail",
        "general store",
    ] {
        let hits = p.search(q, 10).unwrap();
        let mut ids: Vec<_> = hits.iter().map(|h| h.id.clone()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicates for {q:?}");
        for w in hits.windows(2) {
            assert!(w[0].score >= w[1].score, "not sorted for {q:?}");
        }
    }
    assert_eq!(p.search("parsnip", 1).unwrap().len(), 1);
    assert!(p.search("parsnip", 0).unwrap().is_empty());
}

#[test]
fn fts_syntax_does_not_error() {
    let (_t, p) = pack();
    for q in [
        "\"",
        "\"\"",
        "*",
        "-",
        "^",
        "(",
        ")",
        "blue AND",
        "OR",
        "NOT jazz",
        "NEAR(blue jazz)",
        "name:pierre",
        "pierre*",
        "{a b}",
        "a\"b",
        "\"unterminated",
        "'",
        "+++",
        ":",
        "col : x",
        "\u{0}",
        "🍓",
        "ä",
        "pierre's",
        "café",
        "%",
        "_",
        "\\",
    ] {
        p.search(q, 10)
            .unwrap_or_else(|e| panic!("search({q:?}) failed: {e}"));
    }
    assert_eq!(top(&p, "blue* jazz\"").0, "item:blue_jazz");
    assert_eq!(top(&p, "pierre's").0, "location:pierres_general_store");
}

#[test]
fn empty_query() {
    let (_t, p) = pack();
    assert!(p.search("", 10).unwrap().is_empty());
    assert!(p.search("   \t ", 10).unwrap().is_empty());
}

#[test]
fn resolve_names_and_ids() {
    let (_t, p) = pack();
    assert_eq!(
        p.resolve("npc:abigail", None).unwrap().as_deref(),
        Some("npc:abigail")
    );
    assert_eq!(
        p.resolve("Abigail", None).unwrap().as_deref(),
        Some("npc:abigail")
    );
    assert_eq!(
        p.resolve("abigial", Some(EntityKind::Npc))
            .unwrap()
            .as_deref(),
        Some("npc:abigail")
    );
    assert_eq!(
        p.resolve("Pierre's General Store", Some(EntityKind::Location))
            .unwrap()
            .as_deref(),
        Some("location:pierres_general_store")
    );
    // Kind filter: "pumpkin" as a recipe.
    assert_eq!(
        p.resolve("pumpkin", Some(EntityKind::Recipe))
            .unwrap()
            .as_deref(),
        Some("recipe:pumpkin_soup")
    );
    assert_eq!(
        p.resolve("item:parsnip", Some(EntityKind::Npc)).unwrap(),
        None
    );
    assert_eq!(p.resolve("", None).unwrap(), None);
    assert_eq!(p.resolve("qqqqqqqqqq", None).unwrap(), None);
}
