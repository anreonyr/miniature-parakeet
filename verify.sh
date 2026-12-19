#!/bin/sh
set -eu
cargo fmt --check
cargo build --locked --no-default-features --lib
cargo build --locked --release --no-default-features --lib
cargo tree --locked --no-default-features -e normal
cargo test --locked --no-default-features
cargo build --locked --lib --examples
cargo test --locked --all-targets -- --include-ignored --test-threads=1
