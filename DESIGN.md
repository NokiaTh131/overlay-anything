# Design

Surface: the overlay window (Operate mode: a tool glanced at mid-game). Code: `crates/overlay/src/ui.rs` (palette, type scale, widgets) and `app.rs` (`visuals()`, `fonts()`).

## World: village notice board

The world lends type, palette, density and one signature move; layout and controls stay standard egui (text field, list, buttons, segmented choices).

- **Palette**: cork-brown bar `#6E4A2C` with cream text; cream index-card panel `#FBF6EA`, deeper cream `#F2E9D3` for the Where-now panel; warm ink `#2A2118` / `#6A5A49`; link blue `#2C5A88`. Light because the overlay sits over a bright, colourful game.
- **State colours**: kind chips (NPC rose, item green, place blue, recipe brown, quest violet) tinted on paper; season segments filled with spring green, summer gold, fall rust, winter blue; amber strip for warnings and unreviewed data.
- **Type**: Atkinson Hyperlegible Regular + Bold, scale 12.5 / 14.5 / 16 / 17 / 19 / 22; spaced bold capitals (11) for section labels.
- **Signature move**: rows written on an index card's blue ruled lines, a red rule under each card title, and a red pushpin on the selected result.
- **Ticket segments**: the Where-now answer is the place in large bold, then SINCE / UNTIL / RULE labelled segments.

## Rules

- Every text/background pair >= 4.5:1 (unit test `ui::tests::text_colours_meet_contrast`).
- No animations (idle = zero repaints); hover and focus states are instant.
- No unicode or emoji icons: chevrons are drawn with the painter.
- No bar down one side of a box; selection is a full tint plus the pin.
