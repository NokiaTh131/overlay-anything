//! Search expectations on the real Stardew pack. Fails when the pack is
//! missing unless OA_ALLOW_MISSING_PACK=1.
mod common;

use oa_core::Pack;

fn open() -> Option<Pack> {
    let path = common::repo_file("data/stardew/stardew.pack.sqlite");
    if !path.exists() {
        assert!(
            std::env::var("OA_ALLOW_MISSING_PACK").is_ok_and(|v| v == "1"),
            "{} is missing (set OA_ALLOW_MISSING_PACK=1 to skip)",
            path.display()
        );
        println!("skipped: pack not built ({} missing)", path.display());
        return None;
    }
    Some(Pack::open(&path).expect("open real pack"))
}

#[test]
fn real_pack_top_hits() {
    let Some(p) = open() else { return };
    let mut failures = Vec::new();
    for (q, want) in [
        ("parsnp", "item:parsnip"),
        ("blue jazz", "item:blue_jazz"),
        ("blue jaz", "item:blue_jazz"),
        ("pierre", "npc:pierre"),
        ("abigail", "npc:abigail"),
        ("abigial", "npc:abigail"),
    ] {
        let hits = p.search(q, 10).unwrap();
        let got = hits.first().map(|h| h.id.as_str()).unwrap_or("<none>");
        if got != want {
            let ids: Vec<_> = hits
                .iter()
                .map(|h| format!("{} ({:?})", h.id, h.matched_by))
                .collect();
            failures.push(format!(
                "{q:?}: top {got}, expected {want}; hits: {}",
                ids.join(", ")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn real_pack_where_is_by_name() {
    let Some(p) = open() else { return };
    let w = p
        .where_is(
            "Abigail",
            oa_core::Season::Spring,
            2,
            1200,
            oa_core::Weather::Sun,
        )
        .unwrap();
    assert!(w.is_some(), "Abigail should have a schedule on spring 2");
}
