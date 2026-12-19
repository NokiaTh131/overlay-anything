---
name: add-game
description: Add a new game to overlay-anything by turning a wiki, guide or other source into seed files, building and compiling its pack. Use when the user asks to add, import or support a game, or to update a game's data.
---

# Add a game to overlay-anything

The format and commands are in `docs/adding-a-game.md`. Read it first; this
file is the procedure.

## Ask before you start

1. **Which game and which source?** A URL, a local folder, or files. If the
   user gives only a game name, suggest a source (its main wiki) and confirm.
2. **The source's licence.** Look it up on the source itself (footer,
   "Copyright", "About" page) and tell the user what it allows. Stop if it
   forbids reuse. Record it in `scope.json` `data_license` and `attribution`.
3. **How much?** Default to what helps mid-game: people (who they are, where
   they live, gift tastes), items (what they do, price, where to get them),
   places, recipes. Skip lore, patch notes and achievements unless asked.

## Do

1. Create `data/<game>/scope.json` (`pack` block, `accent` from the game's
   logo; a shade white text reads on).
2. Read the source and write `data/<game>/seed/*.json`. Split by kind
   (`npcs.json`, `items.json`, `locations.json`, ...). Every fact carries its
   page (`page` or `source_url`). Use `source_type: "llm_extracted"` for what
   you wrote from reading pages; set a lower `confidence` where you inferred.
   Write facts in your own words; don't paste long text.
   - Fetch politely: one request at a time, cache what you download under
     `cache/` (git-ignored), and prefer the wiki's API or raw pages over HTML.
   - Ids: `<kind>:<slug>` as the doc says; reuse the exact id when a relation
     points at an entity.
3. Pictures only if the user wants them: PNGs in `data/<game>/images/`
   (git-ignored; never commit game art).
4. Build until clean:
   `cargo run --release -p oa-pipeline -- build --game <game>`.
   Fix every rejected fact the summary lists; rebuild.
5. Show the user `staging/<game>/review-report.md` (counts, what was rejected
   and why, low-confidence facts). **Do not run `approve` yourself**: approval
   is the user's review, signed with their name. Tell them the command.
6. For a quick try before approval:
   `oa-pipeline compile --input staging/<game>/pack.json --out data/<game>/<game>.pack.sqlite --allow-unreviewed`,
   then copy that file to `data/<game>/` next to `overlay-anything.exe`.

## Don't

- Don't invent facts the source doesn't state. Leave them out.
- Don't change Rust code or the schema to fit a game; use `ext` for
  game-specific facts. If something truly can't be expressed, tell the user.
- Don't commit packs whose licence doesn't allow redistribution; add the
  folder to `.gitignore` instead (as `data/village_in_the_shade/` is).
