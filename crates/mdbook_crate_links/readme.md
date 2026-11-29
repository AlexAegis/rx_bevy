# [mdbook-crate-links](https://github.com/AlexAegis/rx_bevy/tree/master/crates/mdbook_crate_links)

An `mdbook` preprocessor that rewrites GitHub links to workspace crate roots
and Bevy destination source files into relative internal book links when crate
readmes are included in the book.

## Configuration

Configured in `book.toml`:

```toml
[preprocessor.crate-links]
command = "cargo run --quiet --locked -p mdbook-crate-links --"
after = ["links"]
renderers = ["html"]
```

## Rewrite Rules

- Crate root links (`https://github.com/AlexAegis/rx_bevy/tree/<ref>/crates/<crate>`)
  rewrite to the matching relative book page (for example `operator/map.md`,
  `observable/just.md`, `observer/fn.md`, `subject/behavior.md`,
  `scheduler/ticking.md` and `observable_bevy/event.md`).
- Self-links where the computed target matches the current chapter path stay
  unchanged so H1 crate titles keep their GitHub source link.
- Links into crate subpaths (such as `.../crates/<crate>/src/lib.rs`) stay
  unchanged.
- Bevy destination source links (`.../crates/rx_bevy_common/src/observer/entity_destination.rs`
  and `.../resource_destination.rs`) rewrite to `observer_bevy/entity_destination.md`
  and `observer_bevy/resource_destination.md` unless already on that chapter.
  Links with `#L<n>` source line anchors stay unchanged.
