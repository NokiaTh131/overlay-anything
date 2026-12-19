# Seed / candidate file format

Files in `data/stardew/seed/*.json` (and the output of any extractor, deterministic
or LLM) are **candidates**. The pipeline expands them into full facts, validates every
fact against `schema/stardew.schema.json`, merges, diffs against the approved pack and
writes a review report. Nothing in a seed file is trusted until it passes validation
and a human approves the staging pack.

```json
{
  "defaults": {
    "source_type": "llm_extracted",          // game_data | wiki_api | llm_extracted
    "retrieved_at": "2026-12-19T00:00:00Z",
    "confidence": 0.7,
    "wiki_base": "https://stardewvalleywiki.com/"
  },
  "entities":  [ { ...Entity without provenance..., "page": "Abigail" } ],
  "relations": [ { ...Relation without provenance..., "page": "Abigail" } ],
  "schedules": [ { ...ScheduleRule without provenance..., "page": "Abigail" } ],
  "festivals": [ { ...Festival without provenance..., "page": "Egg_Festival" } ]
}
```

Expansion rules (implemented in `oa-pipeline`):

* `page` (wiki page title, spaces or underscores) becomes
  `source_url = wiki_base + page` (spaces -> `_`). It may carry an anchor, e.g.
  `"Abigail#Schedule"`. A fact may instead give `source_url` directly.
* `source_type`, `retrieved_at`, `confidence` come from `defaults` unless the fact
  sets them itself. Use a lower per-fact `confidence` for anything you are unsure of.
* The `page` key is removed after expansion. Everything else must match the schema.

## Id conventions

* `npc:<slug>`, `item:<slug>`, `location:<slug>`, `recipe:<slug>`, `festival:<slug>`.
* slug = in-game English name, lower-case, apostrophes and periods removed, every
  other run of non-alphanumerics replaced by `_`:
  `Pierre's General Store` -> `pierres_general_store`, `Blue Jazz` -> `blue_jazz`,
  `Parsnip Seeds` -> `parsnip_seeds`, `Cranberries` -> `cranberries`.
* Two seed files may define the same entity id (e.g. an item referenced by a gift
  list and by a shop). The merge keeps the first definition by file order
  (`locations`, `items`, `npcs`, ... alphabetically after those) and reports the
  duplicate in the review report.
* Schedule rule ids: `npc:<slug>/<key>` where key is the game-style schedule key in
  lower case (`npc:abigail/spring_mon`, `npc:abigail/rain`, `npc:abigail/fall_15`).

## Times

`HHMM` 24h integers, as in the game files: 600 = 6:00am, 1330 = 1:30pm, 2400 =
midnight, 2530 = 1:30am.

## Schedule priority tiers (lower wins)

Mirrors the game's schedule-key lookup (Modding:Schedule_data):

| priority | key pattern | example |
|---|---|---|
| 10 | festival day (NPC at the festival) | Egg Festival |
| 20 | `<season>_<dayOfMonth>` | `fall_15` |
| 30 | `<dayOfMonth>_<hearts>` | `17_6` |
| 40 | `<dayOfMonth>` | `16` |
| 50 | `rain` (and `rain2`) | `rain` |
| 60 | `<season>_<dayOfWeek>_<hearts>` | `spring_Thu_6` |
| 70 | `<season>_<dayOfWeek>` | `spring_Mon` |
| 80 | `<dayOfWeek>_<hearts>` | `Sat_4` |
| 90 | `<dayOfWeek>` | `Tue` |
| 100 | `<season>` | `summer` |
| 110 | `spring_<dayOfWeek>` (fallback in other seasons) | |
| 120 | `spring` (fallback) | |
| 130 | `default` | |

Within a tier with heart conditions, a higher heart requirement gets the lower
priority number (e.g. `_8` = 59, `_6` = 60 in tier 60).
