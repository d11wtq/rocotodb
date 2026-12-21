# tbd architecture (proof of concept)

tbd is a relational database in the sense of the relational model: relations
are sets, there are no nulls, every relvar has a key, and queries are
relational algebra. The query language is a Tutorial D subset for now, and
the language frontend can be swapped out.

This document describes the PoC on the `poc/*` branches. Things marked
**PoC shortcut** are deliberate simplifications we expect to revisit.

## Request path

```
tbd (CLI) ──Flight/gRPC──▶ tbd-server ──▶ tbd-lang ──▶ tbd-core ──▶ tbd-exec ──▶ tbd-storage
            DoAction        session       parse →      type          lower IR →      MVCC over
            "execute",      per client    IR           check         DataFusion      fjall
            DoGet ticket
```

## Crates

| crate | role | depends on |
|---|---|---|
| `tbd-core` | Types, values, headings, the relational algebra **IR**, type checker | — |
| `tbd-lang` | Tutorial D lexer (`logos`), hand-written Pratt parser, diagnostics (`ariadne`) | core |
| `tbd-storage` | MVCC engine on fjall: versioned tuples, transactions, catalog | core |
| `tbd-exec` | Lowers IR to DataFusion plans; `Session` runs statements and checks constraints | core, storage |
| `tbd-server` | Arrow Flight service; one `Session` per client | all of the above |
| `tbd-cli` | Client library and the `tbd` shell; speaks only the Flight protocol | arrow-flight |

The rule: **only `tbd-lang` knows surface syntax** and **only `tbd-exec`
knows DataFusion**. Everything in between talks IR.

## Language → IR

The parser builds `tbd_core::ir` directly (the AST would be a one-to-one
copy). Relational operator precedence, tightest first: projection `{…}` and
`RENAME` (postfix); then `JOIN UNION INTERSECT MINUS MATCHING NOT MATCHING`
(infix, left-assoc); then `WHERE` (postfix). So
`Users JOIN Orders WHERE total > 10 { name }` is
`((Users JOIN Orders) WHERE total > 10) { name }`.

All type errors come from `tbd-core::typecheck`, before DataFusion sees
anything, so users see errors phrased in relational terms, with source
spans.

## Execution (DataFusion)

DataFusion is used as a physical engine only (no SQL frontend; built with
`default-features = false`). Lowering enforces relational semantics:

- every plan's output columns are unqualified and named exactly after the
  heading's attributes;
- projection and union add `DISTINCT` (relations are sets);
- natural join, `MATCHING` and `NOT MATCHING` are inner, semi and anti joins
  on all common attributes; set operators align columns by name;
- schemas are non-nullable, and a null in any result is an internal error.

**PoC shortcut:** relvars are read eagerly into `MemTable`s. The real thing
needs a streaming `TableProvider` with projection and filter push-down into
storage.

## Storage and MVCC

fjall is used as a plain ordered KV store; we do not use its transactional
databases. One keyspace, `data`, holds every version of every tuple:

```
key   = relvar_id u64 BE | order-preserving, prefix-free key encoding | !commit_ts u64 BE
value = 0x00 (tombstone) | 0x01 ++ encoded tuple
```

The catalog (relvar and constraint definitions) is stored in the same layout,
as system relvars 0 and 1. So DDL is transactional and visible to later
statements in the same transaction.

- **Isolation:** snapshot isolation. `begin` takes `read_ts = last_committed`.
  Writes are buffered in the transaction, and reads overlay them on the snapshot.
- **Commit:** under a global commit lock: (1) first-committer-wins, so abort if
  any written key has a version newer than `read_ts`; (2) run constraint
  validation against *latest committed state + this transaction's writes*;
  (3) write all versions at `commit_ts = last + 1` in one atomic, fsynced
  fjall batch; (4) publish `last_committed`.
- Step (2) is why database constraints stay correct even under SI write
  skew. See the `constraint_holds_across_concurrent_transactions` test.

**PoC shortcuts:** no GC of old versions; there is one global commit lock;
every constraint is re-evaluated in full at every statement and commit; there
are no secondary indexes; each relvar has only one key.

## Constraints

Tutorial D semantics: constraints are checked at the end of **every
statement**, not deferred to commit, and checked again at commit against the
latest state. The PoC supports `KEY` (enforced by storage) and
`CONSTRAINT name IS_EMPTY(<relexpr>)`, which is enough to express foreign
keys:

```
CONSTRAINT orders_user_fk IS_EMPTY ( Orders { user_id } MINUS Users { user_id } );
```

## Wire protocol

See the module docs in `crates/tbd-server/src/lib.rs`. In short: Handshake
opens a session, and the client sends the session id as the `x-tbd-session`
header. DoAction `execute` runs a script and streams one JSON result per
statement. Query results are fetched with DoGet using the returned ticket,
from the same session. Errors arrive as gRPC status messages that contain a
rendered diagnostic.

**PoC shortcut:** there is no authentication or authorisation. Anyone who
can reach the listener has full access to the database, so the server binds
to loopback by default.

Hostile input is bounded where it could crash the server. Expressions
deeper than `tbd_lang::MAX_DEPTH` are rejected at parse time, and keys
longer than fjall's 64 KiB limit are rejected at write time.

## Not yet decided / future

- Serializable isolation (SSI) and explicit locking.
- Replication (Raft, single-primary) and the eventually consistent multi-writer option.
- QUIC transport. Flight is gRPC over HTTP/2 (TCP) today.
- User-defined types and operators (Arrow UDFs, or a WASM runtime).
- More of Tutorial D: `PER`, `WRAP`/`UNWRAP`, `GROUP`/`UNGROUP`, relation-valued
  attributes, multiple assignment, virtual relvars, `RATIONAL`.
