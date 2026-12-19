# Product

<!-- impeccable:product-schema 1 -->

Facts marked *(inferred)* come from the owner's written brief and the repository, not from an interview round.

## Platform

Native desktop overlay (egui/eframe, glow renderer). Primary target: Windows x64. Not web; no browser, no web components.

## Users

A Stardew Valley player at their own PC, mid-session, with the game in windowed or borderless mode. They glance at the overlay for a few seconds to answer one question (who loves this gift, where is this NPC right now, where do I buy this) and go back to playing. *(inferred: single player, the owner)*

## Product Purpose

Look up game knowledge without alt-tabbing to a wiki: items, NPCs, locations, gift tastes, shops, recipes, and "where is this NPC right now" for a given season, day, time and weather. Success is an answer within a few seconds and a window that never gets in the way of the game.

## Positioning

Works offline from a local SQLite knowledge pack, never reads or hooks the game process (no anti-cheat risk), typo-tolerant search, and a structured schedule engine that names the rule it matched. Game-agnostic engine; Stardew is the first pack.

## Operating Context

Sits always-on-top in the top-right corner over a bright, colourful, pixel-art game. Must stay on screen at all times: folded to a compact always-on-top bar while playing, unfolded to the full search and cards panel when looking something up. Toggled by Ctrl+Shift+Space from anywhere, or by a button. Keyboard-first (type, Up/Down, Enter, Esc) with mouse support.

## Capabilities and Constraints

- Search with typo fallback; detail cards for items and NPCs; relations grouped by label with sources; "Where now?" panel on NPC cards.
- Every fact has provenance (source type, date, confidence, URL). The shipped pack is Claude-authored and unreviewed; the UI must say so.
- No clipboard, no persistence (binary size and RAM budget). One embedded font family (Atkinson Hyperlegible, 110 KB); egui defaults as fallback. Animations stay off: idle means zero repaints.
- Must never hide completely (owner requirement).

## Brand Commitments

Name: overlay-anything. No game assets (sprites, art) may be included; Stardew Valley is a trademark of ConcernedApe and this project is not affiliated.

## Evidence on Hand

`data/stardew/stardew.pack.sqlite` (336 entities, 608 relations, 181 schedule rules), unreviewed.

## Product Principles

1. The game comes first: the overlay is small, quiet, and readable at a glance.
2. Answer first, provenance second: the fact is large, the source is present but quiet.
3. Keyboard-first, mouse-friendly.
4. Honest about data quality.

## Accessibility & Inclusion

Text must stay legible over any game scene behind the window (opaque enough panel, ≥4.5:1 contrast for body text). *(inferred)*
