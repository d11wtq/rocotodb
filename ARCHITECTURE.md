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

### Operators

Scalar operators called by name, such as `LENGTH(name)`, are `Call` nodes in
the IR. The type checker resolves the name in `tbd-core::operators`, then
checks the arguments against the operator's signature. Built-ins are a
closed enum, so `tbd-exec` has to lower every one of them (to DataFusion's
own functions) or it won't compile. Today's built-ins are `LENGTH`, `UPPER`,
`LOWER` and `ABS`, plus the infix `||` for concatenation.

User-defined operators are created with Tutorial D's `OPERATOR` statement
and stored in the catalog (system relvar 2), so they are versioned and
transactional like relvars:

```
OPERATOR FULL_NAME (F CHAR, L CHAR) RETURNS CHAR;
  RETURN F || " " || L;
END OPERATOR;
```

They need no runtime. The type checker resolves a call against the
operator's signature, then `tbd-core::inline` replaces the call with the
body, the parameters replaced by the arguments, before lowering. DataFusion
only ever sees built-ins, so it optimises straight through user-defined
operators. A body can call only operators that already exist, and
operators cannot be redefined, so calls between them never form a cycle.
Inlining has limits on nesting, tree depth, its own recursion, and the
nodes and text it copies, so a hostile definition cannot exhaust memory or
the stack. Depth is checked while descending as well as on return. Size
limits count only what expansion adds, and are charged before each copy.

Next: user-defined types whose selectors and `THE_` operators are inlined
the same way, then a spike on running procedural code as WASM over Arrow
batches.

**PoC shortcut:** no overloading: one name, one signature. Infix operators
(`=`, `+`, `||`...) still have their own IR nodes; they move into the
registry once overloading exists, so a user-defined type can define its own
`=` and `<`. Run-time errors such as overflow in `ABS` pass DataFusion's
message through, inside our own "evaluation failed" error.

**PoC shortcuts:** an operator's body is a single `RETURN` expression
(Tutorial D allows statements, variables, `IF` and loops). There is no
`DROP OPERATOR`, which would need dependency tracking. An argument used
several times in a body is copied, and so computed several times unless
DataFusion eliminates the common subexpression.

## Execution (DataFusion)

DataFusion is used as a physical engine only (no SQL frontend; built with
`default-features = false`). Lowering enforces relational semantics:

- every plan's output columns are unqualified and named exactly after the
  heading's attributes;
- projection and union add `DISTINCT` (relations are sets);
- natural join, `MATCHING` and `NOT MATCHING` are inner, semi and anti joins
  on all common attributes; set operators align columns by name;
- schemas are non-nullable, and a null in any result is an internal error.

Relvars are scanned by `RelvarTable`, a streaming `TableProvider`
(`tbd-exec/src/table.rs`). It reads from a storage `Snapshot` taken when the
plan is lowered, so a plan sees a fixed state even while its statement writes
(UPDATE reads the relvar it changes). The scan runs on a blocking thread,
because fjall reads are synchronous, and sends Arrow batches through a channel
that holds at most two. That bounds memory and stops reading as soon as the
consumer stops, e.g. when a `LIMIT` is satisfied. Projection and limit are
applied while reading.

**PoC shortcuts:** filters are not pushed into storage yet, so a restriction
on key attributes still reads the whole relvar. Projection only skips
building unused columns: every attribute is still decoded, because the tuple
encoding is sequential. Statement results are still collected in full
(`Session` calls `collect`), and the server holds them until they are fetched.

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
  Scans are lazy: committed versions stream from fjall in key order and are
  merged with the buffered writes. The write buffer is shared copy-on-write
  with any `Snapshot` taken of the transaction, so a snapshot stays fixed.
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
longer than fjall's 64 KiB limit are rejected at write time. DataFusion's
`recursive_protection` grows the stack when its planner and optimizer
recurse, since even trees within the limit overflow a debug build's
default stack without it.

## Not yet decided / future

- Serializable isolation (SSI) and explicit locking.
- Replication (Raft, single-primary) and the eventually consistent multi-writer option.
- QUIC transport. Flight is gRPC over HTTP/2 (TCP) today.
- User-defined types and operators (see [Operators](#operators)).
- More of Tutorial D: `PER`, `WRAP`/`UNWRAP`, `GROUP`/`UNGROUP`, relation-valued
  attributes, multiple assignment, virtual relvars, `RATIONAL`.
