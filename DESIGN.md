# Design

Surface: the overlay window (Operate mode: a tool glanced at mid-game, over any game). Code: `crates/overlay/src/ui.rs` (palette, type scale, widgets) and `app.rs` (`visuals()`, `fonts()`). Direction contract: `.impeccable/surfaces/` (development only).

## World: the game's instruction booklet

One neutral printed page for every game. A game shows only through its colour, its name and its pictures; the shell carries no game's flavour. The world lends type, palette, density and one signature move; layout and controls stay standard egui (text field, list, buttons, segmented choices).

- **Palette, three values on the page:** booklet stock `#FAFAF7`, ink `#1A1A1A` (secondary `#555555`), and the loaded game's colour. Neutral helpers: rule `#D6D6D0`, hover `#EEEEE8`, text inputs white. The bar is ink with white and `#B8B8B8` text.
- **The game's colour:** the pack's `accent` (`#RRGGBB` in pack.json / meta), else a fixed pick from eight fallback colours by game id (`state::ACCENTS`). Text on it is white or ink, whichever reads better (`ui::on`). It is reserved for the one live thing: the bar's square band (with the game's initial), the selected row, the active segment. Nothing else is coloured.
- **Type:** Atkinson Hyperlegible Regular + Bold, scale 12.5 / 14.5 / 16 / 17 / 19 / 22. Section heads in bold spaced capitals at 19; sub-heads in bold capitals at 11.5 with the count at the right margin.
- **Signature move:** booklet section heads: an inverted ink badge that carries information (result count, game count, the entry's kind) beside the title, over a 3 px ink rule. Entry heads follow the same pattern: picture, kind badge, name, heavy rule.
- **Components:** ruled rows (1 px rule, 28 px picture column when the pack has pictures, bold name, one-line summary, outlined kind badge); outlined boxes with an inverted label, TIP for key hints and NOTE for warnings, errors and unreviewed data; spec-sheet fact rows (label left, value tight to the right margin); a ruled Where-now box with square segments, the weekday shown beside the day.
- **Shape:** square corners everywhere; 1.5 px ink outlines on inputs, badges and boxes.

## Rules

- Every text/background pair >= 4.5:1, including text on every fallback and pack colour (unit test `ui::tests::text_colours_meet_contrast`).
- No animations (idle = zero repaints); hover and focus states are instant.
- No unicode or emoji icons: chevrons and the close cross are drawn with the painter.
- No bar down one side of a box, no eyebrow labels above headings; selection is a full fill.
- No game-specific colour or wording in the shell (season and weather choices use the game colour, not season colours).
