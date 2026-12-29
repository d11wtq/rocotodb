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
An argument that the body never uses is still evaluated, as a real call
would evaluate it, so its errors (such as a failed type constraint) still
surface: inlining keeps it in an `After` node, which lowers to a function
that evaluates its arguments and returns only the body's value.
Inlining has limits on nesting, tree depth, its own recursion, and the
nodes and text it copies, so a hostile definition cannot exhaust memory or
the stack. Depth is checked while descending as well as on return. Size
limits count only what expansion adds, and are charged before each copy.

### WASM operators

A body that inlining cannot express, with loops or local state, can run as
a WASM module in wasmtime (`tbd-exec/src/wasm.rs`), wrapped as a DataFusion
function. The module is called once per Arrow batch, not once per row: the
host copies each argument's buffers into the module's memory (an INTEGER as
`n` i64s, a CHAR as Arrow's offsets and UTF-8 data), calls `run`, and reads
`n` results back. Each batch gets a fresh instance, with fuel (a step
budget) and a memory cap, so nothing leaks between batches and an endless
loop stops with an error.

Tutorial D declares one with Rel's form for foreign operators
(`examples/wasm.td`):

```text
OPERATOR STEPS (N INTEGER) RETURNS INTEGER WASM FOREIGN "(module ...)" END OPERATOR;
```

The catalog stores the module's source as the operator's body
(`OperatorBody::Wasm`), and the session compiles it at declaration, so a
module that misses the contract is refused there, with a span. The inliner
leaves calls of WASM operators in place, as it does built-ins'. Lowering
compiles each called operator once per process (`wasm::operator`, cached
by name, signature and source) and calls it as a DataFusion function. A
trap or running out of fuel fails the statement as `ExecError::Wasm`.

What it costs, from `cargo run --release -p tbd-exec --example wasm_bench`
(Apple M1 Pro, nanoseconds per row, 2^20 rows in batches of 8192):

| | native | per batch | reused instance | no fuel | epochs | per row |
|---|---|---|---|---|---|---|
| TWICE (2 * N + 1) | 1.7 | 9.6 | 5.7 | 1.9 | 2.5 | 18.5 |
| STEPS (Collatz loop) | 131 | 188 | 183 | 187 | 186 | 197 |

- **Per batch, not per row:** a call into WASM costs ~17 ns, so per-row
  calls cost more than the work in cheap functions. Per batch it is
  spread over 8192 rows.
- **Real work runs at ~1.4x native** (STEPS), whatever the limit.
- **A fresh instance per batch costs ~12 µs** (~1.5 ns a row at this batch
  size). Reusing instances (a pool) would save it, at the cost of state
  surviving between batches.
- **Fuel is expensive in tight loops** (~3.8 ns a row on TWICE). Epoch
  interruption, a timer that the code checks at loop heads, costs a sixth
  as much, but limits time rather than steps, so it is not deterministic.

Getting a fresh instance for each batch, four ways (µs for a one-row
batch, where the fixed cost shows; at 8192 rows they differ by under
1 ns a row):

|                                   | on demand | pooled | background | both |
|-----------------------------------|-----------|--------|------------|------|
| back to back                      | 11.6      | 7.0    | 13.3       | 5.0  |
| 200 µs apart                      | 13.0      | 9.0    | 5.6        | 6.5  |

"Pooled" is wasmtime's pooling allocator, which reserves memory and table
slots up front and wipes a slot when its instance is dropped. "Background"
builds instances ahead on one thread and drops used ones on another. A
one-row batch splits into instantiate 3.5 µs (pooled 1.2), use 3.1 µs
(mostly `alloc` growing memory) and drop 5.0 µs (pooled 2.8), so:

- **The pooling allocator halves the fixed cost** with no threads and the
  same isolation, but caps how many instances can exist at once and
  reserves address space for each slot, so it needs sizing per server.
- **Background threads take instantiate and drop off the batch's path**,
  leaving only the use, but only when the thread has had time to work
  ahead. Back to back, or on a busy server, the batch waits for it anyway.
  The total work is the same; it moves to other cores.
- These are macOS numbers. On Linux wasmtime resets pooled memory with
  copy-on-write mappings, which should be cheaper again.

So the per-batch interface is cheap enough. Next, if this holds up:
compile procedural Tutorial D to WASM on the server.

**PoC shortcuts:** INTEGER and CHAR arguments, INTEGER results only; the
modules are hand-written in the WASM text format, and stored as text; fuel
rather than epochs; the cache of compiled modules never shrinks; operators
stored before WASM bodies existed are read by hand-written compatibility
(`StoredOperator`), for want of a store format version. Fuel is per batch,
not per statement: a constraint that calls a WASM operator runs it on every
write, inside commit validation, so a slow one can delay every writer for
up to its fuel times its batches. Main needs a budget per statement (which
queries want too), or to keep WASM operators out of constraints.
Nothing checks that a module's result for a row depends only on that row
(the contract that lets DataFusion treat it as immutable): code compiled
from Tutorial D would meet it by construction, and an uploaded module
would be trusted to.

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

### User-defined types

A type has one possible representation (possrep): named components, each of
a built-in or user-defined type. Types are stored in the catalog (system
relvar 3). A type's selector shares the operators' namespace, so declaring
a type or an operator also writes a claim on its name (system relvar 4):
two transactions that take the same name conflict at commit. A type may
hold at most 1024 components counted through nested types, since each
type carries its components' definitions.

```
TYPE POINT POSSREP { X INTEGER, Y INTEGER };

VAR Shapes REAL RELATION { id INTEGER, at POINT } KEY { id };
INSERT Shapes RELATION { TUPLE { id 1, at POINT(1, 2) } };
EXTEND Shapes : { x := THE_X(at) }
```

The type's name is its selector, an operator that builds values from the
components in declaration order. `THE_X` reads component `X` of any type
that has one. Both go through the type checker like any call. Then
inlining turns them into `Possrep` and `Component` IR nodes, which the
parser never produces, and lowering turns those into DataFusion's
`named_struct` and `get_field`. So a value is an Arrow struct, and the
engine sees nothing but built-ins.

A type may have a constraint, a BOOLEAN expression over its components
that every value must satisfy:

```
TYPE RANGE POSSREP { LO INTEGER, HI INTEGER CONSTRAINT LO <= HI };
```

The selector is the only way to make a value, so it is the only place the
constraint is checked. Inlining expands the constraint over the
selector's arguments, as it expands an operator's body, and wraps the
value in a `Checked` node. Lowering turns that into a small DataFusion
function (`tbd-exec/src/check.rs`) that passes the value through, or fails
the statement with a type constraint violation if the condition is false
for any row.

Declarations name types (`ir::TypeName`), and the type checker resolves
the names. In storage, a value's encoding is its components' encodings in
order, so keys stay order-preserving and prefix-free.

**PoC shortcuts:**
- **Components are embedded:** a user-defined `ScalarType` carries its
  components, so storage and execution never look a type up. That holds
  only while types cannot be altered or dropped, and there is no
  `DROP TYPE`.
- **Possreps:** one per type.
- **Constraint checks:** the value is built even for rows that fail the
  check. Stored values are never re-checked, which is sound only while a
  type's constraint cannot change.
- **`THE_` resolution:** the type checker resolves `THE_` by argument type,
  a special case standing in for overloading.
- **Equality only:** values compare for equality, and nothing else: `<`,
  `MIN` and `MAX` are rejected until a type can define its own ordering.
- **Display:** the shell shows values in Arrow's struct format,
  `{X: 1, Y: 2}`, not as selector calls.

### Views

A view (virtual relvar) is a named relational expression:

```text
VAR BigOrders VIRTUAL (Orders WHERE total > 1000);
```

It shares the relvar namespace and the catalog entry (`RelvarDef.view`,
holding the expression), and is expanded in place wherever it is named:
lowering replaces it with its expression, so it always reflects the
statement's snapshot, a transaction's own writes included, and DataFusion
optimises through it. Constraints can use views.

A view refers only to relvars that existed before it, and nothing can be
dropped, so expansion always ends. But it can be deep or large (`V2 = V1
JOIN V1`, `V3 = V2 JOIN V2`, ...), so each view stores its expanded `Shape`
(depth and node count, scalars included), computed from the shapes of the
views it names when it is created. Each reference to a view counts one
level, since lowering takes a step to follow it, so a chain of plain aliases
(`V1 = V0`, `V2 = V1`, ...) is bounded too. The type checker refuses any
statement, or new view, whose expansion exceeds `MAX_DEPTH` or
`MAX_EXPANDED_SIZE`, without expanding anything.

Views will carry row- and attribute-level security: grant a view, not the
relvar under it, and evaluate the view with its owner's rights.

**PoC shortcuts:** views are read-only (Tutorial D allows updates that can
be translated into updates of the relvars underneath); a view's key is its
whole heading, not inferred from its expression; no privileges yet, so no
owner's rights either. The size bound counts operator calls as written;
their inlined bodies are bounded one expression at a time, not per
statement. And like the rest of the catalog there is no format version, so
an older binary would read a view as an empty base relvar.

## Execution (DataFusion)

DataFusion is used as a physical engine only (no SQL frontend; built with
`default-features = false`). Lowering enforces relational semantics:

- every plan's output columns are unqualified and named exactly after the
  heading's attributes;
- projection and union add `DISTINCT` (relations are sets);
- natural join, `MATCHING` and `NOT MATCHING` are inner, semi and anti joins
  on all common attributes; set operators align columns by name;
- schemas are non-nullable, and a null in any result is an internal error;
- consecutive restrictions, through views too, become one filter whose
  conjunction is a balanced tree: DataFusion's `push_down_filter` merges
  stacked filters by recursing once per filter, without stack protection,
  and a few dozen overflow a debug build's stack.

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

### EXPLAIN

`EXPLAIN expr;` prints three plans for a query: the logical plan as lowering
builds it (views expanded, `DISTINCT` added), the same plan after
DataFusion's optimizer, and the physical plan. `EXPLAIN ANALYZE expr;` also
runs the physical plan, throws the rows away, and prints it with each
operator's metrics (rows, time, bytes). Queries only: a write is not
explained. EXPLAIN and ANALYZE are reserved.

```text
EXPLAIN (BigOrders JOIN Users) { name };
```

shows, for example, that the join followed by a projection onto `Users`'
attributes becomes a semi join, and that the view's filter sits directly on
the `Orders` scan.

**PoC shortcut:** the plans are DataFusion's own text, the one place its
internals reach users. Main should describe plans in relational terms,
walking DataFusion's plan trees (`LogicalPlan` is an enum; each
`ExecutionPlan` node has `children()`, `metrics()` and a concrete type to
downcast to) rather than printing them.

## Sum types in the engine (spike)

Rocoto has enums and `option<T>` (`docs/rocoto.md` §3.2, §3.5), and the
PoC has neither. `cargo run -p tbd-exec --example sum_types` checks how
DataFusion 56 handles each way of holding them in a column. The enum under
test is `enum { fists, crossbow(i64), rifle { caliber: f64, auto: bool } }`:

```text
union    Arrow dense union, one child per variant
tagged   Struct{ tag: u8, crossbow: Struct{0}?, rifle: Struct{..}? }
         where the children of the variants not taken are null
filled   the same struct, but those children hold zero values, so
         nothing in it is null
nullable (option<T> only) a nullable T column, none = Arrow null
flat     filled's fields as separate top-level columns (timings only)
```

| | union | tagged | filled | nullable |
|---|---|---|---|---|
| variant test, field read, `=` with a literal or column | ok | ok | ok | `=` wrong, see below |
| distinct, group by, union, intersect, except, semi/anti join | ok | ok | ok | ok |
| inner join on the attribute | **wrong** | ok | ok | needs `NullEqualsNull` |
| order by gives the derived order | ok | ok | ok | ok (nulls first) |
| left join can build the value | **no** | ok | ok | ok |
| Arrow IPC (Flight) round trip | ok | ok | ok | ok |

- **Unions are out for the engine.** DataFusion's `can_hash` does not
  list `Union`, and a join on a union key is planned as a plain cross
  join, with the key dropped. It gives wrong answers with no error.
  Nothing builds a union value from an expression, so a left join cannot
  produce `none`/`some(..)` without a UDF. They are also ~50x slower to
  group (below). They are not the wire form either: `docs/rocoto.md` §13
  sends the tagged struct, with `kind` dictionary-encoded as the variant's
  name and the variants' children, under `fields`, null where not taken.
- **Filled structs work with plain operators.** Equality, hashing and
  sorting compare a struct field by field, tag first, which is exactly
  the derived order: variants in declaration order, then fields. A left
  join builds the value with `named_struct` and `coalesce`. With no nulls
  anywhere, the PoC's rule that a null in a result is an internal error
  still holds. Tagged structs passed too, but nulls inside a value are a
  standing risk for no gain.
- **Nullable options are fastest but need rewriting.** `=` must lower to
  `IS NOT DISTINCT FROM`, `= none` to `IS NULL`, and joins must pass
  `NullEqualsNull`; each of these gave wrong answers when written the
  plain way. They also cannot hold `some(none)`, so nested options need
  another form anyway.
- **Recursive types** (`tree<T>`) cannot be any of these, because Arrow
  schemas are finite, so the spec defers them past version 1 (§3.5). If
  they come back, the storage key encoding below, held as a `Binary`
  column, would hash, compare and sort correctly; reading fields would
  need UDFs.
- **Field names inside the struct are the engine's own.** The probe names
  the tag `tag` beside one child per variant, which a variant called
  `tag` would clash with. Main should name the children by position, or
  nest them as the wire form does, so no variant name is special.

Rough timings for `option<i64>`, 4M rows in 8192-row batches, against a
100-row table for the join (`BENCH=1`, release, Apple M1 Pro, ms):

| | group by | join | distinct |
|---|---|---|---|
| union | 652 | 460 (wrong) | 644 |
| filled | 14.2 | 48.3 | 13.1 |
| flat | 7.6 | 31.7 | 6.6 |
| nullable | 3.9 | 33.3 | 2.8 |

Structs go through DataFusion's row format, which costs 2-4x over flat
primitive columns. Flat keeps filled's meaning (no nulls, the same
order) at about nullable's join speed, but lowering must then treat one
attribute as several columns.

**Storage keys** for enums follow the existing scheme: the variant's tag
byte (declaration order), then its fields in their own encodings. Given
the tag, the rest is a fixed sequence of types, so the key is
prefix-free, and bytes compare tag first, then fields: the derived
order. The probe checks both over every pair of sample values, for
`weapon` and `option<weapon>`. That includes an order-preserving `f64`
key (flip the sign bit of a positive, every bit of a negative), which the
PoC lacks, with `-0.0` stored as `0.0` (§4).

**For main:** hold enums and options as filled structs everywhere at
first, because they are correct with no special cases. Flat columns, and
nullable columns for a non-nested `option`, are optimisations that
lowering can add later, since only `tbd-exec` sees the representation.
At the client edge, a filled struct becomes the wire form by giving its
tag a dictionary of variant names, nesting its children under `fields`
and giving them null masks, with no values copied.

**PoC shortcut:** the probe builds DataFusion plans directly, not
through the language or storage, and its key encoding is a copy for
testing, not in `tbd-storage`.

## Decimals up to precision 76 (spike)

`cargo run -p tbd-exec --example decimals` runs the same checks on
`decimal<20, 2>` and `decimal<60, 2>`, that is on Arrow's `Decimal128`
and `Decimal256`, against the rules of `docs/rocoto.md` §3.1.

- **Both widths behave the same.** Arithmetic, comparison, widening,
  `round` (half away from zero), `abs`, `sum`, `avg`, `min`, `max`,
  grouping, distinct, ordering, joins, casts and IPC all work on
  `Decimal256` exactly as on `Decimal128`. The spec's cap of 76 stands.
- **Result types differ from the spec's.** For example, DataFusion's
  `a * b` is `decimal<p1 + p2 + 1, s1 + s2>` and its division keeps
  scale 6. Lowering casts every result to the spec's type.
- **A cast to a smaller scale rounds**, but the spec's division
  truncates. DataFusion's division itself truncates, at a scale of its
  own choosing, and `trunc(x, s)` keeps the decimal type. So the spec's
  result, at scale `s = max(s1, s2)`, is
  `cast(trunc(cast(a, decimal<p, s>) / b, s), decimal<p, s>)`, with
  built-in functions only. Widening the dividend to `s` first matters
  when the scales differ: `1 / 3.000000` (scales 0 and 6) divides at
  scale 4 in DataFusion, giving `0.3333`, and no later `trunc` or cast
  can bring back the digits the spec's `0.333333` needs.
- **Overflow past the precision is not caught.** `6e37 + 6e37` in
  `decimal<38, 0>` gives a 39-digit value with no error, because Arrow
  checks only the integer that holds it (i128 or i256), not the
  precision. Lowering needs a check after decimal arithmetic: a small UDF
  over Arrow's `validate_decimal_precision`.
- **`sum` on `Decimal128` wraps silently.** Five values of `6e37` sum to
  a negative number. Main needs its own decimal `sum`, accumulating
  wider and checking the precision at the end, which the `aggregate`
  adapter below can provide.
- Division by zero, and overflow past the integer, are errors already.

## The aggregate protocol (spike)

`cargo run -p tbd-exec --example aggregates` runs Rocoto's `mean`
(`docs/rocoto.md` §7.5) as a DataFusion aggregate. Its four functions,
`init`, `step`, `merge` and `finish`, are plain Rust here, standing in
for compiled Rocoto. Its state, the tuple `{ total, n }`, crosses
partitions as one struct column. Its result, `f64?`, is a filled
struct.

- **Two adapters**, and both are generic over any implementation of the
  protocol. `Accumulator` holds one state, and DataFusion makes one for
  every group. `GroupsAccumulator` holds every group's state in one
  `Vec`, indexed by group, and turns a row into a state with
  `step(init(), v)` when DataFusion skips partial aggregation.
- **Parallel, and correct.** Over 8 partitions, `merge` runs once per
  group per partition, and every group's mean matches the expected one,
  for 1, 10 and 50,000 groups. An empty relation gives `none`.
- **Use `GroupsAccumulator`.** 4M rows over 8 partitions, release, Apple
  M1 Pro, ms:

  | groups | `Accumulator` | `GroupsAccumulator` | built-in `avg` |
  |---|---|---|---|
  | 1 | 3.9 | 4.0 | 4.2 |
  | 1,000 | 9.4 | 2.6 | 2.9 |
  | 100,000 | 857 | 16.4 | 11.7 |

  One boxed accumulator per group costs 75x at 100,000 groups. The
  grouped adapter is within 1.4x of DataFusion's own `avg`, which leaves
  the cost of the user's `step` itself, compiled or in WASM, as the thing
  that matters.

**PoC shortcuts:** both probes build DataFusion plans directly; the
aggregate's functions are Rust, not compiled Rocoto; `FILTER` clauses
are not supported by the adapter.

## Compiling functions to WASM (spike)

`cargo run -p tbd-exec --example wasm_compile` compiles a small typed IR,
standing in for type-checked Rocoto, to WASM with `wasm-encoder`, and
runs it once per Arrow batch. The IR has `i64`, `f64`, `bool` and `str`
values, locals, `while`, `for` over a range with a step, `if`, `break`,
`continue` and `return`. Results can be `option<i64>`, as the filled
struct chosen above. Each function compiles to one exported
`run(n, start, buffers...) -> row`:

```text
for row in start..n:
  left = budget                      one step for the row
  load the row's arguments           str: offsets + UTF-8 bytes
  body                               one step at every loop head;
                                     if left < 0: return row (uncharged)
  store the row's result             option: tag byte + value
  budget = left                      commit: charge the finished row
return n
```

- **It works.** Collatz steps, a vowel count over strings, a smallest
  factor returning `i64?` (early `return`, `break`, `.step(2)`), a
  harmonic sum in `f64`, and a `continue`/`and` mix all match native
  Rust. That includes `str` arrays sliced the way DataFusion slices
  them.
- **Panics are traps.** Checked `+`, `-` and `*` (§3.1), division by
  zero, `MIN / -1` and an out-of-range byte index each set an error code
  in a global, then hit `unreachable`. The host maps the code to a
  Rocoto panic. WASM floats don't trap, so §4's rules are generated
  too. Dividing by `0.0` or `-0.0` (one `f64.eq`) panics, and so does
  any NaN result, such as `inf - inf` (`x != x`). Infinities pass.
- **A range loop tests for a next value before stepping.** `v + step`
  wraps on a range ending at `i64::MAX`, so the loop exits when
  `(last - v) as u64 < step` instead. The subtraction can't overflow
  while `v` is in the range.
- **The step budget is per statement, and deterministic.** Batches and
  partitions reserve slices of the budget from one shared pool. They
  return what they don't use. A row is charged only when it completes,
  and `run` returns the index of the row that ran out. The host then asks
  for a bigger slice. It fails only when the row has had everything left
  with nothing else outstanding. So the total charged is the sum over
  rows, the same over 1 or 8 partitions, and 8192-, 100- or 7-row
  batches. A budget equal to that total passes in every layout, and one
  less fails in every layout. That's what makes it fit for constraints:
  a commit succeeds or fails the same way whatever the parallelism.
- **The timeout is epochs.** A ticker thread advances the engine's epoch
  every millisecond, and each store's deadline is the statement's
  remaining time. An endless loop stopped 75 ms into a 50 ms timeout.
  The ticker period sets the precision, and it doesn't need to be finer.
  It's for queries, where a wall clock is what users want, and it's
  not deterministic.
- **The counter is cheap; fuel was not.** 200k rows in 8192-row batches,
  release, Apple M1 Pro, ns a row:

  | | `steps` (Collatz) | `vowels` (20–50 byte strs) |
  |---|---|---|
  | native Rust | 116 | 19 |
  | WASM, no checks | 177 | 86 |
  | + overflow checks | 222 | 87 |
  | + epochs | 222 | 86 |
  | + step budget | 224 | 88 |
  | + both | 228 | 101 |

  The step counter costs about 1% here, against fuel's 3.8 ns a row on
  `TWICE` in the PoC. It is a local decrement and compare at each loop
  head, and the budget is written back only once per row. Overflow
  checks cost 25% on multiply-heavy code: `*` checks by dividing back.
  An `i64.mul_wide_s` (wide arithmetic) or a 128-bit multiply would be
  cheaper. An empty generated loop runs at 0.46 ns an iteration,
  against 0.34 ns hand-written, so the codegen isn't the gap. `vowels`
  against native is per-byte bounds checks and loads, plus a fixed
  ~5 ns a row for the instance, the layout and the copies.
- **Copy only what a slice uses.** DataFusion's batches are slices that
  share their parent's buffers. Copying a `str` array's whole data
  buffer made `vowels` cost 170 ns a row, rather than 86.

**For main:** generate code from the checked IR. Use one module per
function, or per statement, and one `run` per batch. Use the step
counter with a shared pool for constraints and `where`s, and epochs for
query timeouts; a statement can have both. Ditch fuel.

**PoC shortcuts:** the IR is hand-built, not lowered from Rocoto; one
function per module, no calls between functions; strings are read as
bytes only; arguments are copied into WASM memory rather than mapped;
instances are not pooled; the slice size doubles without limit; and the
error of the first failing partition wins without a rule for which.

## Storage and MVCC

fjall is used as a plain ordered KV store; we do not use its transactional
databases. One keyspace, `data`, holds every version of every tuple:

```
key   = relvar_id u64 BE | order-preserving, prefix-free key encoding | !commit_ts u64 BE
value = 0x00 (tombstone) | 0x01 ++ encoded tuple
```

The catalog is stored in the same layout, as system relvars: 0 holds
relvars (views included), 1 constraints, 2 operators, 3 types and 4
operator-name claims. So DDL is transactional and visible to later
statements in the same transaction. Each entry is keyed by name, and its
value is the definition serialized with serde.

**PoC shortcut:** catalog values are JSON. Definitions hold trees
(expressions, nested types), which the tuple encoding cannot, so serialized
structs are a reasonable production choice too, in a compact format such as
bincode. Queryable catalog relvars would be views computed from the decoded
definitions, so the format never shows.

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
are no secondary indexes; each relvar has only one key. Stores carry no
format version, so nothing stops an older build opening a newer store, or
handles a store written by an older build. Two known cases: an older build
can declare an operator under an existing type's name, which then shadows
its selector; and an operator named `THE_X` from before user types shadows
the `THE_X` component operator. New reserved words (`TYPE`, `POSSREP`) can
also make an existing relvar of that name unreachable, as there are no
quoted identifiers. On main: a format version that older builds refuse,
migrations on upgrade, and quoted identifiers.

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
  attributes, multiple assignment, `RATIONAL`.
