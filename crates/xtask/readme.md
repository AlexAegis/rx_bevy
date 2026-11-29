# [xtask](https://github.com/AlexAegis/rx_bevy/tree/master/crates/xtask)

Utility binary for repository maintenance tasks.

## Lints

- **Codecov**: checks that every non-ignored workspace crate has a valid
  `component_id` and `paths` entry in `codecov.yml` and reports orphan entries
  that do not match any workspace crate.

  ```sh
  cargo run --locked -p xtask -- lint codecov
  ```

- **Docs**: checks that observable, observer, operator, scheduler and subject
  crates have matching Markdown stubs, valid `{{#include ...}}` targets and
  `docs/SUMMARY.md` entries:
  - `rx_core_observable_*` -> `docs/observable/{name}.md`
  - `rx_bevy_observable_*` -> `docs/observable_bevy/{name}.md`
  - `rx_core_observer_*` -> `docs/observer/{name}.md`
  - `rx_bevy_observer_*` -> `docs/observer_bevy/{name}.md`
  - `rx_core_operator_*` -> `docs/operator/{name}.md`
  - `rx_bevy_operator_*` -> `docs/operator_bevy/{name}.md`
  - `rx_core_scheduler_*` -> `docs/scheduler/{name}.md`
  - `rx_bevy_scheduler_*` -> `docs/scheduler_bevy/{name}.md`
  - `rx_core_subject_*` -> `docs/subject/{name}.md`
  - `rx_bevy_subject_*` -> `docs/subject_bevy/{name}.md`

  ```sh
  cargo run --locked -p xtask -- lint docs
  ```

- **Aggregators**: checks that `rx_core` and `rx_bevy` declare each crate as a
  dependency, expose its feature and category group, wire transitive features
  (`pipe`, `compose`, `observable_fn`) and re-export its modules in `src/lib.rs`.

  ```sh
  cargo run --locked -p xtask -- lint aggregators
  ```

- **Readme**: checks that root `readme.md` (`rx_bevy`) and every `rx_core*` /
  `rx_bevy_*` crate `readme.md` include the expected title link and `crates.io`,
  `ci`, `codecov` and `license` badges.

  ```sh
  cargo run --locked -p xtask -- lint readme
  ```

- **Release-plz**: checks that every `rx_core*` and `rx_bevy*` crate has a
  `[[package]]` entry in `release-plz.toml` with the matching `version_group`
  and `git_tag_name` and reports orphan entries absent from the workspace.

  ```sh
  cargo run --locked -p xtask -- lint release-plz
  ```
