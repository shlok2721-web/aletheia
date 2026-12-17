# Contributing

This is currently a small, closely-held project (see `HANDOFF.md` for
current status), but these conventions are written as if someone new joins
at any point, because that's the explicit goal.

## Before you start

Read, in order: `README.md`, `ARCHITECTURE.md`, `HANDOFF.md`. The third one
especially — it's kept up to date with exactly what's done, what's
simplified-on-purpose, and what's genuinely missing, so you don't have to
rediscover that by reading every file.

## Workflow

1. `cargo build --workspace` and `cargo test --workspace` before starting
   work, so you know your baseline is clean.
2. `cargo fmt --all` and `cargo clippy --workspace --all-targets` before
   committing. Both are configured via `rust-toolchain.toml`'s
   `components` list, so `rustup` should have them available once the
   toolchain is installed.
3. Keep commits scoped to one crate where possible — it mirrors how the
   workspace itself is organized and makes `git log -- crates/aletheia-foo`
   actually useful later.
4. Update `HANDOFF.md` when you finish something on its "Known gaps" or
   "Suggested next steps" lists, or when you discover a new gap. Treat it
   as a living document, not a one-time snapshot — its entire value is in
   staying accurate.

## Code style

- Every public (`pub`) item — function, struct, enum, module — gets a doc
  comment. For anything non-obvious, explain *why*, with enough context
  that someone unfamiliar with the reasoning (including future-you) won't
  re-litigate a decision that was already made deliberately. See basically
  any existing file for the expected depth.
- Prefer small, focused modules/files over large ones. If a file crosses
  roughly 300-400 lines, look for a natural seam to split it (see
  `aletheia-ui/src/editor/` for an example: the toolbar's widget
  construction is split from the pane that owns the buffer it edits).
- Tests live next to the code they test (`#[cfg(test)] mod tests` at the
  bottom of the file), except where GTK itself makes that impractical —
  see `aletheia-render-gtk/src/lib.rs`'s module docs for that specific
  carve-out and why.
- Don't add a dependency to `[workspace.dependencies]` "just in case" —
  add it when a crate actually uses it. (`libadwaita` and `sourceview5`
  are a deliberate, documented exception during this handoff: see
  `aletheia-ui/Cargo.toml`'s comment for why they're pre-declared.)

## Architectural boundaries

See `ARCHITECTURE.md`'s dependency graph. The short version: dependencies
only ever point "downward" (`aletheia-app` → `aletheia-ui` → {`storage`,
`icons`, `render-gtk`} → {`markdown`} → `core`). If a change would need an
arrow pointing the other way, that's a sign the change belongs in a
different crate than you first reached for.

## Database migrations

Never edit a migration file that has already shipped (even to your own
local dev database) — add a new numbered one instead. See
`aletheia-storage/src/migrations.rs`'s doc comment for the exact steps.

## Issues / planning

There's no issue tracker wired up yet (this repo hasn't been pushed
anywhere at the time of writing). Until there is one, `HANDOFF.md`'s
"Suggested next steps" section is the backlog — keep it current.
