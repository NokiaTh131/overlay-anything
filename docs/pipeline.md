# Data pipeline (`oa-pipeline`)

`oa-pipeline` turns wiki pages and seed candidate files into a validated pack,
puts it in front of a human for review, and compiles the approved pack into the
SQLite file the overlay reads.

```
 scope.json ──fetch──▶ cache/wiki/*.json ─┐
                                          ├─build─▶ staging/<game>/pack.json
 data/<game>/seed/*.json ─────────────────┘         staging/<game>/review-report.{md,json}
                                                          │ human reads the report
                                                    approve --reviewer <name>
                                                          ▼
                                                 data/<game>/pack.json (approved)
                                                          │
                                                       compile
                                                          ▼
                                                    <game>.sqlite
```

Nothing is approved automatically. `build` always writes `review_status:
"unreviewed"`; only `approve` (which requires `--reviewer`) produces an approved
pack, and `compile` refuses unreviewed packs unless `--allow-unreviewed` is given.

## Commands

All paths are relative to `--root` (default: the current directory), which must
contain `data/`, and normally `schema/` (an embedded copy of the schemas is used
if `schema/` is missing). `staging/` and `cache/` are created on demand and are
local build artefacts (not meant to be committed).

| command | what it does |
|---|---|
| `oa-pipeline fetch --game stardew [--scope FILE] [--refresh]` | Downloads every page listed in `data/stardew/scope.json` into `cache/wiki/`, plus each villager and item page's main picture into `cache/wiki/images/`. Cached pages and pictures are not requested again unless `--refresh`. Needs `curl` on the PATH. `build` puts pictures in `staging/<game>/images/`, `approve` copies them to `data/<game>/images/`, and `compile` stores them in the pack. |
| `oa-pipeline build --game stardew [--scope FILE]` | Cached wiki pages + seed files → extract → validate each fact → merge → diff against the approved pack → `staging/stardew/`. Prints a summary. Exit 1 if the assembled pack is invalid. |
| `oa-pipeline approve --game stardew --reviewer <name>` | Re-validates `staging/stardew/pack.json`, sets `review_status: "approved"`, writes `data/stardew/pack.json` and appends a line (time, reviewer, counts) to `data/stardew/approvals.jsonl`. Refuses without `--reviewer`. |
| `oa-pipeline compile --input <pack.json> --out <file.sqlite> [--allow-unreviewed]` | Validates the pack (schema + integrity) and writes the SQLite pack with `oa_core::pack::compile`. Refuses `unreviewed` packs without the flag. |
| `oa-pipeline validate <pack.json>` | Schema validation + `check_integrity`; exit 0 if valid. |

Exit codes: 0 success, 1 failure, 2 usage error.

Typical session:

```sh
cargo run -p oa-pipeline -- fetch --game stardew      # polite: ~1 request/s, cached
cargo run -p oa-pipeline -- build --game stardew
$EDITOR staging/stardew/review-report.md              # read it!
cargo run -p oa-pipeline -- approve --game stardew --reviewer "your name"
cargo run -p oa-pipeline -- compile --input data/stardew/pack.json --out stardew.sqlite
```

## Modules

| module | role |
|---|---|
| `wiki` | MediaWiki API client behind the `HttpGet` trait (real impl: the system `curl`, for HTTP/2). |
| `parse` | Small wikitext parser + deterministic extractors. |
| `llm` | `LlmExtractor` trait, `DisabledLlm`, `MockLlm`, output parsing/validation. |
| `seed` | Reads and expands seed/candidate files (`docs/seed-format.md`). |
| `validate` | JSON Schema validation (`jsonschema` crate), per fact and per pack. |
| `merge` | Source-ordered merge, dedup, dangling-reference rejection. |
| `review` | Diff against the approved pack; Markdown + JSON report. |
| `build` | Orchestrates a build; `Scope`, `Layout`, `PackMeta`. |
| `stardew` | Typed Stardew extensions (`NpcExt`, `ItemExt`, `LocationExt`, `SoldAtData`, `FoundInData`, `CraftedFromData`). |
| `cli` | Hand-rolled argument parsing and the five commands. |

### Fetching (`wiki`)

* API: `https://stardewvalleywiki.com/mediawiki/api.php` (override with
  `wiki_api` in `scope.json`), query
  `action=query&prop=revisions&rvprop=content|timestamp&rvslots=main&redirects=1&format=json&formatversion=2`,
  up to 50 titles per request; `continue` responses are followed.
* Generic User-Agent `overlay-anything-pipeline/0.1 (+open-source data tool)`;
  no personal information is sent.
* Rate limit: at least 1 s between requests (`RateLimiter` with an injectable
  `Clock`, so tests run without sleeping).
* Cache: `cache/wiki/<sanitised title>.json` holding `title`, `resolved_title`
  (after normalisation/redirects), `source_url`, `retrieved_at` (RFC 3339 UTC,
  formatted without chrono), `revision_timestamp`, `wikitext`. Sanitising maps
  spaces to `_` and every other byte outside `[A-Za-z0-9_-]` to `~XX`, so file
  names are safe and collision-free. Missing pages are reported, not cached.

### Extraction (`parse`)

The parser handles nested `{{templates}}` with positional and `name=value`
parameters, `[[links|text]]` (File:/Category: links are not articles), headings,
and strips comments, `<ref>`s and simple HTML. Unbalanced markup degrades to
text; it never panics.

Extractors (pages are chosen by their list in `scope.json`):

* **Villager infobox** (`{{Infobox villager}}`): `birthday` (`Fall 13`,
  `{{Season|Fall}} 13`, `13 Fall`), `marriage` → `marriageable`, `address`
  (a linked address also becomes `home: location:<slug>`), `lives`, `family`.
* **Gift lists**: sections titled Love/Like/Neutral/Dislike/Hate; items are
  taken from `{{name|X}}`-style templates and article links (quotes, universal
  taste boilerplate and the Friendship page are ignored) → `gift_*` relations.
* **Item infobox** (`{{Infobox}}`): `category` (mapped to the schema's
  `item_category`), `season`, `sellprice` (number or `{{Prices|N}}`),
  `growth` → `grow_days`, `regrowth` → `regrows`, `edibility` → `energy`.
* **Schedules**: inside `==Schedule==`, a sub-section whose heading names a
  season/weekday/rain/"regular" and whose wikitable rows all have a parseable
  time and a linked location becomes a rule (key and priority per the tiers in
  `docs/seed-format.md`). Anything else in the section is *prose* and goes to
  the LLM extractor.

Shop and festival pages are fetched for reviewers but have no extractor yet
(listed in the report under "no extractor yet").

Deterministic facts get `source_type: "wiki_api"`, `source_url` = page URL,
`retrieved_at` from the cache record, `confidence: 0.9`.

### LLM extraction (`llm`)

```rust
pub trait LlmExtractor {
    fn extract_schedule(&self, npc_id: &str, page_title: &str, prose: &str)
        -> Result<String, LlmError>;   // raw JSON text: array of schedule rules
}
```

* Implementations: `DisabledLlm` (always `Err(LlmError::Disabled)`) and
  `MockLlm` (canned strings, for tests). There is no real client yet; the
  prompt contract is `llm::schedule_prompt`. A real client should implement
  the trait and be wired into `cli::cmd_build` behind an explicit opt-in.
* The CLI uses `DisabledLlm`: schedule prose is skipped and each page is listed
  in the report under **"skipped (no LLM)"**.
* Output is never trusted: malformed JSON, a non-array, a rule for another NPC
  and schema-invalid rules are **rejected** (category `llm` in the report, also
  logged to stderr). Accepted rules get `source_type: "llm_extracted"`, the
  page's `source_url`/`retrieved_at`, and confidence `min(claimed, 0.6)`.

### Seeds (`seed`)

See `docs/seed-format.md`. `page` → `source_url`, defaults filled in, `page`
removed, explicit fields kept. A file that is not valid JSON is rejected as a
whole (category `file`); other files still load.

### Validation (`validate`)

`base.schema.json` and `stardew.schema.json` are registered in a `jsonschema`
registry under their `$id`s, so the relative `$ref` resolves offline. Each
fact is validated alone against
`allOf [base#/$defs/<def>, stardew#/$defs/<def> (if present)]`, so one bad
fact is rejected without affecting others. The assembled pack is then
validated as a whole against `stardew.schema.json`, and
`oa_core::pack::check_integrity` must pass.

### Merge (`merge`)

Order: wiki_api facts, then accepted LLM facts, then seed files
(`locations.json`, `items*.json`, `npcs*.json`, then the rest alphabetically).

* Entities, schedule rules, festivals: the first definition of an id wins;
  later ones are listed under *duplicates* with the fields that differ.
* Relations are deduplicated on (subject, predicate, object).
* Relations, schedules and festivals that reference an entity (or festival)
  not in the merged pack are rejected (category `dangling`), so the result
  always passes `check_integrity`. A gift relation to an item nobody defined
  shows up here — add the item to a seed file to keep it.

Note: because wiki facts come first, a wiki-extracted NPC replaces the seed
NPC of the same id (its summary/aliases/occupation are then dropped; the
report shows the differing fields).

### Review report (`review`)

`staging/<game>/review-report.md` (for humans) and `review-report.json` (same
content, for tools) list:

* **added / changed / removed** compared with `data/<game>/pack.json`
  (changed facts show field-level `before`/`after` with dotted paths such as
  `ext.birthday.day`; `retrieved_at` alone is not a change);
* **rejected** facts with their origin, category (`schema`, `dangling`, `llm`,
  `file`) and reason;
* **duplicates** (first definition wins);
* **skipped** pages ("skipped (no LLM)", "not in wiki cache", "no extractor yet",
  "LLM error");
* extractor **notes**.

## What is unverified

* **The wiki extractors have never seen live wikitext.** stardewvalleywiki.com
  was blocked in the environment where the pipeline was written, so template
  names and parameter names (`Infobox villager`, `birthday`, `marriage`,
  `address`, `family`, `{{name|…}}`, `Infobox`, `sellprice`, `growth`,
  `regrowth`, `edibility`, gift section headings, schedule table layout) are
  modelled from memory in the fixtures under
  `crates/pipeline/tests/fixtures/wiki/`. Before trusting `wiki_api` facts:
  run `fetch` for a few pages, compare the cached wikitext with the fixtures,
  adjust the extractors and fixtures, and review the first build's report
  carefully.
* The real HTTP path (`UreqHttp`, proxies, API errors such as
  `maxlag`/rate limits) has only been exercised through the fake transport.
* No real LLM client exists; prose schedules are skipped.
* Shop inventories and festival pages are not extracted.
