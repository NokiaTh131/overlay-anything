# Decisions

Each entry: the decision, the alternatives considered, and why. Grouped by area.

## Environment and data source

1. **The shipped Stardew pack is Claude-authored, not wiki-derived.**
   *Alternatives:* ship no data; scrape a mirror; fetch through a summarising web tool.
   *Why:* `stardewvalleywiki.com` is not on the build environment's network allow-list
   (the MediaWiki API call returned a proxy 403; a page fetch through the web tool
   failed too). Mirrors were not tried (the environment's policy says not to probe other
   hosts, and the spec names the official wiki). An empty pack would leave nothing to
   test search/where_is against. So the seed files in `data/stardew/seed/` were written
   from model knowledge, every fact marked `source_type: llm_extracted` with an honest
   per-fact confidence (mean 0.63; 67 of 181 schedule rules below 0.5), and the pack is
   `review_status: unreviewed`. The pipeline's live path is implemented and the owner
   will run it on their own PC; wiki facts override seed facts with the same id.

2. **No LLM extraction in this run.** *Alternatives:* call an LLM through some endpoint.
   *Why:* no LLM API key in the environment. The `LlmExtractor` trait exists with
   `DisabledLlm` (default) and `MockLlm` (tests). Skipped prose is listed in the review
   report as "skipped (no LLM)".

3. **Smoke mode for the first live run** (`--smoke`, `data/stardew/scope.smoke.json`:
   Abigail + Parsnip; `build --wiki-only` skips seeds; `[parse]` lines per page with the
   templates actually seen when an infobox isn't found). *Alternative:* only a full run.
   *Why:* the parsers were only tested on fixtures written from memory, so the first
   contact with real wikitext should be cheap and readable.

## Workspace and dependencies

4. **Package names `oa-core`, `oa-cli`, `oa-overlay`, `oa-pipeline`** (directories keep
   `core`, `cli`, `overlay`, `pipeline`). *Alternative:* a package literally named `core`.
   *Why:* `core` shadows Rust's built-in `core` crate and breaks `core::` paths.

5. **Dependency list (each justified):**
   * `serde` + `serde_json` (core, cli, pipeline): the schema is JSON; needed everywhere.
   * `rusqlite` with `bundled` (core; dev-dep of pipeline): SQLite FTS5 + trigram tokenizer
     with no system library; prepared statements, read-only open.
   * `eframe` 0.38, `default-features = false` + `default_fonts`, `x11`, `wayland`, `glow`
     (overlay): the spec's UI stack; clipboard, accesskit, persistence, web and system
     fonts left out to cut size and RAM.
   * `global-hotkey` 0.11 (overlay, **Windows/macOS only**): the spec's hotkey crate.
   * `x11rb` 0.13 (overlay, **Linux only**): our own blocking X11 key grab, because
     `global-hotkey` 0.11 on Linux wakes every 50 ms (measured 0.1-0.4% CPU while
     hidden). winit already depends on x11rb, so no new crate enters the build.
   * `jsonschema` 0.66, default features off (pipeline): JSON Schema 2020-12 validation
     with an offline registry; the pipeline must reject schema-invalid facts.
   * The pipeline downloads with the system `curl` (v0.3; was `ureq`): the Stardew
     wiki's Cloudflare answers 403 to HTTP/1.1 clients and ureq has no HTTP/2.
     curl ships with Windows 10+, Linux and macOS.
   * `image` 0.25 (png + webp, pipeline; png, overlay): pictures. The overlay
     already had it through eframe.
   * `criterion` 0.8, default features off (dev-only, core): the spec's benchmark tool.
   * Not used: `clap` (hand-rolled argument parsing in all three binaries: a few flags,
     faster build, smaller binary), `strsim`/`nucleo` (own ~40-line Damerau-Levenshtein),
     `chrono` (RFC 3339 formatting by hand), `tempfile` (std temp dir + unique names).

6. **Release profile exactly as specified** (`lto = "fat"`, `codegen-units = 1`,
   `opt-level = 3`, `strip = true`, `panic = "abort"`). Benchmarks use Cargo's `bench` profile,
   which inherits these settings (Cargo ignores `panic` there, so criterion can unwind).

## Schema and pack format

7. **JSON Schema is the source of truth; Rust mirrors it.** `schema/base.schema.json`
   (game-agnostic) + `schema/stardew.schema.json` (`allOf` base + typed `ext`/`data`).
   Tests round-trip all pack JSON through the Rust types (value equality) and check
   every schema enum equals the Rust enum's `ALL` list. *Alternative:* generate schema
   from Rust with `schemars`. *Why:* the spec makes the schema canonical, and it avoids
   a proc-macro dependency in core.

8. **Per-game extensions are raw JSON in core, typed in the pipeline.** `Entity.ext` and
   `Relation.data` are `serde_json::Value` in `oa-core`; `oa_pipeline::stardew` has the
   typed structs (`deny_unknown_fields`). *Why:* keeps core and the overlay game-agnostic
   (the overlay renders any `ext` generically); one convention crosses the boundary:
   an NPC's `ext.home` is used by `where_is` before the first schedule entry.

9. **Schedules as prioritised rules.** Lower `priority` wins among matching rules; tiers
   mirror the game's key lookup (festival 10, `season_day` 20, `day_hearts` 30, `day` 40,
   `rain` 50, `season_weekday_hearts` 60, `season_weekday` 70, `weekday_hearts` 80,
   `weekday` 90, `season` 100, spring fallbacks 110/120, `default` 130). Conditions are
   AND across fields, OR within a list; `rain` matches storms. Day 1 of every season is
   Monday. *Alternative:* store raw game keys and re-implement the game's string lookup.
   *Why:* explicit conditions are testable, readable in the UI ("matched rule: rain"),
   and game-agnostic. `where_is_with()` adds hearts and year to the spec's signature.

10. **SQLite pack layout** defined once in `oa_core::pack` (DDL + `compile()`), used by
    the pipeline. Contentless FTS5 table (`unicode61 remove_diacritics 2`) over
    name/aliases/summary plus a contentless trigram FTS5 table over names+aliases for
    typo candidates; JSON columns for ext/data/conditions/entries; `PRAGMA user_version`
    = schema version; `VACUUM` after build (pack is 0.5 MB).

11. **Referential integrity is enforced at build time.** Facts pointing at unknown ids
    are rejected individually ("dangling") instead of failing the whole build, so one
    bad wiki row doesn't block a pack. `compile()` re-checks integrity.

## Search

12. **Tiered search:** exact name/id > name prefix > FTS5 bm25 (weights name 10,
    aliases 6, summary 1; last token is a prefix; every token quoted so user input can't
    inject FTS syntax) > typo fallback (trigram OR candidates, max 64, reranked by
    Damerau-Levenshtein, 1-3 edits by query length). Ties: tier, score, then kind
    (npc > item > location > recipe > quest), so "pierre" ranks the NPC above the shop.
    The fallback runs only when there are fewer hits than the limit and no exact hit.
    *Alternative:* fuzzy-match every name in memory. *Why:* keeps memory flat and cost
    independent of pack size.

13. **Read-only open with a small page cache** (`SQLITE_OPEN_READ_ONLY | NO_MUTEX`,
    `query_only`, `cache_size=-256` (256 KiB), mmap off, `prepare_cached`). Nothing is
    loaded into RAM up front. *Alternative:* `immutable=1` URI. *Why:* stays safe if the
    pipeline rewrites the file while the overlay runs.

## Pipeline and review

14. **Nothing is auto-approved.** `build` writes `staging/<game>/pack.json` and a review
    report (added / changed with field diffs / removed / rejected with reasons /
    duplicates / skipped). Only `approve --reviewer NAME` promotes it (and logs to
    `approvals.jsonl`); `compile` refuses `unreviewed` packs without `--allow-unreviewed`.
    The repo's `data/stardew/pack.json` is the unreviewed staging output, compiled with
    `--allow-unreviewed` so the overlay has data; the CLI and overlay show an
    "unreviewed" warning.

15. **Merge order:** wiki facts first, then seeds (`locations`, `items*`, `npcs*`, rest
    alphabetical); first definition of an id wins; duplicates are reported.
    `retrieved_at`-only changes don't count as "changed".
    *Known trade-off:* a wiki NPC replaces the richer seed NPC wholesale (summary and
    aliases lost). Filling missing optional fields from later duplicates is a next step.

16. **Polite wiki client:** generic User-Agent without personal data, ~1 request/second
    via an injectable clock, batches of 50 titles per API call, on-disk cache with
    `retrieved_at`, `--refresh` to bypass. Schemas are read from `schema/` at runtime
    with an embedded fallback copy.

17. **Slug rule:** lower-case, apostrophes/periods dropped, other non-alphanumerics -> `_`;
    non-ASCII letters are transliterated where obvious (`Piña Colada` -> `item:pina_colada`).

## Overlay

18. **glow backend, not wgpu.** Measured under Xvfb + Mesa (software rendering): glow
    RSS 109-111 MB vs wgpu-Vulkan 135-141 MB vs wgpu-GL 120-122 MB; first frame 52-59 ms
    vs 76-80 ms; binary 9.4 MB vs 13.4 MB; 12 vs 24 threads. glow wins every measure.

19. **Hidden = asleep.** `ControlFlow::Wait`, no repaint requests while hidden; a helper
    thread blocks in the kernel (`x11rb` wait on Linux, `global-hotkey` receiver on
    Windows) and on the hotkey calls the window's show directly via a weak handle plus
    `request_repaint`. *Why:* eframe 0.38 delays redraws of a hidden window by ~100 ms;
    showing directly brings hotkey-to-frame to ~2 ms. A strong handle hung on exit.

20. **Animations off and a smaller egui footprint:** no cursor blink, fades or scroll
    animation (scroll animation alone caused ~550 extra repaints during a search
    session); font atlas capped at 2048 px; no clipboard (trade-off: no paste into the
    search box), no accesskit, no persistence.

21a. **v0.2: fold instead of hide** (owner request). The window always stays on
    screen: folded = a compact always-on-top bar, unfolded = the full panel; the
    hotkey, a chevron button, a click on the folded bar and Esc (from the list)
    toggle it. This supersedes 19 and the hiding half of 22: no direct
    `set_visible` path is needed because a mapped window is never throttled.
    Windows-only: on fold, focus goes back to the previously active window
    (`windows-sys` 0.52, already linked by winit, so no new crate).

21b. **v0.2: redesigned look** ("village notice board", via the impeccable skill,
    Operate mode): cork-brown bar, cream index-card panel, blue ruled rows, red
    pushpin on the selected row, season-coloured Where-now controls. Light, not
    dark, because the overlay sits over a bright, colourful game. Atkinson
    Hyperlegible Regular + Bold (OFL, 110 KB, `crates/overlay/assets/fonts/`)
    replaces egui's thin default face, which had no bold; egui's defaults stay as
    fallback. A unit test checks every text/background pair is >= 4.5:1.

21c. **v0.3: several games.** The overlay lists every `data/<game>/*.pack.sqlite`
    (exe dir first, then the current dir) and shows "Choose a game" when there is
    more than one; the last choice is deliberately not remembered (owner's call).
    Switching starts a fresh search. "Where now?" shows only for packs with
    schedules (`schedule_rule_count` meta). CJK aliases are searchable but hidden
    on cards (no CJK font bundled).

21d. **Village in the Shade data comes from KrisCris's open-source guide**, not a
    wiki: no MediaWiki wiki exists for the game, and the other fan sites have no
    open licence. `oa-pipeline import-vits` reads the repo's generated JSON at a
    pinned commit (curation CC BY-NC-SA 4.0; game data owned by Nippon Ichi), so
    the pack is personal-use only, git-ignored, and every fact links its page.
    Gifts map to Likes/Dislikes (the game has two levels).

21e. **Pictures (v0.3).** Packs carry small PNGs (longest side 64 px) in an
    `images` table keyed by entity id; `image_count` meta tells the overlay to
    leave a 32 px icon column. Stardew: each npc/item page's main picture from
    the wiki (`prop=pageimages`), given to the entity named like the page.
    Village in the Shade: the guide's item icons; recipes reuse their dish's
    icon. Pictures are game art (ConcernedApe, Nippon Ichi): packs with them are
    for personal use, and `data/*/images/` is git-ignored.

21f. **Stardew re-fetch from the live wiki (December 2026).** Wiki facts replace
    the AI-written ones where the wiki has them; the AI seed data still fills what
    no parser reads yet (schedules are prose that needs the LLM step; shops and
    festivals have no extractor). A villager's wiki gift list is taken as
    complete: other sources' gifts for that villager are dropped. Parser fixes
    for the current wiki: `{{Season|Fall|13}}` dates, `{{NPC|..}}` family lists,
    `{{{1|Infobox cooking}}}` pages, categories from the lead sentence, and gift
    tables (image cell, then name cell; the "All universal" row names no gifts).

21. **Starts visible by default** (`--start-hidden` to start asleep) so a first-time user
    sees the window and learns the hotkey.

21g. **A resident process, so the folded overlay costs ~6 MB** (owner request:
    lower RAM). The GL driver stays mapped while a context exists, so the UI runs
    in a second process that exits after 10 s folded. The folded bar must stay on
    screen, so the resident shows a picture of it that the UI took. Rejected:
    drawing the bar natively (a second copy of the design to keep in sync),
    dropping only the GL context (eframe can't, and the driver stays mapped), and
    unloading at once on fold (a quick toggle would wait for the UI to start).
    See docs/overlay.md.

22. **Esc goes back one card, and hides from the result list.** Confirmed with the owner
    together with the card flow (set season/day/time/weather on an NPC card; item cards
    show shops, gift tastes and recipes with sources).

## Testing and CI

23. **Real-pack tests are mandatory.** Golden `where_is` (24 cases) and real-pack search
    tests fail if the committed pack is missing (`OA_ALLOW_MISSING_PACK=1` to skip while
    rebuilding data).

24. **Golden cases are consistent with the data but not independently verified.** They
    were written with the schedule data and cite the wiki section they reflect; with the
    wiki unreachable they test the engine and the data's internal consistency, not the
    wiki's truth. Replace them from the live wiki together with the pack.

25. **CI (GitHub Actions)** runs fmt, clippy, tests, pack validation, a short criterion
    run and a release build on `ubuntu-latest` and `windows-latest`. Written but not run
    (no GitHub access from this environment, and nothing was pushed).
