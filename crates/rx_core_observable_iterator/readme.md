# [observable_iterator](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_observable_iterator)

[![crates.io](https://img.shields.io/crates/v/rx_core_observable_iterator.svg)](https://crates.io/crates/rx_core_observable_iterator)
[![ci](https://github.com/AlexAegis/rx_bevy/actions/workflows/ci.yml/badge.svg)](https://github.com/AlexAegis/rx_bevy/actions/workflows/ci.yml)
[![codecov](https://codecov.io/github/AlexAegis/rx_bevy/graph/badge.svg?token=hUtTGQaWMn&component=rx_core_observable_iterator)](https://app.codecov.io/github/AlexAegis/rx_bevy?components%5B0%5D=rx_core_observable_iterator)
[![license](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/AlexAegis/rx_bevy?tab=MIT-1-ov-file)

Converts iterators into observables through the `IntoIteratorObservableExtension`
extension trait.

`IntoIteratorObservableExtension` adds `into_observable()` for any `IntoIterator + Clone`
type such as ranges, vectors and arrays, emitting every item immediately on
subscription before completing.

## See Also

- [IteratorOnTickObservable](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_observable_iterator_on_tick) -
  Emits iterator items one per scheduler tick.

## Usage

```rust
use rx_core::prelude::*;

let _range = (1..=5)
    .into_observable()
    .subscribe(PrintObserver::new("range"));

let _vector = vec![1, 2, 3]
    .into_observable()
    .subscribe(PrintObserver::new("vector"));

let _array = [10, 20, 30]
    .into_observable()
    .subscribe(PrintObserver::new("array"));
```

## Examples

```sh
cargo run -p rx_core --example observable_iterator_into_example
cargo run -p rx_core --example observable_iterator_example
```
