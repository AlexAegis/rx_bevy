# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## `rx_bevy` - [0.5.2](https://github.com/AlexAegis/rx_bevy/compare/v0.5.1...v0.5.2) - 2026-12-24

### Fixed
- *(rx_bevy_common)* protect pending subscribe retries from premature cleanup
- *(rx_bevy)* fix resource and entity event subscription edge cases
- *(rx_bevy)* guard missing resources, satellite removal and re-entrant unsubscribe
- *(rx_bevy_common)* handle observable and subject component replacement and satellite lifecycle

### Other
- cover multicast, retry, throttle, connectable and bevy edge cases
- cover reentrancy, throttle, retry and subscribe edge cases
- *(rx_bevy)* cover observable outputs restoration and same-tick unsubscribe
- align mislabeled test names with tested behaviors
- fix book links, macro docs, examples and crate readmes

## `rx_core` - [0.3.1](https://github.com/AlexAegis/rx_bevy/compare/core-v0.3.0...core-v0.3.1) - 2026-12-24

### Changed
- *(rx_core_operator_throttle_time)* remove the fallback for a missing scheduled hook
- *(rx_core_operator_composite)* eliminate redundant CompositeSubscriber wrapper

### Fixed
- *(rx_core_common)* deliver an unsubscribe deferred after a terminal signal
- *(rx_core_subject_publish)* keep open subscribers after a terminal signal inside next
- *(rx_core_operator_throttle_time)* check destination before state lock
- *(rx_core_operator_retry)* fix retry count, final error forwarding, outer close and re-entrancy
- *(rx_core_common)* release locks across re-entrant subscribe, teardown and connectable calls
- *(rx_core_operator_throttle_time)* anchor window deadline on schedule and release lock before emission
- *(rx_core_operator_observe_on)* consolidate state and cancel scheduled work on error
- *(rx_core_subject_publish)* prune closed subscribers and drop locks before terminal replay
- *(rx_core_subscriber_higher_order_concurrent)* guard slab ABA tokens and drain queued inners
- *(rx_core)* fix scheduled operator leaks, time deltas and error races
- *(rx_core)* fix operator teardown, reusable tap forwarding, closed guards and wrapper primary categories
- *(rx_core)* fix higher-order subscriber state tracking and dual-source combinator early close
- *(rx_core_scheduler_ticking)* evict cancellation map keys, drain mid-tick cancels and skip repeating work in O(1)
- *(rx_core)* guard synchronous complete calls after next across observables and operators
- *(rx_core_notification_store)* fix notification queue state transitions and zip completion hang

### Other
- *(rx_core_common)* require schedulers to call the scheduled hook
- cover multicast, retry, throttle, connectable and bevy edge cases
- cover reentrancy, throttle, retry and subscribe edge cases
- *(rx_core)* cover composite delegation, iterator panic and reentrant completion cleanup
- *(rx_core)* cover operator, observable and scheduler edge cases
- align mislabeled test names with tested behaviors
- *(rx_core)* sort operator features and dependencies alphabetically
- fix book links, macro docs, examples and crate readmes
- format with rustfmt 1.11

## `rx_bevy` - [0.5.1](https://github.com/AlexAegis/rx_bevy/compare/v0.5.0...v0.5.1) - 2026-10-14

### Fixed
- *(rx_bevy_observable_event)* complete when the observed entity despawns before the observer spawns

## `rx_bevy` - [0.5.0](https://github.com/AlexAegis/rx_bevy/compare/v0.4.0...v0.5.0) - 2026-10-09

### Fixed
- *(rx_bevy)* build the entity destination example without all features
- [**breaking**] typos

### Other
- [**breaking**] prepare bevy 0.20 upgrade

## `rx_core` - [0.3.0](https://github.com/AlexAegis/rx_bevy/compare/core-v0.2.2...core-v0.3.0) - 2026-10-09

### Added
- *(rx_core_subject_publish)* notify subscribers in subscription order
- *(rx_core_testing_mute_panic)* extracted and fixed mute_panic

### Fixed
- *(rx_core_notification_store)* drop oldest overflow behavior
- invoked work cancellation
- [**breaking**] typos
- handle zero interval in repeated work
- don't panic when the notification queue empties on the last round

### Other
- cover the deferred unsubscribe and the work invocation teardown
- *(rx_core)* label the merge examples merge_observable
- regenerate the stale example output blocks

## `rx_bevy` - [0.4.0](https://github.com/AlexAegis/rx_bevy/compare/v0.3.2...v0.4.0) - 2026-06-20

### Added
- *(rx_bevy)* [**breaking**] upgrade to bevy 0.19

## `rx_bevy` - [0.3.2](https://github.com/AlexAegis/rx_bevy/compare/v0.3.1...v0.3.2) - 2026-02-01

### Added
- *(rx_core_operator_throttle_time)* added the throttle_time operator
- *(rx_core_operator_debounce_time)* added the debounce_time operator

### Other
- release v0.3.1

## `rx_core` - [0.2.1](https://github.com/AlexAegis/rx_bevy/compare/core-v0.2.0...core-v0.2.1) - 2026-02-01

### Added
- *(rx_core_operator_throttle_time)* added the throttle_time operator
- *(rx_core_operator_debounce_time)* added the debounce_time operator

## `rx_bevy` - [0.3.1](https://github.com/AlexAegis/rx_bevy/compare/v0.3.0...v0.3.1) - 2026-01-24

### Fixed
- *(rx_bevy)* added missing observable_fn feature exports from prelude

### Other
- revert pub api change
- added missing entries for destinations
- added missing bevy destinations

## `rx_bevy` - [0.3.0](https://github.com/AlexAegis/rx_bevy/compare/v0.2.0...v0.3.0) - 2026-01-24

### Other
- update Cargo.toml dependencies

## `rx_core` - [0.2.0](https://github.com/AlexAegis/rx_bevy/compare/core-v0.1.2...core-v0.2.0) - 2026-01-24

### Added
- *(rx_bevy)* [**breaking**] upgrade to bevy 0.18

## `rx_bevy` - [0.2.0](https://github.com/AlexAegis/rx_bevy/compare/v0.1.1...v0.2.0) - 2026-01-24

### Added
- *(rx_bevy)* [**breaking**] upgrade to bevy 0.17

## `rx_bevy` - [0.1.1](https://github.com/AlexAegis/rx_bevy/compare/v0.1.0...v0.1.1) - 2026-01-22

### Added
- *(rx_core_operator_count)* added the count operator
- *(rx_core_operator_subscribe_on)* added the subscribe_on operator
- *(rx_core_operator_observe_on)* added the observe_on operator
- *(rx_core_operator_element_at)* added the element_at operator

## `rx_core` - [0.1.1](https://github.com/AlexAegis/rx_bevy/compare/core-v0.1.0...core-v0.1.1) - 2026-01-22

### Added
- *(rx_core_operator_count)* added the count operator
- *(rx_core_operator_subscribe_on)* added the subscribe_on operator
- *(rx_core_operator_observe_on)* added the observe_on operator
- *(rx_core_operator_element_at)* added the element_at operator

### Other
- simplified map example

## `rx_bevy` - [0.1.0](https://github.com/AlexAegis/rx_bevy/releases/tag/v0.1.0) - 2026-01-19

Initial Release!

## `rx_core` - [0.1.0](https://github.com/AlexAegis/rx_bevy/releases/tag/core-v0.1.0) - 2026-01-19

Initial Release!
