<!--
SPDX-License-Identifier: MIT OR Apache-2.0
Copyright (c) 2026 The rocotodb authors
-->

# rocotodb architecture

rocotodb is a relational database in the sense of the relational model.
Relations are sets, there are no nulls, every relvar has a key, and
queries are relational algebra. Its language is Rocoto, specified in
`docs/rocoto.md`. Section numbers (§n) below refer to that document.

This document describes the design. Most of it isn't built yet. It
draws on a proof of concept in Tutorial D, and on spikes into the parts
that were riskiest. Both are on the `poc/*` branches, with their
measurements in `poc/main`'s ARCHITECTURE.md. As each part is built, its
section here becomes a description of the code, and ends with a list of
its shortcuts.

## Request path

```text
 rocoto (CLI, drivers)
   │ Arrow Flight (gRPC): script text, parameters ─▶   ◀─ results, errors
   ▼
 rocoto-server ── one session per connection: its transaction, its role
   │
   ▼
 rocoto-syntax ── text ─▶ AST with spans                syntax.*
   │
   ▼
 rocoto-check ─── resolve names, check types and        name.*, type.*,
   │              privileges, bind parameters ─▶ IR     param.*, privilege.*
   ▼
 rocoto-exec ──── IR ─▶ DataFusion plans; functions     constraint.*, runtime.*,
   │       │      that need loops ─▶ rocoto-wasm        transaction.*
   │       ▼
   │    rocoto-wasm ── IR ─▶ WASM modules, run in wasmtime
   ▼
 rocoto-storage ─ MVCC over fjall: versions, transactions, catalog
```

Errors in the first four categories (§14.3) are found before anything
runs, so a request that fails with one has changed nothing.

## Crates

| crate | role | depends on |
|---|---|---|
| `rocoto-ir` | Types, values, headings, the typed IR, error codes, the stack guard for walking trees | — |
| `rocoto-syntax` | Lexer, parser, AST with spans, printer | ir (for spans and codes only) |
| `rocoto-check` | Name resolution, type checking, AST ─▶ IR | ir, syntax |
| `rocoto-storage` | Key and value encodings, MVCC, the stored catalog | ir |
| `rocoto-wasm` | Compiles IR functions to WASM, and runs them under limits | ir |
| `rocoto-exec` | Lowers IR to DataFusion, sessions, constraints | ir, storage, wasm |
| `rocoto-server` | The Flight service, `rocotod` | all of the above |
| `rocoto-client` | The driver library, and the `rocoto` CLI and REPL | arrow-flight |
| `rocoto-reference` | A slow, obviously correct interpreter, for tests | ir, check |

Built so far: the Cargo workspace, and in `rocoto-ir`:

- source spans and names, and the qualified names, such as `app::users`,
  of what the catalog holds;
- the scalar types of §3.1, with decimal arithmetic's result types and
  the time types' precisions, and a value type for each;
- array and option types (§3.3, §3.5);
- declared types by name, with their definitions: a base type, or an
  enum's variants (§3.2);
- headings, sorted by name, and the tuple and relation types made from
  them, with their values: a tuple as its heading and a row of values in
  the heading's order, and a relation as its heading and a sorted set of
  rows.
- relvar definitions: a heading, its keys as sets of names, with the
  whole heading when none is declared, and its foreign keys (§9);
- the stack guard that every walk of a tree goes through, in any crate
  (`rocoto_ir::stack`, below);
- the first scalar expressions of the IR, each node typed (below).

And in `rocoto-storage`, the order-preserving key encoding of every
keyable value, with its strict decoder, the stored encoding of the rest,
and the keys and values of versions. The `Engine` trait that the store
sits behind, with `Fjall` on disk and `Memory` for tests. Snapshot
reads of committed tuples: one by its key, with a seek, and a whole
relvar, with one pass that skips versions too new or too old. The
store, with its format version and last commit, and transactions that
buffer writes, read through their buffer by key or by scan, and commit
with a check for write conflicts, and savepoints inside them.

And in `rocoto-syntax`, the lexer, and the parser and printer so far
for scripts of declarations (`let`, `const` and `type`, enums included, any of them `stored` and named by a path, with a relvar's keys and views), assignment and expressions: names, numbers,
strings, operators, fields, calls, indexing, tuples, the brace form,
blocks, `if`, `while`, `match`, `for`, `break`, `continue`, `return`, closures, `x is p`, and the clauses `where`, `rename`, `group … by`, `ungroup`, `order by … offset … limit` and `traverse`; for types, as in `let n: option<i32> = …`; and for patterns, as
in `s @ shipped | pending`. Each has a fuzz target.

And in `rocoto-check`, types as written resolved to IR types: the
built-in scalars with their arguments, headings, arrays, options, and
declared types by name, with each refusal's code and span. And a
script's type declarations, base types and enums, checked in order into
an in-memory catalog that bounds what following their names costs;
and relvar declarations, their keys and foreign keys, into it too. And
the first expressions: literals, each given the type expected where it
is written, or its default (§2). And constant declarations, whose
values the catalog keeps, and which share their names with relvars.

The client depends on nothing server-side: it speaks only the protocol
(§13), as a driver in any other language would.

## Front end

### Syntax

`rocoto-syntax` lexes and parses a script into an AST that keeps every
span, and can print an AST back as text. The AST is not the IR. Rocoto
has sugar (§7.3), punning, and names that mean nothing until they are
resolved, so the AST stays close to what was written. Printing then
parsing gives the same AST, and property tests check that.

The lexer gives tokens as a kind and a span, and never copies text.
Outside strings it needs no context: what an ordinary token is never
depends on what came before it. Inside a string, and for the `}` that
closes an interpolation, the lexer's stack decides (below). Two rules of §2 look as if they need context, and the parser
applies both, by checking that two tokens' spans touch. A `-` directly
before a literal is part of it where an operand begins (`-128`). A `?`
or `!` directly after a name is part of the name (`empty?`, `next!`),
while after a type `?` means `option` (`T?`). The lexer reads each byte
once and goes on after an error, so one pass reports every bad token.

Strings are where the lexer keeps state, since a string can hold code
(`"#{expr}"`) and that code can hold strings. It keeps a stack of the
strings and interpolations it is inside, and gives a string in pieces:
its opening quote, runs of text, escapes with the characters they
stand for, `#{`, the interpolation's ordinary tokens, `}`, and the
closing quote. The parser builds the value from the pieces without
reading an escape again. Interpolations nest at most 16 deep
(`MAX_INTERPOLATION_DEPTH`), so the stack is bounded. Raw strings and
raw bytes have no escapes or interpolation, so each is one token.

A quoted name, `` `Temp (°C)` ``, is one token too. The lexer refuses
the characters that could make two names look alike, and the name it
gives has its escapes read and is in Unicode's NFC, so the rest of the
pipeline compares names by their bytes and never meets an escape. The
NFC and general-category tables come from two `unicode-rs` crates, and a
test checks that both are on the same Unicode version. Comments and
strings refuse the bidi controls, which could make code display other
than it runs (Trojan Source), so a stored view reads as it runs.

The parser is hand-written, with precedence climbing for operators, and
looks at most three tokens ahead, but for one place. That is what
telling a tuple from a block takes (§5): the `{`, a name, which may end
in a `?` that the lexer leaves apart (§2), and the token after it. The
one place is the start of a statement, where whether `type` begins a
declaration or names a value is seen only after the name that follows
it, which can be a path of any length (§3.2): `type app::qty = i32`,
but `type order by { k }`. The lexer reads `>=` and
`??` whole, and after a type the parser splits them, as Rust's does `>>`:
`option<i32>= 1` closes the arguments, and `str??` is an option of an
option (§3.3). In the head of `if`, `while`, `match` and `for`, the parser keeps a flag
that a `{` ends the head (§6.1), so there it is no brace form and no
tuple, and after `is` a `{` after a path is no variant's named fields;
brackets clear the flag, and the printer writes parentheses by the same
rule. One table gives every
operator's level and grouping (§6.3), so the parser and the printer
can't disagree. The
printer writes the fewest parentheses that keep a tree's shape, so its
text is never deeper than the source the tree came from.
A tree may be at most 256 deep (`MAX_DEPTH`,
§6.3), and each node knows its depth as it is built, so a deep script
fails with `syntax.too_deep` rather than overflowing the stack. Every
later pass may then recurse on the tree without a check of its own. The
limit is on the tree, not on the parser's recursion, because `a + a + a`
or `a.b.c.d` deepens the tree without recursing. The parser counts its
recursion too, only to stop a deep script early.

The limit is the language's rule, the same in every build, but the
stack a level takes is not: measured, a pair of parentheses takes about
6 KiB in a debug build and 1 KiB in release, a nested call 10 KiB and
under 2 KiB, and the figures grow with the grammar. So every function that recurses on a tree goes through
`rocoto_ir::stack::guard`, which carries on in a new segment of stack
on the heap when under 128 KiB is left (`stacker`, as rustc does). A
script within the limit then never overflows, on any thread, and tests
parse, print and drop the deepest trees on threads of 32 to 128 KiB.
Dropping is a recursion too, through Rust's drop glue, so `Expr`, `Type`
and `Pattern` implement `Drop` to free their children inside the guard.
Later passes that recurse on the AST or IR use the same guard.

Types nest too, through tuple and relation attributes, arrays and
options, and the IR recurses down them. `rocoto_ir::types::Heading::new`
and `Element::new` refuse a type that nests more than 64 deep
(`MAX_TYPE_DEPTH`). Every nested type is built through them, so the
limit holds for types from the catalog as well as from scripts.

A declared type is only a name in another type, so these limits bound a
type as written, not as it would be with every name replaced by its
definition. Nothing in the IR makes that replacement: a walk over a type
stops at a name, and one that follows names to their definitions goes
through the catalog. So the checker, which adds definitions to the
catalog, bounds what following them can cost: a definition's depth and
size counting those of the definitions it names, each once for every
time it appears. The same two limits apply to that. Following names
always ends, since version 1 has no recursive types (§3.5): a type
cannot name itself, directly or through other types.

Depth does not bound the work, though. Headings, tuples and relations
share their parts through `Arc`s, so a value whose two attributes hold
the same smaller value doubles in size while barely adding to its
memory, and thirty such steps would make hashing or comparing it take
billions of steps. So types and values also record their *size*, the
work a walk over them does, counting each part every time it appears:

- text of every kind, names, `str` and `bytes`, counts 1, plus 1 for
  every complete 64 bytes, since a walk reads them all
  (`rocoto_ir::size`). Every other scalar counts 1, whatever it holds;
- a heading counts 1, and for each attribute its name's size and its
  type's. `Heading::new` refuses one past 2^16 (`MAX_TYPE_SIZE`);
- a tuple or relation counts its heading, and its values. Construction
  refuses one past 2^24 (`rocoto_ir::values::MAX_VALUE_SIZE`), about 16
  million scalars or 1 GiB of text.

These limit values held in memory: constants, nested relations and the
reference interpreter's. Relvars and query results stream as Arrow
batches, and never meet them.

### Checking

`rocoto-check` turns an AST into typed IR, in passes:

```text
AST ─▶ resolve names ─▶ check types ─▶ check privileges ─▶ bind params ─▶ IR
       use, namespace,   protocols,     §12.2             §13.1
       then std (§12.1)  generics,
                         bare calls
```

- **Names** are looked up through `use` first, then the current
  namespace, then the standard library. A stored object's names are
  resolved when it is declared, and stored as full paths, so a later
  declaration can't take one over (§9, §12.1).
- **Types:** every expression gets its type here. Calls resolve by
  argument type, then by expected type, otherwise they must be qualified.
  Protocol `impl`s are found here, so execution sees concrete functions.
  Desugaring happens here too. For example, `for` becomes `fold_until`
  (§3.8).
- **Parameters** take their types from where they are used. A request
  that leaves one without a type can run, but can't be prepared (§13.1).
- Everything a user can get wrong is caught here or in the syntax, with
  a code and spans. Execution reports only what happens at run time.

## The IR

`rocoto-ir` is what everything after the front end speaks. It is typed,
and its names are resolved, so nothing after it looks anything up by
text. It has three parts:

- **Relational expressions:** the operators of §7 over relvars,
  literals and views, with headings sorted.
- **Scalar expressions:** the operators and calls of §6, each call to
  one resolved function. An operator on built-in types is held as the
  operator, since its operands' types say which meaning it has, and one
  a protocol's `impl` gives is a call to that function. Every node
  carries its type, which the checker worked out. The IR checks only
  what holds of every tree: its depth, at most 256 as the parser's
  (`rocoto_ir::expr::MAX_EXPR_DEPTH`), and a tuple's heading. Cloning,
  comparing and dropping a tree go through the stack guard at each
  level. So far: literals, variables, constants, relvars, unary and
  binary operators, fields and tuples (`rocoto_ir::expr`).
- **Statements:** the bodies of functions and procedures (§10),
  assignments and updates (§8), transaction blocks (§11.1).

## Execution

DataFusion is the physical engine only. Its SQL frontend is never built
(`default-features = false`). `rocoto-exec` lowers IR to DataFusion's
logical plans, and enforces the relational model as it does:

- every plan's columns are unqualified, and named exactly after the
  heading's attributes;
- projection and union remove duplicates, because relations are sets;
- `join`, `=~` and `!~` are inner, semi and anti joins on all the common
  attributes. Set operators match columns by name, and use the distinct
  forms: DataFrame's `intersect` and `except` keep duplicates;
- every schema is non-nullable, and a null in any result is
  `system.internal`;
- stacked restrictions become one filter whose conjunction is a balanced
  tree: DataFusion's `push_down_filter` recurses once per filter, and a
  few dozen overflow a debug build's stack. DataFusion's
  `recursive_protection` feature stays on.

Relvars are read by a streaming `TableProvider`. It reads one storage
snapshot, fixed when the statement starts, so a statement that writes a
relvar it reads sees no change mid-way. Reading runs on a blocking
thread, because fjall's reads are synchronous. It sends batches through
a channel that holds two, so memory stays bounded and reading stops when
the consumer does. Restrictions on key attributes become key ranges.

### Values in Arrow

| Rocoto | Arrow |
|---|---|
| `bool`, integers, `f32`, `f64` | the same primitives |
| `decimal<p, s>` | `Decimal128(p, s)` to `p = 38`, then `Decimal256` |
| `str`, `bytes` | `Utf8`, `Binary` |
| `date` | `Date32`, days since 1970-01-01 |
| `time<p>` | `Time32` (`p` = 0, 3) or `Time64` (`p` = 6, 9), in `p`'s unit |
| `timestamp<p>` | `Timestamp`, in `p`'s unit, with zone `"UTC"` |
| `duration<p>` | `Duration`, in `p`'s unit |
| `uuid` | `FixedSizeBinary(16)`, with the `arrow.uuid` extension |
| tuple | `Struct`, its fields sorted by name |
| enum, `option`, `result` | a filled struct (below) |
| relation-valued attribute, array | to be decided |

**Enums are filled structs.** A tag, then one child for each variant
that has fields. The children of the variants not taken hold zero
values, not nulls:

```text
enum weapon { fists, crossbow(i64), rifle { caliber: f64, auto: bool } }

Struct {
  tag:    u8                                  0 fists, 1 crossbow, 2 rifle
  fields: Struct {
    crossbow: Struct { 0: i64 }               zeros unless tag = 1
    rifle:    Struct { caliber: f64, auto: bool }
  }
}
```

The spike tried this against Arrow's dense unions, structs with null
children, and nullable columns for `option`. Filled structs were the one
form that was correct with no special cases. Equality, hashing and
sorting compare field by field, tag first, which is exactly the derived
order (§4). A left join builds one with `named_struct` and `coalesce`.
The other forms failed in these ways:

- **Unions:** a join on a union key was planned as a cross join, with
  the key dropped, giving wrong answers with no error. Grouping was ~50x
  slower, and nothing builds a union from an expression.
- **Nullable options:** they're 2–4x faster, but `=` has to become
  `IS NOT DISTINCT FROM` and joins need `NullEqualsNull`. Written the plain
  way, each gave wrong answers. They also can't hold `some(none)`.

Flat columns, and nullable columns for a non-nested `option`, can come
later as optimisations, since only `rocoto-exec` sees the form. At the
client edge, a filled struct becomes the wire form (§13) without copying
values. The tag gets a dictionary of variant names, and the children get
null masks.

### Arithmetic

DataFusion's arithmetic doesn't follow §3.1 and §4 by itself. Lowering
adds what is missing:

- **Result types:** lowering casts every decimal result to the type the
  spec gives it. DataFusion picks its own, such as scale 6 for division.
- **Decimal precision:** Arrow checks only the integer under a decimal,
  not its precision. So `6e37 + 6e37` in `decimal<38, 0>` gives 39 digits
  with no error. A check runs after every decimal operation.
- **Decimal division truncates,** but casting down a scale rounds. The
  spec's result at `s = max(s1, s2)` is
  `cast(trunc(cast(a, decimal<p, s>) / b, s), decimal<p, s>)`. Widening
  the dividend first matters when the scales differ.
- **`sum` on decimals:** DataFusion's `Decimal128` sum wraps silently.
  Ours accumulates wider, and checks the precision at the end.
- **Floats:** division by zero, and any NaN, are `runtime` errors.
  `-0.0` becomes `0.0` before it is stored. Infinities are allowed.
- **Integers:** overflow is an error. Each operator's behaviour is
  checked, not assumed, and the differential tests check the results.
- **Times:** a `timestamp<p>` or `duration<p>` value is any `i64` count
  of its units, so its range is the `i64` range, and leaving it is an
  error, as integer overflow is. The check belongs to the arithmetic,
  with checked `i64` operations, not to the values. A `time<p>` must be
  before midnight, and its constructor checks that. Which operations
  times have, and conversions between precisions, are still open in
  §3.1, so none is built yet.

### Aggregates

`aggregate` implementations (§7.5) run through one generic adapter over
DataFusion's `GroupsAccumulator`. It holds every group's state in one
vector, indexed by group. The spike measured it within 1.4x of DataFusion's
own `avg`. One `Accumulator` per group was 75x slower at 100,000 groups.
State crosses partitions as one struct column.

### EXPLAIN

`explain` describes plans in relational terms, walking DataFusion's plan
trees, never printing them. DataFusion's text would be the one place its
internals reached users.

## Functions

A function whose body is a single expression is inlined into the plan
that calls it, so DataFusion optimises straight through it. Inlining has
limits on nesting, depth and the size it adds. An argument the body never
uses is still evaluated, so its errors still surface.

A body with loops or local state compiles to WASM in `rocoto-wasm`:

```text
run(n, start, buffers...) -> row     one call per Arrow batch
  for row in start..n:
    left = budget                    one step for the row
    load the row's arguments         str: offsets, then UTF-8 bytes
    body                             one step at each loop head;
                                     if left < 0: return row (not charged)
    store the result                 enum: tag, then fields
    budget = left                    charge the finished row
  return n
```

- **Code is generated from the IR** with `wasm-encoder`. A call costs
  ~17 ns, so calls are per batch, never per row. The spike's generated
  loops ran within 1.4x of hand-written WASM, and Collatz ran at about
  2x native Rust with every check on.
- **Panics are traps.** The generated code checks integer overflow,
  division by zero, float NaN and indexing (§14.1). It sets an error code
  in a global, then hits `unreachable`, and the host turns the code into
  the error. A range loop checks for a next value before stepping, so a
  range ending at `i64::MAX` ends.
- **A deterministic step budget** bounds every function in a constraint
  or a type's `where`. Batches and partitions reserve slices from one
  pool per statement, and return what they don't use. A row is charged
  only once it finishes. So the total charged doesn't depend on batching
  or parallelism, and a commit succeeds or fails the same way every time.
  The counter cost about 1% in the spike. Fuel, which the PoC used,
  cost 3.8 ns a row even on a one-line function.
- **A wall-clock timeout** bounds queries: wasmtime's epoch
  interruption, with a ticker thread. A statement can have both limits.
- **A fresh instance per batch,** with a memory cap, so nothing leaks
  between batches. Wasmtime's pooling allocator halves the cost of making
  one.
- **Copy only what a batch uses.** DataFusion's batches are slices that
  share their parent's buffers.
- A function's result for a row depends only on that row. That is what
  lets DataFusion treat it as immutable, and code compiled from pure
  Rocoto meets it by construction.

## Storage and MVCC

fjall is a plain ordered key-value store here, behind a trait (see
"Engines" below); its own transactions are not used. One keyspace holds
every version of every tuple:

```text
key   = relvar id: u64 BE │ the key's values, encoded │ !commit_ts: u64 BE
value = 0x00 (deleted) │ 0x01, then the non-key attributes, encoded
```

A version is never changed. An update writes a new one, and a delete
writes a *tombstone*, so when a tuple was deleted is the timestamp in
the tombstone's key. Flipping the timestamp sorts a tuple's newest
version first:

```text
key                     value                   meaning
s │ "S1" │ !9           00                      deleted at 9
s │ "S1" │ !7           01 "Smith" 30 London    updated at 7
s │ "S1" │ !3           01 "Smith" 20 London    inserted at 3
```

A reader at `read_ts` sees each tuple's newest version at or before it:
one seek to the tuple's key with `!read_ts`, and the first version from
there. At 8 that is status 30, and at 10 the tombstone, so no tuple.
A scan of a relvar is one pass over its prefix, taking each tuple's
first version at or before `read_ts` and skipping its others, judged by
the key's last eight bytes alone, so only the versions taken are
decoded. A scan ends at its first corrupt entry, since going on
could yield an older version of that tuple as if it were current.
Versions are written only at commit, so none in the store is
uncommitted, and no commit log is needed to decide visibility, unlike
Postgres's `xmin` and `xmax`.

**Key encodings** are order-preserving and prefix-free, so byte order is
value order, and no key is a prefix of another:

- `bool` is one byte, `00` or `01`.
- Integers are big-endian, with the sign bit flipped for signed types.
  Dates, times, timestamps and durations are their counts, encoded as
  `i32` (days) or `i64` (units).
- An `f32` or `f64` sets its sign bit when positive, and flips every bit
  when negative. `-0.0` is stored as `0.0`.
- A decimal is its unscaled integer, as a signed integer of 8 bytes when
  `p <= 18`, 16 when `p <= 38` and 32 above, so every value of one type
  has one width.
- Strings and bytes escape each `00` byte as `00 FF`, and end with `00 00`.
- A `uuid` is its 16 bytes.
- A tuple-valued attribute is its attributes' encodings, in its heading's
  order. A relation-valued attribute can't be part of a key.
- An enum is its tag byte, then the encodings of that variant's fields.
  Given the tag, the rest is a fixed sequence of types, so the key stays
  prefix-free and sorts in the derived order.

Keys are limited by the engine: 65,535 bytes for fjall, which stores a
key's length as a `u16`. A longer one is an error, when a key is made
and again when a batch is written.

Attributes outside the key use the same encodings, and add one for
relation-valued attributes, which keys can't hold: the count of tuples,
then each tuple in canonical order. Decoding requires that order
strictly, which keeps one encoding per value, and means a corrupt count
runs out of input instead of looping.

Decoding reads from disk, so it accepts only bytes that some value
encodes to. Anything else, such as a bad escape or the bits of NaN, is
an error rather than a panic, and every value has exactly one encoding.
Property tests check order, prefix-freedom, round trips and that rule
for every keyable type (`rocoto-storage/tests/key_encoding.rs`).

**Engines.** fjall is the dependency most at risk of being abandoned,
so it is kept replaceable, by RocksDB for instance. Everything above is
written against the `Engine` trait (`rocoto-storage/src/engine`), which
asks only that the store:

1. orders keys by their bytes;
2. scans forward from a key, within a prefix;
3. applies a batch of writes atomically, all or nothing after a crash;
4. makes a batch durable before acknowledging it.

It need not offer snapshots, transactions or conflict checks: versions
carry their commit timestamps, and readers skip any newer than theirs,
so a scan that sees later writes is harmless. Each engine also says how
long a key and a value it can store, and a batch with a key that is
empty or too long, or a value too long, is refused before the store
sees it, since fjall panics on them. One store writes to an engine at
a time, since it numbers commits itself: a second writer could stamp
versions at a timestamp a reader already reads at. `Fjall` is the engine on disk, and `Memory`, a
`BTreeMap`, is for tests; both pass the same conformance property tests
(`rocoto-storage/tests/engines.rs`). The transaction layer takes the
engine as a type parameter, not `dyn Engine`, so it is compiled for the
one engine it runs on, and the trait costs nothing at run time. Because
the stored bytes are our format, not the engine's, moving to another
engine would copy keys and values across unchanged.

**Transactions** use snapshot isolation to begin with. A transaction
reads at `read_ts`, the last commit when it began. Its writes are
buffered, and reads lay them over the snapshot. Scans stream committed
versions in key order, merged with the buffered writes. Commit runs under
a commit lock:

```text
1. conflict?   any written key has a version newer than read_ts
               ─▶ transaction.conflict
2. validate    every constraint, against the latest committed state
               plus this transaction's writes
3. write       every version at commit_ts = last + 1, in one fsynced batch
4. publish     last_committed = commit_ts
```

Step 1 is first committer wins: the later of two concurrent writers of
a key fails. Step 2 is what keeps database constraints true despite
write skew under snapshot isolation. Constraints are checked at commit
(§12.3); step 2 is built once there are constraints. Nested
transactions are savepoints, kept in the transaction's buffer (§11).
While one is open, each write logs what it replaced in the buffer, and
a rollback replays the log backwards to the savepoint's mark. Releasing
a savepoint, as committing a nested transaction does, keeps the log
while an enclosing savepoint might still roll back past it. What the
log keeps counts toward the write limit, and so does each open
savepoint's mark, so savepoints with no writes can't grow a transaction
without bound either.

A transaction's writes are held in memory until it commits, up to a
limit of 256 MiB, encoded, by default. That keeps every version in the
store committed, so readers need no commit log, at the cost of a large
transaction's memory. Writes are checked as they are made, against the
relvar's headings, the engine's limits and the transaction's, so a
commit fails only on a conflict or the engine. Every failure but the
engine's is found before anything is written; an engine that fails a
write may have kept the batch, so that commit's outcome is unknown.

The commit timestamp and the store's format version are kept under
relvar 0, which the catalog never gives out, in keys of nine bytes,
shorter than any version's. The last commit is written in each commit's
batch, so opening the store reads it back instead of scanning. If the
engine fails writing a batch, part of it may have been kept, so its
timestamp can't be reused: the store refuses every later commit until
it is reopened, as Postgres stops on a failed `fsync`.

**The catalog** is stored the same way, as system relvars, so a
declaration is transactional, and visible to the rest of its transaction.
A definition holds trees, such as expressions and types, which the tuple
encoding can't hold. So each entry is serialized in a compact versioned
format. The `sys` relvars users read (§12.4) are views computed from the
decoded definitions, so the format never shows.

**Format versions:** the store and every catalog entry carry a version.
A build refuses a store with a version it doesn't know, and will
migrate an older one when it opens it, once there is one.

## The wire protocol

Arrow Flight over gRPC. A handshake opens a session. A request carries a
script and its parameters (§13.1), and its results stream back one per
top-level statement, as record batches. Metadata gives each result's
kind (scalar, tuple, array, relation or `{}`) and its Rocoto type.
Enums use the tagged form of §13. An error carries its code, message,
spans, help, details, and which statement failed and what was undone
(§14.3).

Authentication comes before the server listens on anything but loopback
(§12).

## Testing

`CLAUDE.md` gives the rules. The design behind them:

- **The reference interpreter** (`rocoto-reference`) evaluates IR
  directly, over relations as sorted sets of tuples, with no planning, no
  batches and no parallelism. Differential tests generate a schema, data
  and queries, then run them through both. Results must match, and so
  must error codes. This is the main defence against the engine giving
  wrong answers with no error, which the spikes found DataFusion doing.
- **Property tests:** key encodings sort as their values do and are
  prefix-free; an AST prints and parses back to itself; the parser and
  checker never panic, and their spans fall inside the input.
- **Fuzzing:** the lexer and parser so far; then the checker, storage
  decoding, and Flight messages and batches. Runs nightly, each target
  from the corpus the last night left; finds become regression tests.
  `fuzz/` is a workspace of its own, since cargo-fuzz needs nightly and
  its dependencies have no place in rocotodb's.
- **Later, with serializable isolation:** random concurrent histories,
  checked for serializability as Elle does.

## Not decided yet

- Serializable isolation (SSI), and explicit locking.
- Replication: Raft with a single primary, and maybe an eventually
  consistent mode with several writers.
- How arrays and relation-valued attributes are held in Arrow.
- Garbage collection of old versions, and secondary indexes.
- QUIC transport.
- Everything the spec marks **Open** or **Deferred**.

## Shortcuts

Each one taken goes here, with a `Shortcut:` comment in the code where
it is.

- **Arrays, options and declared types can't be stored yet**
  (`rocoto-storage`, `DecodeError::NotYet`). The IR has their types but
  no values of them, so there is nothing yet to encode. They come with
  their values.
- **Some types can't be checked yet** (`rocoto-check`,
  `CheckErrorKind::NotYet`, `type.not_yet`): function types, shape
  spreads, type arguments to a declared type, and a constant as a type
  argument. Each is refused with what it is. So are type parameters, a
  `where`, a `default` and `derives` on a type declaration; a relvar's
  initial value (the relvar is still added), a view, and a `let` of `_`,
  of no type or of a type that isn't a relation; a constant whose value
  needs working out, as `1 + 1` does, which needs an evaluator; and every
  statement but a declaration of a type, relvar or constant.
- **Only literals are checked as expressions** (`rocoto_check::expr`):
  numbers, with the type expected or their default, `true` and `false`,
  strings without interpolation, and bytes. Anything else is
  `type.not_yet`. A type must match the one expected exactly, as no
  coercion (§3.6) is applied yet.
- **Stored objects may name ones that aren't** (§9): the catalog doesn't
  yet record which are stored, so a stored relvar's types and foreign
  keys aren't checked to be stored.
- **One in-memory catalog** (`rocoto_check::Catalog`): stored
  declarations and a script's own go in one, and a name is its path as
  written, with no namespaces or `use` (§12.1).
