<!--
SPDX-License-Identifier: MIT OR Apache-2.0
Copyright (c) 2026 The rocotodb authors
-->

# rocotodb

A relational database (relational, not SQL) in Rust, and Rocoto, its
query and programming language. Rocoto is specified in `docs/rocoto.md`.
`README.md` says what works today and what is planned. `ARCHITECTURE.md`
describes how the system is built. Read all three before changing
anything.

## Commands

- Build and test everything: `cargo test --workspace`. One crate:
  `cargo test -p rocoto-exec`. One kind of test in one crate:
  `cargo test -p rocoto-exec --lib` (unit), `--test '*'` (integration),
  `--doc` (doc tests).
- Lint: `cargo fmt --all` and `cargo clippy --workspace --all-targets -- -D warnings`.
  Keep both clean.
- One kind of test in one crate, as CI runs it:
  `scripts/test-kind.sh unit|integration|doc <crate>`.
- Coverage: `cargo llvm-cov --workspace`, or `-p <crate>` as CI does.
- Docs: `cargo doc --workspace --no-deps --open`. CI builds them with
  warnings as errors, so broken links fail.
- License headers: `scripts/check-headers.sh`.
- Dependencies' licenses and advisories: `cargo deny check` (`deny.toml`).
- Fuzz: `cargo fuzz run <target>` in `fuzz/` (`cargo install cargo-fuzz`
  first). `fuzz/` has its own pinned nightly, in its
  `rust-toolchain.toml`; bump it by hand, like the stable one.
- Toolchain: pinned in `rust-toolchain.toml`, for development and CI
  alike. Bump it in its own PR, fixing whatever new lints it brings.

## The spec is the contract

- `docs/rocoto.md` says what the language means. Code that disagrees
  with it is a bug in one of the two. Fix the code, or change the spec in
  the same PR and say why.
- Cite the spec where code implements it, by section: `// §7.4: group
  keeps the empty groups out`. Tests named after a rule cite it too.
- Something the spec marks **Open** or **Deferred** isn't built until it
  is settled there.

## Rules of the codebase

- **The relational model, not SQL.** No nulls. Relations are sets.
  Attributes are unordered, and headings are sorted canonically. Every
  relvar has a key.
- **Layers.** Only `rocoto-syntax` knows surface syntax. Only
  `rocoto-check` turns syntax into IR. Only `rocoto-exec` knows
  DataFusion. Only `rocoto-wasm` knows WASM. Everything else speaks
  `rocoto_ir`. See ARCHITECTURE.md for the crates and what each may
  depend on.
- **Errors belong to us.** Every error a user sees has a code from
  §14.3 and, where it can, spans. Never pass on DataFusion's, Arrow's,
  fjall's or wasmtime's text. Map it, or report `system.internal`.
- **Never trust the engine's arithmetic.** DataFusion has given wrong
  answers without an error: decimal overflow past the precision, a
  wrapping decimal `sum`, union keys dropped from joins. Every numeric
  rule in §3.1 and §4 is enforced by our own lowering, and tested against
  the reference interpreter. ARCHITECTURE.md lists the known holes.
- **No nulls in the engine.** Enums and options are filled structs
  (ARCHITECTURE.md). A null in any result is an internal error.
- **Storage keys stay order-preserving and prefix-free.** Property tests
  check both for every type the encoding handles.
- **fjall stays replaceable.** Only `rocoto-storage`'s `engine/fjall.rs`
  names fjall, and no fjall type is part of any crate's API. Code above
  the store is generic over the `Engine` trait, never `dyn Engine`, so
  the trait costs nothing at run time. Don't lean on what an engine does
  beyond the trait's contract (ARCHITECTURE.md, "Engines"): MVCC,
  snapshots and conflicts are ours.
- **Everything persistent carries a format version from the first
  release**: the store, catalog entries, compiled modules. An unknown
  version is refused, never guessed at.
- **Hostile input can't take the server down.** Anything that recurses
  or grows with user input has a limit: parse depth, expansion size, key
  size, steps, time, memory. Exceeding one is an error with a code, not a
  panic or an abort.
- **Arrow:** use DataFusion's re-exported `arrow` (`rocoto_exec::arrow`)
  on the server side. `arrow-flight` must stay on the same arrow major
  version as DataFusion.
- **Shortcuts are written down.** A deliberate simplification gets a
  `Shortcut:` comment where it is, and a line under "Shortcuts" in
  ARCHITECTURE.md. Remove both when it is fixed.

## Every file

**License header.** Every file that can hold a comment starts with the
license and copyright, before anything else:

```rust
// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors
```

Use the file's own comment syntax: `#` in TOML and YAML, `<!-- -->` in
Markdown. Files that can't hold comments, such as JSON and `Cargo.lock`,
go without. Keep the year a file was created; don't bump it.

Make modules `pub` (re-exporting their main items from the crate root
if that reads better), so their headers appear in rustdoc as well as in
the source.

**Small and focused.** One idea per file. Split a module up as soon as
it does two things, even when nothing forces the split. Prefer a
directory of short files, each named for what it holds, to one long file
with sections. A file that is long for a good reason, such as one match
arm per IR node, is fine. Most files should be short enough to read in
one sitting.

**An educational header.** After the license, every file opens with a
doc comment (`//!` in Rust). It says what the file is for, how it fits
with its neighbours, and what it guarantees. Write it for a capable
engineer who has never met the idea before: someone who knows Rust but
not MVCC, order-preserving encodings, relational algebra, Arrow's memory
layout or WASM's stack machine. Where the idea is non-trivial, teach it:
what problem it solves, how it works, a small worked example, and the
alternatives we didn't take and why. Draw ASCII diagrams wherever one
helps: data flow, byte and buffer layouts, state machines, trees before
and after a rewrite.

```rust
// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Order-preserving key encoding.
//!
//! fjall sorts keys by their bytes. For a range scan over a key to visit
//! tuples in value order, comparing two encoded keys byte by byte must
//! give the same answer as comparing the values. A signed integer's
//! two's-complement bytes don't: -1 is `FF..FF`, which sorts after 1.
//! Flipping the sign bit fixes that:
//!
//! ```text
//!   value   two's complement   sign bit flipped
//!     -1    FF FF .. FF        7F FF .. FF
//!      0    00 00 .. 00        80 00 .. 00
//!      1    00 00 .. 01        80 00 .. 01
//! ```
//! ...
```

Every public item has a doc comment too, and so does any private one
whose purpose isn't obvious from its name.

## Writing code

- No `unwrap` or `expect` on anything a user can influence. Use them only
  where a failure would be our bug, with a message that says why it can't
  happen.
- `unsafe` needs a `// SAFETY:` comment, and a reason it couldn't be
  avoided.

## Keeping the docs true

Docs change in the same PR as the code they describe:

- **`ARCHITECTURE.md`**, for any change to how the system is built:
  crates, layers, data layouts, algorithms, limits, the wire protocol.
- **`README.md`**, for any change to what a user sees: syntax and
  semantics, commands and flags, configuration, results, error codes.
  The README describes how the project works today, and also how it
  will work. Anything in scope but not built yet is described too, and
  marked plainly as not done yet. When a feature lands, remove its
  marker in the same PR.
- **`docs/rocoto.md`**, if the language changes (above).

## Tests

Coverage is crucial, and CI runs and measures it. Code without tests
isn't finished.

- **Unit tests** sit beside the code, in `#[cfg(test)] mod tests`.
- **Integration tests** in each crate's `tests/` go through the public
  API. End-to-end tests run Rocoto scripts against a real server, and
  compare the results and errors with expected files.
- **Doc tests:** examples in doc comments compile and run, unless they
  can't (mark those `text`, not `ignore`).
- **Differential tests** generate relations and Rocoto queries, then
  compare the engine's results with `rocoto-reference`. That is a small,
  slow interpreter written from the spec, to be obviously correct. Grow it
  with the language. A feature isn't done until the reference interpreter
  has it and the two agree.
- **Property tests** (`proptest`) cover key encoding
  (order and prefix-freedom), printing then parsing, and the parser and
  type checker never panicking. CI fixes the seed (`PROPTEST_RNG_SEED`
  in the workflow), so its runs are repeatable; locally each run tries
  new cases. Commit the `.proptest-regressions` files proptest writes
  when a case fails, so it is always tested again.
- **Fuzz targets** (`cargo-fuzz`, in `fuzz/fuzz_targets/`) cover the
  lexer, and are to cover the parser, the type checker, storage decoding
  and the wire protocol. A target checks what must hold for any input,
  not only that nothing panics. They run nightly (`fuzz.yml`). Every
  find becomes an ordinary regression test in the crate it broke: shrink
  it with `cargo fuzz tmin <target> <file>`, then test that input.
- **Every bug fix comes with a test** that fails without it.
- **Coverage** is reported per crate in CI. A PR that lowers it says why.

## CI

CI (`.github/workflows/ci.yml`) is granular, so a failure shows at a
glance which crate and which kind of check broke. There is one job per
check, and the test jobs are split by crate and by kind of test:

```text
headers, fmt, clippy, rustdoc, deny       the whole workspace
unit / <crate>                            scripts/test-kind.sh unit <crate>
integration / <crate>                     scripts/test-kind.sh integration <crate>
doc / <crate>                             scripts/test-kind.sh doc <crate>
coverage / <crate>                        cargo llvm-cov -p <crate>
differential                              engine vs rocoto-reference (to come)
fuzz-check                                the fuzz targets build (fuzz/)
fuzz / <target>                           nightly, on a schedule (fuzz.yml)
ci-ok                                     passes only if every job did
```

The per-crate jobs are a matrix over the workspace's members, read from
`cargo metadata`, so a new crate gets its jobs with no change to the
workflow. Branch protection requires `ci-ok` alone, which covers every
other job, new ones included. Every job uses the pinned toolchain; the
fuzz jobs use the nightly pinned in `fuzz/`. Warnings fail CI.

Dependabot (`.github/dependabot.yml`) opens PRs for stale crates and
GitHub Actions every Friday. Review them like any other PR. DataFusion,
`arrow` and `arrow-flight` must move together (above), so merge their
updates as one.

## Pull requests

- Aim for at most 400 lines of non-test code per PR, so each one is easy
  to review. The code in a PR must work, and that comes first. When
  working code needs more, a bigger PR is fine, and its description says
  why.
- One change per PR. Refactors, toolchain bumps and dependency upgrades
  go in their own.
- The description says what changed, why, how it was tested, and which
  spec sections it implements.
- Before opening a PR, review its diff against its base (the parent
  branch, for a stacked PR) and fix what you find. In Claude Code,
  `/code-review` does this. CodeRabbit reviews each PR too, but only
  about once an hour, so catch what you can first.
- In a spec change, search the spec for other places that state the
  same rule, and check that the staged diff holds the text you meant
  before you commit or amend.
- **Revising a PR:**
  - For feedback given directly in conversation, amend the PR's last
    commit and force-push (`git push --force-with-lease`).
  - For a review comment on GitHub, push a new commit that addresses it,
    so the thread can see what changed.

## Branching

- `main` is the real implementation, and it started with no history.
  Work on branches, and merge into `main` through PRs.
- The `poc/*` branches hold the proof of concept, in Tutorial D, and the
  spikes behind the design. Use them for reference only. Carry lessons
  over deliberately, rewritten to these standards, and never merge from
  them.
