# overlay-anything

A lightweight desktop overlay, written entirely in Rust, for looking up game
knowledge while you play: items, NPCs, locations, gift tastes, shops and
"where is this NPC right now?". The engine knows no game: each game is a
data pack, and the overlay picks one at startup. The repo ships a
**Stardew Valley** pack; [Add a game](#add-a-game) shows how to make more.

![Searching with a typo, opening an item and a villager card, checking where she is, then folding the overlay to its bar](docs/media/demo.gif)

* It always stays on screen. Press **Ctrl+Shift+Space** (or the chevron button)
  to fold it to a small always-on-top bar or unfold the full panel. Idle, it
  does no rendering and no polling, ~0% CPU.
* Folded for 10 seconds, it unloads its UI and keeps only the bar and the hotkey:
  ~6 MB of RAM instead of ~118 MB (measured on Linux). Unfolding brings back the
  same card or search.
* Type to search (typo-tolerant: `parsnp` finds Parsnip). Enter opens a card.
* Item cards show where to buy it, who loves it, what it is made from, each
  with its wiki source. NPC cards have a **Where now?** panel: set the in-game
  season, day, time and weather and it shows the location plus the schedule
  rule that matched.
* It never reads or hooks the game process (no anti-cheat risk). Use the game
  in windowed or borderless mode so the overlay can sit on top.

> **Data status:** the Stardew pack shipped in `data/stardew/` was written by an
> AI model (Claude) from its own knowledge, because the wiki could not be reached
> from the build environment. Every fact is marked `llm_extracted` and the pack is
> `unreviewed`. Run the pipeline against the live wiki (see
> [How to run it](#how-to-run-it)) and review the report before trusting it.

## Add a game

A game is a folder of JSON files (`data/<game>/scope.json` plus
`data/<game>/seed/*.json`) that `oa-pipeline` validates, puts in a review
report, and compiles into `<game>.pack.sqlite`. No Rust code is needed.

**With an AI agent (easiest).** Open the repo in Claude Code (or any agent
that reads `AGENTS.md`) and say:

> add My Game from https://my-game.example.org/wiki

The bundled skill (`.claude/skills/add-game/`) has the agent check the
source's licence, write the seed files, build until every fact validates, and
hand you the review report. You approve it yourself:

```sh
cargo run --release -p oa-pipeline -- approve --game my_game --reviewer "your name"
cargo run --release -p oa-pipeline -- compile --input data/my_game/pack.json --out data/my_game/my_game.pack.sqlite
```

Then copy the `.pack.sqlite` into `data/my_game/` next to
`overlay-anything.exe`.

**By hand.** The format (entities, relations, ids, pictures, the game's
colour) and every command are in [docs/adding-a-game.md](docs/adding-a-game.md).

## Architecture

```mermaid
flowchart LR
  subgraph pipeline["pipeline crate (offline tool)"]
    W[MediaWiki API<br/>stardewvalleywiki.com] -->|1 req/s, cached| C[(cache/wiki)]
    C --> P[deterministic parsers<br/>infobox, gifts, schedules]
    C -.->|messy prose only| L[LlmExtractor trait<br/>disabled / mock]
    S[seed files<br/>data/stardew/seed] --> M
    P --> V{JSON Schema<br/>per-fact validation}
    L --> V
    V -->|accepted| M[merge + dedupe]
    V -->|rejected + logged| R
    M --> R[review report<br/>added / changed / rejected]
    M --> ST[staging pack.json]
    ST -->|human: oa-pipeline approve| A[data/stardew/pack.json]
    A -->|oa-pipeline compile| DB[(stardew.pack.sqlite<br/>FTS5 + trigram)]
  end
  subgraph core["core crate (no UI, no network)"]
    Q[Pack::open read-only<br/>search / get / relations / where_is]
  end
  DB --> Q
  Q --> CLI[cli crate: oa]
  Q --> OV[overlay crate: egui/eframe<br/>glow, always-on-top, hotkey]
  SCH[[schema/*.schema.json<br/>source of truth]] -.->|tests keep in sync| core
  SCH -.-> V
```

| crate | dir | what |
|---|---|---|
| `oa-core` | `crates/core` | Schema types (serde), pack format, search (SQLite FTS5 + trigram typo fallback), `where_is()`. |
| `oa-cli` | `crates/cli` | `oa` command-line front end. |
| `oa-overlay` | `crates/overlay` | `overlay-anything` native window (egui/eframe, glow backend). |
| `oa-pipeline` | `crates/pipeline` | `oa-pipeline`: wiki ingestion -> validated JSON -> review report -> SQLite pack. |

(The packages are prefixed `oa-` because a crate named `core` would shadow
Rust's built-in `core`; the directories keep the names from the spec.)

### Data model

* **Entities** (`npc`, `item`, `location`, `recipe`, `quest`) with a per-game
  typed `ext` object (Stardew: birthday, sell price, seasons, shop hours...).
* **Relations** (`sold_at`, `found_in`, `gift_loves`/`likes`/`dislikes`/`hates`,
  `crafted_from`, `produces`, `dropped_by`, `lives_at`, `runs`) with typed `data`.
* **Schedules** are structured rules, not text: each rule has a priority (the
  game's schedule-key order), conditions (season, day_of_month, weekday,
  weather, heart_level, festival, year) and timed entries (time, location,
  optional x/y, note). `where_is(npc, season, day, time, weather)` returns the
  location and the rule that matched.
* Every fact carries `source_url`, `source_type` (`game_data` | `wiki_api` |
  `llm_extracted`), `retrieved_at` and `confidence`.
* JSON Schema (`schema/base.schema.json`, `schema/stardew.schema.json`) is the
  source of truth; tests check the Rust types round-trip it and that the enum
  value sets match. See [docs/seed-format.md](docs/seed-format.md).

More detail: [docs/pipeline.md](docs/pipeline.md), [docs/overlay.md](docs/overlay.md).

## How to run it

You need Rust stable (https://rustup.rs). All commands run from the repo root.

### 1. Build the pack

The repo already contains a compiled pack (`data/stardew/stardew.pack.sqlite`,
Claude-authored and unreviewed). To build a real one from the wiki on your PC
(Windows PowerShell shown; on Linux/macOS drop `.exe` and use `/`):

```powershell
cargo build --release -p oa-pipeline

# Smoke test first: fetches one villager (Abigail) and one item (Parsnip),
# then parses them WITHOUT the seed files, so you see only what the parsers got.
.\target\release\oa-pipeline.exe fetch --game stardew --smoke
.\target\release\oa-pipeline.exe build --game stardew --smoke --wiki-only
#   Each page prints a line like:
#   [parse] Abigail (npc): 1 entities, 24 relations, 3 schedule rules
#   [parse]   warning: Parsnip: no item infobox found (looked for {{Infobox}}; templates on page: ...)
#   "unknown entity item:..." rejections are expected in --wiki-only mode
#   (gift targets are defined by item pages that the smoke scope doesn't fetch).

# Full run: ~130 pages at 1 request/second (batched where the API allows),
# cached in cache\wiki so re-runs make no requests (add --refresh to re-fetch).
.\target\release\oa-pipeline.exe fetch --game stardew
.\target\release\oa-pipeline.exe build --game stardew

# Read staging\stardew\review-report.md (added / changed / rejected / skipped).
# Wiki facts win over the Claude-authored seed facts for the same id.
# When you're happy with it:
.\target\release\oa-pipeline.exe approve --game stardew --reviewer "your name"
.\target\release\oa-pipeline.exe compile --input data\stardew\pack.json --out data\stardew\stardew.pack.sqlite
```

`compile` refuses an unreviewed pack unless you pass `--allow-unreviewed`.
No LLM is used unless one is wired in behind the `LlmExtractor` trait; schedule
prose the deterministic parser can't read is listed under "skipped (no LLM)".

### 2. Use the CLI

```powershell
cargo build --release -p oa-cli
.\target\release\oa.exe search parsnp
.\target\release\oa.exe get Abigail
.\target\release\oa.exe rel Amethyst
.\target\release\oa.exe where Abigail spring 4 2:30pm --weather rain
.\target\release\oa.exe rules Abigail
.\target\release\oa.exe info
```

Add `--json` for machine-readable output, `--pack PATH` (or `$env:OA_PACK`) for
another pack.

### 3. Build and launch the overlay on Windows

```powershell
cargo build --release -p oa-overlay
.\target\release\overlay-anything.exe --pack data\stardew\stardew.pack.sqlite
```

* It starts unfolded in the top-right corner; `--start-folded` starts it as the bar.
* **Ctrl+Shift+Space** folds/unfolds it from anywhere (so does the chevron button
  in the bar, or a click on the folded bar); **Esc** goes back one card, or folds
  it from the result list. Nothing hides it completely. Drag the bar to move it.
* `--unload-after SECS` changes when a folded overlay frees its memory (default
  10); `--keep-loaded` never does, so unfolding is always instant.
* Run Stardew Valley in **Windowed** or **Windowed Borderless** mode;
  exclusive fullscreen draws over every other window.
* To ship it, copy `overlay-anything.exe` and `data\stardew\stardew.pack.sqlite`
  into one folder (the overlay also looks for the pack next to the exe).
* **Several games:** every `data\<game>\*.pack.sqlite` next to the exe (or in the
  current folder) is a game. With more than one, the overlay opens on a
  "Choose a game" list; click the game name in the bar to switch. `--pack` or
  `OA_PACK` still opens exactly one pack.
* **Village in the Shade** (personal use only): `oa-pipeline import-vits --repo
  <checkout of github.com/KrisCris/village-in-the-shade-guide>` then `compile` it
  into `data\village_in_the_shade\`. See `crates/pipeline/src/vits.rs` for the
  pinned commit and the licence. The generated pack is git-ignored.

Cross-compiling the Windows exe from Linux also works:
`rustup target add x86_64-pc-windows-gnu`, install `mingw-w64`, then
`cargo build --release --target x86_64-pc-windows-gnu -p oa-overlay`.

### Tests

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench -p oa-core --bench search
```

## Licences: code vs data

* **Code** (everything outside `data/`): **MIT**, see [LICENSE](LICENSE).
* **Data**: each game's folder carries its source's licence.
  `data/stardew/` is **CC BY-NC-SA 3.0**, see [data/LICENSE-DATA](data/LICENSE-DATA).
  The facts describe, and are meant to be derived from, the Stardew Valley Wiki,
  whose text is CC BY-NC-SA. Keeping the data in its own folder with its own
  licence lets the engine stay MIT while the pack keeps the wiki's share-alike,
  non-commercial terms and attribution. Each fact links to its wiki page.
* No game assets (images, sprites, extracted game files) are included.
  Stardew Valley is a trademark of ConcernedApe LLC; this project is not
  affiliated with ConcernedApe or the wiki.
