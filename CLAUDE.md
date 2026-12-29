# tbd

A relational (not SQL) database in Rust: Tutorial D frontend, DataFusion
execution, MVCC over fjall, Arrow Flight transport. Read `ARCHITECTURE.md`
first.

## Commands

- Build/test: `cargo test` (all crates); a single crate: `cargo test -p tbd-exec`
- Lint: `cargo fmt --all` and `cargo clippy --all-targets` (keep both clean)
- Toolchain: pinned in `rust-toolchain.toml`, for development and CI alike. Bump it in its own PR, fixing whatever new lints it brings.
- Run: `cargo run -p tbd-server -- --data ./data` then `cargo run -p tbd-cli -- examples/users_orders.td`
  (or no file argument for an interactive shell)

## Rules of the codebase

- Relational model, not SQL: no nulls, relations are sets, attributes are
  unordered (headings are canonically sorted), every relvar has a key.
- Only `tbd-lang` knows surface syntax. Only `tbd-exec` knows DataFusion.
  Everything else speaks `tbd_core::ir`.
- User-facing errors come from our type checker or our own error types, with
  spans where possible. Do not surface DataFusion/Arrow internals to users.
  The one exception, in the PoC, is `EXPLAIN`, which prints DataFusion's
  plans as a debugging aid.
- Use DataFusion's re-exported `arrow` (`tbd_exec::arrow`) on the server side.
  `arrow-flight` must stay on the same arrow major version as DataFusion.
- Storage keys must stay order-preserving and prefix-free (see `tbd-storage/src/encoding.rs`).
- Mark deliberate simplifications with a `PoC shortcut:` comment, and list them in ARCHITECTURE.md.

## Branching

`main` is for the real implementation. PoC work happens on `poc/*` branches,
and its lessons are carried over deliberately rather than merged wholesale.
