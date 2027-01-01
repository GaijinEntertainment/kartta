---
paths:
  - "**/*.rs"
  - "**/Cargo.toml"
  - "rust-toolchain.toml"
---

<rust>

- Invoke the `rust:rust` skill before writing Rust. Invoke the `rust:rust-testing` skill before writing a test.
- Follow the skills for each question that this file does not answer. Where a skill and this file differ, follow this
  file.

<lints>

- `clippy.toml` sets strict limits on argument count, boolean parameters, function length, cognitive complexity, and
  nesting depth. Read it before you design a function signature.

</lints>

<testing>

- In a test, assert a pattern with `std::assert_matches!(value, Pattern)`, or import the macro as
  `use std::assert_matches;`. On failure it prints the value, which `assert!(matches!(value, Pattern))` does not. The
  path `std::assert_matches::assert_matches` does not resolve.
- Keep `assert_matches!` and `debug_assert_matches!` out of code a consumer builds. Both are stable since Rust 1.96,
  above the workspace's `rust-version`, and clippy does not refuse them there: only the `cargo +<version> check` of
  `<verification>` and the `msrv` CI job do.
- Do not write a `match` that ends in `panic!` to assert a pattern: `assert_matches!` states the same check in one line.

</testing>

<versions>

- `rust-toolchain.toml` pins the toolchain for local builds and for CI. Change it in a commit of its own, and never name
  a moving channel such as `stable` in place of a version.
- Write each dependency requirement as the full version that `Cargo.lock` resolves, such as `rayon = "1.12.0"`. Never
  write an `=` requirement: these crates are published libraries, and an exact pin stops Cargo from unifying the
  requirement with a consumer's own.

</versions>

<verification>

- Run these gates before you report a change as done. `harness/harness gates rust` reads each one from this list, by its
  name and its command, and runs them on each commit it is given:
  - fmt: `cargo fmt --all --check`
  - width: the check of `.claude/rules/line-width.md`
  - clippy: `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
  - msrv: `cargo +<version> check --locked --workspace --exclude kartta-node --all-features`, where `<version>` is the
    `rust-version` of the root `Cargo.toml` as a full version
  - doc: `RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps`
  - test: `cargo test --locked --workspace --all-features --no-fail-fast`
  - deny: `cargo deny --locked check`, after a change to the dependencies or the toolchain
  - notices: `python notices/generate.py`, which has to leave `notices/` unchanged, after the same change
- Run tests with `cargo test`, not `cargo nextest run`.

</verification>

</rust>
