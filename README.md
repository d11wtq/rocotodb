<!--
SPDX-License-Identifier: MIT OR Apache-2.0
Copyright (c) 2026 The rocotodb authors
-->

# rocotodb

rocotodb is a relational database: relational in the sense of the
relational model, not SQL. Its language is **Rocoto**, a typed language
for queries and code alike, with syntax borrowed from Rust.

- **No nulls.** A missing value is an `option`, which the type checker
  makes you handle.
- **Relations are sets.** There are no duplicate rows, and every relvar
  (table) has a key.
- **Queries are expressions.** Relational operators take relations and
  return relations, so queries nest freely, and anything valid in a
  query is valid in a function, and the reverse.
- **Real types.** User-defined types with constraints, enums with
  exhaustive pattern matching, generics and protocols.

> **Status: design.** The language is specified, and a proof of concept
> in Tutorial D tested the riskiest parts of the design. The real
> implementation, on this branch, is just starting. This README
> describes what rocotodb will be. Each part is marked **not built yet**
> until it works, and the marker is removed as it lands.

## A taste of Rocoto

**Not built yet.** These examples come from the spec, `docs/rocoto.md`.

```rocoto
stored type sno = str where self.len() <= 5;
stored type qty = i32 where self >= 0 derives { ordered, numeric } default qty(0);

stored let s: relation { sno: sno, sname: str, status: i32, city: str }
  key { sno };

stored let sp: relation { sno: sno, pno: str, qty: qty }
  key { sno, pno }
  foreign key { sno } in s;

insert s [ { sno: sno("S1"), sname: "Smith", status: 20, city: "London" } ];

// Queries are expressions; results are relations.
s where city = "London"

// Grouping nests a relation; braces then project and extend.
sp group items by { sno } { sno, total: sum(items, qty) }

// Parameters are passed by name, separately from the text.
s where city = $city
```

## How it will work

Each of these is **not built yet**. `ARCHITECTURE.md` gives the design
behind them.

- **Running a server:** `rocotod --data ./data` stores its data in one
  directory and listens on loopback until authentication exists.
- **The shell:** `rocoto` connects to a server. Given a script, it runs
  it; given nothing, it opens a REPL. Every value is shown as it would
  be written in code, such as `qty(10)` or `some(none)`.
- **Results:** every statement's value goes back to the client, with its
  Rocoto type: a scalar, a tuple, an array in order, or a relation.
- **Transactions:** a request runs as one transaction unless it says
  otherwise. `begin`, `commit` and `rollback` set boundaries explicitly,
  and nested transactions are savepoints (§11). Isolation starts as
  snapshot isolation, with constraints checked at commit against the
  latest state.
- **Errors:** every error has a stable code, such as `constraint.key` or
  `type.mismatch`, with spans pointing into the script.
  `rocoto explain <code>` documents each one.
- **Namespaces and privileges:** objects live in namespaces, roles hold
  privileges, and the catalog is a set of ordinary relvars in `sys`
  (§12).
- **Drivers:** clients speak Arrow Flight. A driver maps each result to
  its language's own values, and enums to a tagged form that loses
  nothing (§13).
- **Functions:** written in Rocoto, and compiled to WASM when they need
  loops or local state. A step budget bounds functions in constraints
  deterministically, and a timeout bounds queries.

Later, also not built yet: serializable isolation, replication, and
whatever `docs/rocoto.md` marks **Deferred**.

## Building

`cargo test --workspace` builds everything and runs the tests. The
toolchain is pinned in `rust-toolchain.toml`, so `rustup` installs the
right one on first use. So far the workspace holds `rocoto-ir`'s types
and values, `rocoto-storage`'s transactional store, and the start of
`rocoto-syntax`'s lexer, so there is nothing to run yet. `CLAUDE.md` lists the other
commands: linting, coverage, and the checks CI runs.

## Documents

- `docs/rocoto.md`: the Rocoto language specification.
- `ARCHITECTURE.md`: how rocotodb is built, and why.
- `CLAUDE.md`: the standards for working on the code.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE)
or the [MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in rocotodb by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
