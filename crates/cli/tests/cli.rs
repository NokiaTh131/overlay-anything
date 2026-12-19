//! End-to-end runs of the `oa` binary against a tiny compiled pack.

use oa_core::model::*;
use std::path::PathBuf;
use std::process::Command;

fn prov() -> Provenance {
    Provenance {
        source_url: "https://example.invalid/wiki".into(),
        source_type: SourceType::WikiApi,
        retrieved_at: "2026-12-19T00:00:00Z".into(),
        confidence: 0.9,
    }
}

fn ent(id: &str, kind: EntityKind, name: &str) -> Entity {
    Entity {
        id: id.into(),
        kind,
        name: name.into(),
        aliases: vec![],
        summary: Some(format!("About {name}.")),
        ext: serde_json::Value::Null,
        provenance: prov(),
    }
}

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn pack(tag: &str) -> Tmp {
    let doc = PackDoc {
        schema_version: SCHEMA_VERSION,
        game: "t".into(),
        game_name: "T".into(),
        pack_version: "1".into(),
        data_license: "CC0-1.0".into(),
        attribution: "x".into(),
        review_status: "unreviewed".into(),
        accent: None,
        entities: vec![
            ent("npc:abigail", EntityKind::Npc, "Abigail"),
            ent("item:parsnip", EntityKind::Item, "Parsnip"),
            ent("location:mountain", EntityKind::Location, "Mountain"),
        ],
        relations: vec![Relation {
            subject: "npc:abigail".into(),
            predicate: Predicate::GiftLikes,
            object: "item:parsnip".into(),
            data: serde_json::Value::Null,
            provenance: prov(),
        }],
        schedules: vec![ScheduleRule {
            id: "npc:abigail/default".into(),
            npc: "npc:abigail".into(),
            priority: 130,
            label: "default".into(),
            conditions: Conditions::default(),
            entries: vec![ScheduleEntry {
                time: 900,
                location: "location:mountain".into(),
                x: Some(1),
                y: Some(2),
                note: Some("by the lake".into()),
            }],
            provenance: prov(),
        }],
        festivals: vec![],
    };
    let path = std::env::temp_dir().join(format!("oa-cli-{tag}-{}.sqlite", std::process::id()));
    oa_core::pack::compile(&doc, &path).unwrap();
    Tmp(path)
}

fn oa(p: &Tmp, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_oa"))
        .arg("--pack")
        .arg(&p.0)
        .args(args)
        .env_remove("OA_PACK")
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
    )
}

#[test]
fn search_text_and_json() {
    let p = pack("search");
    let (code, out, _) = oa(&p, &["search", "parsnp"]);
    assert_eq!(code, 0);
    assert!(out.contains("item:parsnip"), "{out}");
    let (code, out, _) = oa(&p, &["search", "abigail", "--json"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v[0]["id"], "npc:abigail");
    assert_eq!(v[0]["matched_by"], "exact");
}

#[test]
fn get_rel_where_rules_info() {
    let p = pack("cmds");
    let (code, out, _) = oa(&p, &["get", "Abigail"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("npc:abigail"));
    let (_, out, _) = oa(&p, &["rel", "parsnip"]);
    assert!(out.contains("Liked by") && out.contains("Abigail"), "{out}");
    let (code, out, _) = oa(&p, &["where", "abigail", "spring", "3", "10:30am"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("Mountain") && out.contains("by the lake") && out.contains("default"),
        "{out}"
    );
    let (_, out, _) = oa(
        &p,
        &[
            "where",
            "abigail",
            "fall",
            "3",
            "700",
            "--weather",
            "storm",
            "--json",
        ],
    );
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["since"], serde_json::Value::Null);
    assert_eq!(v["until"], 900);
    let (_, out, _) = oa(&p, &["rules", "abigail"]);
    assert!(out.contains("[130] default"), "{out}");
    let (code, out, err) = oa(&p, &["info"]);
    assert_eq!(code, 0);
    assert!(out.contains("entities: 3"), "{out}");
    assert!(err.contains("unreviewed"), "{err}");
    let (code, out, _) = oa(&p, &["bench-startup"]);
    assert_eq!(code, 0);
    assert!(out.contains("first query"));
}

#[test]
fn errors_have_exit_codes() {
    let p = pack("errs");
    assert_eq!(oa(&p, &["get", "zzzzzzzzzzz"]).0, 1);
    assert_eq!(oa(&p, &["where", "abigail", "spring", "40", "900"]).0, 2);
    assert_eq!(oa(&p, &["where", "abigail", "spring", "4", "25:99"]).0, 2);
    assert_eq!(oa(&p, &["frobnicate"]).0, 2);
    assert_eq!(oa(&p, &["where", "nobodyhere", "spring", "4", "900"]).0, 1);
    let out = Command::new(env!("CARGO_BIN_EXE_oa"))
        .args(["--pack", "/nonexistent/p.sqlite", "info"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}
