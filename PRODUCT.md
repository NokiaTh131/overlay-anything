# Product

<!-- impeccable:product-schema 1 -->

Facts marked *(inferred)* come from the owner's written brief and the repository, not from an interview round.

## Platform

Native desktop overlay (egui/eframe, glow renderer). Primary target: Windows x64. Not web; no browser, no web components.

## Users

A player of any PC game (cozy sims, RPGs, action, strategy) at their own PC, mid-session, with the game in windowed or borderless mode. They glance at the overlay for a few seconds to answer one question (who loves this gift, where is this NPC right now, where do I buy this) and go back to playing. *(inferred: single player, the owner)*

## Product Purpose

Look up game knowledge without alt-tabbing to a wiki, for whichever game is loaded: items, NPCs, locations, gift tastes, shops, recipes, and, where a pack has schedules, "where is this NPC right now". Success is an answer within a few seconds and a window that never gets in the way of the game.

## Positioning

Works offline from a local SQLite knowledge pack, never reads or hooks the game process (no anti-cheat risk), typo-tolerant search, and a structured schedule engine that names the rule it matched. Game-agnostic engine and look: one neutral design for every game, with each game's own accent colour. Packs so far: Stardew Valley, Village in the Shade.

## Operating Context

Sits always-on-top in the top-right corner over any game scene, bright or dark. Must stay on screen at all times: folded to a compact always-on-top bar while playing, unfolded to the full search and cards panel when looking something up. Toggled by Ctrl+Shift+Space from anywhere, or by a button. Keyboard-first (type, Up/Down, Enter, Esc) with mouse support.

## Capabilities and Constraints

- Search with typo fallback; detail cards for items and NPCs; relations grouped by label with sources; "Where now?" panel on NPC cards.
- Every fact has provenance (source type, date, confidence, URL). The shipped pack is Claude-authored and unreviewed; the UI must say so.
- No clipboard, no persistence (binary size and RAM budget). One embedded font family (Atkinson Hyperlegible, 110 KB); egui defaults as fallback; no CJK glyphs (CJK aliases are searchable, hidden on cards). Animations stay off: idle means zero repaints.
- Must never hide completely (owner requirement).

## Brand Commitments

Name: overlay-anything. No game assets (sprites, art) in the repository; pictures live only in locally built packs for personal use. No game's flavour in the shell: a game shows only through its accent colour, its name and its pictures. Game names are trademarks of their owners; the project is not affiliated.

## Evidence on Hand

Stardew pack (341 entities, wiki-derived where the wiki has it, 107 pictures, 181 AI-written schedule rules, unreviewed); Village in the Shade pack (3,410 entities, 3,391 icons, no schedules, unreviewed).

## Product Principles

1. The game comes first: the overlay is small, quiet, and readable at a glance.
2. Answer first, provenance second: the fact is large, the source is present but quiet.
3. Keyboard-first, mouse-friendly.
4. Honest about data quality.

## Accessibility & Inclusion

Text must stay legible over any game scene behind the window (opaque enough panel, ≥4.5:1 contrast for body text). *(inferred)*
