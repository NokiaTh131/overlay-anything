# Notes for AI agents

- **Adding or updating a game's data:** follow `.claude/skills/add-game/SKILL.md`
  (format: `docs/adding-a-game.md`). Never run `oa-pipeline approve` for the
  user; approval is their review.
- **Checks before and after a change:** `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- **Design:** the overlay's look is specified in `DESIGN.md`; game-specific
  colour comes only from a pack's `accent`.
