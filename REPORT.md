# overlay-anything v0.1: build report

Date: 2026-12-19. Built end to end in an isolated cloud workspace (Linux x86_64,
4 cores, Rust 1.97 stable). Nothing was pushed or published.

## Read this first

* **The Stardew data is Claude-authored and unreviewed.** The build environment
  could not reach `stardewvalleywiki.com` (not on its network allow-list), so the
  pipeline's live wiki path has never run against real pages. The shipped pack was
  compiled from seed files an AI model wrote from its own knowledge: every fact is
  `source_type: llm_extracted` with a per-fact confidence, and the pack is
  `review_status: unreviewed`. **Replace it with a pipeline run on your PC** (see
  [How to run it](#how-to-run-it)); wiki facts override seed facts with the same id.
* **The RAM targets are not met as measured here** (software OpenGL under Xvfb).
  Everything else meets its target. Details and what is using the memory are below.
* The overlay was **built for Windows but never run on Windows.**

## What was built

| Part | State |
|---|---|
| Workspace + schema | Cargo workspace (`crates/core`, `cli`, `overlay`, `pipeline`), JSON Schema 2020-12 (`schema/base.schema.json` + `schema/stardew.schema.json`), matching Rust types, SQLite pack format, README with a Mermaid architecture diagram. |
| `oa-pipeline` | MediaWiki API client (generic User-Agent, ~1 req/s, batches of 50, disk cache, `--refresh`), deterministic wikitext parsers (villager infobox, gift lists, item infobox, structured schedule tables), `LlmExtractor` trait (disabled + mock), seed expansion, per-fact JSON Schema validation, merge/dedupe, review report (added / changed / removed / rejected / duplicates / skipped), `approve`, `compile`, `validate`, plus a `--smoke` mode and per-page `[parse]` diagnostics for the first live run. |
| `oa-core` | Read-only pack, tiered search (exact > prefix > FTS5 bm25 > trigram + Damerau-Levenshtein typo fallback), `get`, `resolve`, `relations` (both directions), `where_is` / `where_is_with` (hearts, year), `schedule_rules`. |
| `oa` CLI | `search`, `get`, `rel`, `where`, `rules`, `info`, `bench-startup`, `--json`. |
| `overlay-anything` | egui/eframe (glow), transparent, borderless, always-on-top, top-right; Ctrl+Shift+Space global hotkey; search box + result list + detail cards (generic ext fields, relations grouped by label, provenance footer, "unreviewed data" note); NPC "Where now?" panel. Hidden = no rendering, helper thread blocked in the kernel. Builds for Linux and Windows (x86_64-pc-windows-gnu). |
| Data | 336 entities, 608 relations, 181 schedule rules, 8 festivals; `data/stardew/pack.json` + `stardew.pack.sqlite` (0.5 MB), review report in `data/stardew/review/`. |
| CI | `.github/workflows/ci.yml`: fmt, clippy, tests, pack validation, short benchmarks, release build on Ubuntu and Windows. **Written, not run** (no GitHub access here). |

### The card flow (confirmed with you)

Ctrl+Shift+Space shows the overlay. Type to search; Enter or click opens a card.
An **item card** shows where it's sold (with price), where it's found, who loves /
likes / dislikes / hates it, and recipes it's used in or made by, each with its
source. An **NPC card** has a "Where now?" panel: set season, day, time, weather
(and optionally hearts) and it shows the location, the time span and the schedule
rule that matched (e.g. `rain`, `fall_15`, `Egg Festival`). **Esc** goes back one
card and hides the overlay from the result list; the hotkey hides it from anywhere.
Hidden, it sleeps. The overlay never reads the game; you set the in-game date yourself.

## Test results

All run in this workspace on the final code:

| Check | Result |
|---|---|
| `cargo fmt --all --check` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass (also clean for the wgpu feature and the Windows target) |
| `cargo test --workspace` | **112 passed, 0 failed**, 1 ignored (a helper that writes a synthetic pack for the measurement script) |
| `oa-pipeline validate data/stardew/pack.json` | valid (336 entities, 608 relations, 181 rules, 8 festivals) |
| `cargo bench -p oa-core --bench search` | runs; numbers below |
| Windows cross-build (`x86_64-pc-windows-gnu`, release) | `overlay-anything.exe` 7.6 MB, `oa.exe` 2.5 MB, `oa-pipeline.exe` 10.8 MB |

Required tests and where they live:

* **Schema:** whole-pack validation + per-fact validation of every seed fact; Rust types
  round-trip the JSON (value equality); every schema enum equals the Rust enum set;
  Rust-serialised samples of every variant validate (`crates/pipeline/tests/schema_types.rs`, `build.rs`).
* **Golden `where_is()`:** 24 cases (normal days, rain, storm, a date override that beats
  rain, a heart condition below and at the threshold, three festivals, before the first
  entry, after midnight), each citing its wiki section (`data/stardew/golden/where_is.json`,
  `crates/core/tests/golden_where_is.rs`). They are consistent with the data but were
  written without wiki access, so they check the engine and the data's internal
  consistency, not the wiki's truth.
* **Search:** exact name, typo (`parsnp` -> Parsnip, `abigial` -> Abigail), partial
  (`blue jazz` / `blue ja` -> Blue Jazz), NPC vs item/location ranking (`pierre` -> NPC
  Pierre first), FTS syntax in input, empty query; on a synthetic pack and on the real pack.
* **Pipeline LLM:** mocked LLM returning malformed JSON and schema-invalid JSON are both
  rejected and logged; valid output accepted with confidence capped at 0.6.
* Wiki client cache hits/misses and rate limiting with a fake transport; parser fixtures;
  seed expansion; full build over the real seed files with zero rejections.

## Performance

Measured on the real pack (`data/stardew/stardew.pack.sqlite`, 336 entities).
Overlay numbers are under Xvfb with Mesa llvmpipe (CPU software rendering), which is
all this environment has; `scripts/measure_overlay.sh` reproduces them.

| Target | Goal | Measured | Met? |
|---|---|---|---|
| RAM, hidden | < 30 MB | **111.5 MB RSS** (PSS 88.7 MB; app's own anonymous memory 35.7 MB, file-backed 74 MB) | **No** (see below) |
| RAM, visible + searching | < 60 MB | **111.5 MB RSS** after 30 searches (109.2 MB idle; anonymous 35.7 MB) | **No** (see below) |
| CPU, hidden | ~0% | 0 CPU ticks over 10 s hidden (hotkey run); 1 tick (0.1%) in the 10 s right after hiding in the scripted run | Yes |
| Search latency p95 | < 5 ms | 0.23 ms worst case (full-text); exact 0.09, prefix 0.18, typo 0.15, miss 0.10; `where_is` 0.07 ms (N=2000, release) | Yes |
| Cold start to ready | < 300 ms | Overlay: first painted frame 52-59 ms (90 ms on the very first run with cold caches). CLI: pack open + first query 0.6 ms after `main()` | Yes |
| Release binary | < 15 MB | Overlay 9.4 MB (Linux), 7.6 MB (Windows exe); CLI 2.7 MB; pipeline 12.2 MB | Yes |

Criterion means (real pack): exact 70 µs, prefix 212 µs, full-text 232 µs, typo
164 µs, `where_is` 49 µs, `open_pack` 197 µs (run alongside a parallel build, so
slightly high). Showing a hidden overlay takes ~2 ms from hotkey to frame.

**Backend comparison** (Xvfb, RSS visible -> after searches -> hidden; first frame):

| Backend | RSS | First frame | Binary | Threads |
|---|---|---|---|---|
| **glow (chosen)** | 109 -> 111 -> 111 MB | 52-59 ms | 9.4 MB | 12 |
| wgpu (Vulkan/lavapipe) | 135 -> 141 -> 141 MB | 76-80 ms | 13.4 MB | 24 |
| wgpu (forced GL) | 120 -> 122 -> 122 MB | 71-80 ms | 13.4 MB | 12 |

**What uses the RAM.** About 74 MB of the RSS is file-backed: Mesa's software
rasteriser and the LLVM library it JIT-compiles shaders with, plus the X11 and
system libraries. The app's own heap (egui, font atlas, SQLite, framebuffers kept
in system RAM by llvmpipe) is about 34-36 MB. A real GPU driver on Windows maps
different (often still large) driver DLLs and keeps framebuffers in VRAM, so the
Windows number will differ in either direction; it has not been measured.

**What was tried:** glow instead of wgpu (-25 to -30 MB); animations off (cursor
blink, fades, scroll animation, which alone caused ~550 extra repaints); font atlas
capped at 2048 px; clipboard, accessibility, persistence and system fonts off;
SQLite page cache capped at 256 KiB with mmap off; no repaint while hidden. The
hidden number equals the visible one because the GL context and its driver stay
loaded while the window is hidden.

## Scope coverage

| Scope item | Coverage | Gaps |
|---|---|---|
| 12 marriage candidates + Pierre, Robin, Gus, Linus, Willy | 17/17 NPC entities (birthday, home, address, family, occupation) | none structural |
| Gift tastes | Loves fairly complete for all 17 (incl. universal loves, Haley/Penny exceptions); hates fairly complete for the 12 candidates + Pierre | Likes partial for everyone; dislikes only Emily and Haley; Gus and Robin one hate each; Linus and Willy no hates; Gus, Linus, Willy, Shane, Pierre no likes; category tastes ("all fish", "all eggs") not representable as single-item relations; neutrals skipped |
| ~100 common items | 283 items: 28 crops, 35 forage, 43 fish, 8 gems + 6 minerals, 36 seeds/saplings, plus shop goods, resources, fertilizer and gift-only items (50 cooking, 12 artisan...) | 1.6-only crops (Carrot, Broccoli...), animal products and artisan goods only as gift targets; Rhubarb, Starfruit, Beet, Strawberry have no seed/shop relation (their shops are out of scope) |
| Shops | Pierre's 48 items, Carpenter's 3, Saloon 7, Fish Shop 15 (prices, seasons, conditions); hours on location cards | Linus has no shop (correct); Gus's rotating menu, Oasis, Joja, Blacksmith, Marnie, festival shops left out |
| Schedules | 181 rules for all 17 NPCs, each with a catch-all `default`, rain rules, festival rules for 8 festivals, some date and heart variants | Marriage/spouse schedules, Ginger Island, 1.6 passive festivals (Night Market, Desert Festival, Trout Derby, SquidFest), year-2+ variants, `rain2`, Community Center/Joja changes, x/y coordinates and walking times |
| Recipes | 3 (Salad, Bread, Spaghetti) with ingredients | Few recipes; quests: schema only, no data |
| LLM extraction | Trait + mock + rejection tests | No real LLM client (no API key here); schedule prose the parser can't read is listed as "skipped (no LLM)" |

## Known schedule inaccuracies

All schedules were reconstructed from model knowledge; 67 of 181 rules have
confidence below 0.5. Concretely:

* Fairly solid (0.5-0.6): shopkeepers at their counters (Pierre, Robin, Gus, Willy),
  Willy fishing on Saturdays, Maru at the clinic Tue/Thu, Harvey's clinic hours,
  Shane at Joja on weekdays and the saloon in the evening, Emily's evening saloon
  shift, Sam/Sebastian/Abigail in the saloon on Fridays, Haley at the beach in
  summer and home on rainy days, festival locations and times.
* Abigail's `fall_15` clinic checkup is a placeholder; the real checkup calendar
  (one date per villager) was not recalled.
* Elliott's `Sat_6` heart variant was invented to exercise the heart logic; the real
  heart-keyed rules are unknown for every NPC.
* Penny's teaching weekdays (Tue/Wed/Fri), Sam's Joja days (Mon/Wed), Elliott's
  Wednesday at the library, Alex's summer beach rule and Sebastian's evening at the
  lake are guesses.
* Robin's Tuesday aerobics and Pierre's Wednesday whereabouts are coarse
  (`location:pelican_town` with a note).
* Linus's whole schedule, including rain, is guessed; he attends only Spirit's Eve
  and the Feast of the Winter Star in this data.
* Most rain rules are guessed.
* After a daytime festival everyone is sent home at its end time; on evening-festival
  days the daytime part copies the NPC's default rule, not the weekday rule.
* No in-game x/y coordinates; times are when the NPC starts heading somewhere, not
  arrival times.

## Parsers only tested on synthetic fixtures

None of these has seen real wikitext; the template and parameter names are from
memory (`crates/pipeline/tests/fixtures/`):

* the wikitext template parser itself (nested templates, links, named/positional params);
* villager infobox (`{{Infobox villager}}`: birthday, address, family, marriage);
* villager gift lists (Love / Like / Dislike / Hate sections);
* item infobox (season, sell price, growth time, category);
* structured schedule tables (anything unstructured goes to the LLM path);
* the MediaWiki API response handling (`formatversion=2` batches, redirects,
  `continue`) and the real `ureq` transport;
* shop and festival pages are fetched but have no extractor yet.

## How to run it

Full commands are in [README.md](README.md#how-to-run-it). Short version on Windows
(PowerShell, repo root, Rust stable installed):

```powershell
# 1. Pack from the live wiki: smoke test, then full run, review, approve, compile
cargo build --release -p oa-pipeline
.\target\release\oa-pipeline.exe fetch --game stardew --smoke
.\target\release\oa-pipeline.exe build --game stardew --smoke --wiki-only   # check the [parse] lines
.\target\release\oa-pipeline.exe fetch --game stardew
.\target\release\oa-pipeline.exe build --game stardew                       # read staging\stardew\review-report.md
.\target\release\oa-pipeline.exe approve --game stardew --reviewer "your name"
.\target\release\oa-pipeline.exe compile --input data\stardew\pack.json --out data\stardew\stardew.pack.sqlite

# 2. CLI
cargo build --release -p oa-cli
.\target\release\oa.exe search parsnp
.\target\release\oa.exe where Abigail spring 4 2:30pm --weather rain

# 3. Overlay
cargo build --release -p oa-overlay
.\target\release\overlay-anything.exe --pack data\stardew\stardew.pack.sqlite
#   Ctrl+Shift+Space shows/hides; Esc goes back or hides. Run the game windowed or borderless.
```

If the smoke run prints `no villager infobox found ... templates on page: ...` or
`no item infobox found`, the template name differs from what the parser expects;
the message lists the templates it did see, which is what needs fixing in
`crates/pipeline/src/parse.rs`.

## Verified vs not verified

* **Verified here (Linux):** all tests; the overlay window, search, cards, hide/show
  via an injected Ctrl+Shift+Space (XTest), Esc behaviour, 0% CPU while hidden,
  memory and startup numbers; Windows binaries link and import only system DLLs.
* **Not verified:** anything on Windows at runtime (hotkey delivery, showing a hidden
  window, keyboard focus after the hotkey, transparency, staying on top of the game,
  RAM on a real GPU driver); keyboard focus under a real Linux window manager; Wayland
  (no global hotkey or window positioning there); macOS (not built); the live wiki
  path; CI on GitHub.

## Top 5 next steps

1. **Run the pipeline against the live wiki on your PC** (smoke first), fix parser
   mismatches, review the report, approve, and regenerate the golden cases from the
   real Schedule sections.
2. **Measure RAM on Windows with a real GPU.** If hidden RSS is still over 30 MB, split
   the process: a tiny resident hotkey process (a few MB) that starts the UI process on
   show (first frame is ~55 ms, inside the 300 ms budget) and ends it on hide, or drop
   the GL context while hidden.
3. **Verify the Windows overlay behaviour** over Stardew in borderless mode: hotkey,
   focus on show, always-on-top, transparency; then add a Windows run of
   `scripts/measure_overlay.sh` equivalents to CI.
4. **Add a real `LlmExtractor`** (behind the existing trait, opt-in with a key) for
   schedule prose, with the same schema validation and rejection logging.
5. **Data model polish:** fill missing optional fields from duplicate facts during
   merge, represent category gift tastes ("all fish"), add marriage schedules, 1.6
   passive festivals, x/y coordinates, and shop/festival page extractors.

## Where things are

* `README.md`: overview, architecture diagram, how to run, licence split.
* `DECISIONS.md`: every decision with alternatives and reasons.
* `docs/pipeline.md`, `docs/overlay.md`, `docs/seed-format.md`: per-part docs.
* `data/stardew/review/review-report.md`: the review report for the shipped pack.
* `scripts/measure_overlay.sh`: reproduces the overlay measurements.
