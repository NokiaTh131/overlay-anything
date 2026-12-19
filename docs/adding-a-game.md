# Adding a game

A game is a folder under `data/<game>/`: a `scope.json` naming the game, and
`seed/*.json` files with its facts. `oa-pipeline` validates the facts, shows
you a review report, and compiles a `<game>.pack.sqlite` that the overlay
loads. No Rust code is needed for a new game.

The facts can come from anywhere you are allowed to use: a wiki, a guide, your
own notes. The usual route is to ask an AI agent to read the source and write
the seed files. This repo ships an agent skill for that
(`.claude/skills/add-game/`, also linked from `AGENTS.md`): tell your agent
"add <game> from <url>".

## 1. Check the licence first

Find the source's licence before you copy anything. Wikis on Fandom and many
game wikis are CC BY-SA; some are CC BY-NC-SA; some guides allow no reuse at
all. Put the licence and attribution in `scope.json` (below). Game pictures
are usually the publisher's copyright even when the wiki text is free: keep
them out of the repository (`data/*/images/` is git-ignored) and only use
them in packs on your own machine.

## 2. `data/<game>/scope.json`

```json
{
  "pack": {
    "game": "my_game",
    "game_name": "My Game",
    "pack_version": "0.1.0",
    "data_license": "CC-BY-SA-4.0",
    "attribution": "Contains data from the My Game Wiki (https://example.org/wiki), CC BY-SA 4.0.",
    "accent": "#8A2BE2"
  }
}
```

* `game`: lower-case id, `a-z 0-9 _`. Use the same name for the folder.
* `accent` (optional): the game's colour in the overlay (`#RRGGBB`), taken
  from its logo or box art. White text must read on it, so pick a mid or dark
  shade. Without it the overlay picks a fixed colour from the game id.

## 3. `data/<game>/seed/*.json`

Any number of files; split them however you like (`items.json`,
`npcs.json`, ...). Each file:

```json
{
  "defaults": {
    "source_type": "llm_extracted",
    "retrieved_at": "2026-12-19T00:00:00Z",
    "confidence": 0.7,
    "wiki_base": "https://example.org/wiki/"
  },
  "entities": [
    { "id": "item:iron_sword", "kind": "item", "name": "Iron Sword",
      "page": "Iron_Sword", "summary": "A basic sword.",
      "ext": { "sell_price": 50, "damage": "8-12" } },
    { "id": "npc:bob", "kind": "npc", "name": "Bob", "page": "Bob",
      "summary": "The blacksmith." },
    { "id": "location:forge", "kind": "location", "name": "The Forge", "page": "Forge" }
  ],
  "relations": [
    { "subject": "item:iron_sword", "predicate": "sold_at", "object": "location:forge",
      "page": "Iron_Sword", "data": { "price": 120 } }
  ]
}
```

**Entities**

* `kind`: `npc`, `item`, `location`, `recipe` or `quest`.
* `id`: `<kind>:<slug>`. The slug is the English name in lower case,
  apostrophes and periods removed, every other run of non-letters and
  non-digits turned into `_` (`Pierre's General Store` →
  `location:pierres_general_store`).
* `name` is required; `summary` (one sentence) and `aliases` (other names,
  searchable) are optional.
* `ext`: any facts as key → value. They show on the card as rows ("Sell
  price: 50"), with the key humanised. Keep values short: numbers, short text,
  or lists.

**Relations** link two entities with a `predicate`:

| predicate | reads as | example |
|---|---|---|
| `sold_at` | item is sold at place | sword → forge |
| `found_in` | item is found in place | ore → mine |
| `dropped_by` | item is dropped by npc | fang → wolf |
| `crafted_from` | recipe/item is made from item | stew → carrot |
| `produces` | recipe/place produces item | |
| `gift_loves` … `gift_hates` | npc loves/likes/neutral/dislikes/hates item | |
| `lives_at` | npc lives at place | Bob → forge |
| `runs` | npc runs place | Bob → forge |

`data` (optional) holds details shown beside the link (`"quantity": 2`,
`"price": 120`). Both ends of a relation must be entities that exist in
some seed file, or the relation is rejected.

**Provenance.** `page` becomes `source_url = wiki_base + page`; or give
`source_url` directly. `source_type` is `wiki_api` (read from the wiki),
`game_data` (from the game's files) or `llm_extracted` (written by an AI from
a source). Lower `confidence` on facts you are unsure of; the card shows it.

Daily NPC schedules and festivals use the schedule format in
[seed-format.md](seed-format.md); they are built around Stardew's calendar,
so most games skip them.

## 4. Pictures (optional, local only)

Put PNGs in `data/<game>/images/`, named after the entity id with `:`
replaced by `__` and `/` by `--`: `item:iron_sword` →
`item__iron_sword.png`. Square, 48–128 px works best. `compile` stores them
in the pack.

## 5. Build, review, compile

```sh
oa-pipeline build --game my_game
# read staging/my_game/review-report.md: every rejected fact says why
oa-pipeline approve --game my_game --reviewer "your name"
oa-pipeline compile --input data/my_game/pack.json --out data/my_game/my_game.pack.sqlite
```

(`cargo run --release -p oa-pipeline -- …` from a checkout.) A rejected fact
names the field that failed, for example `"subject" is a required property`.
Fix the seed file and build again.

To try a pack before reviewing it, compile the staging pack with
`--allow-unreviewed`; the overlay then shows a NOTE on every card.

## 6. Load it

Copy `data/my_game/my_game.pack.sqlite` into the `data/my_game/` folder next to
`overlay-anything.exe`. With more than one pack there, the overlay asks which
game to open, and the bar's game name switches between them.
