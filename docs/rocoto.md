<!--
SPDX-License-Identifier: MIT OR Apache-2.0
Copyright (c) 2026 The rocotodb authors
-->

# Rocoto language: draft specification

Status: **draft**. Rocoto is the query and programming language for rocotodb. It
replaces the PoC's Tutorial D frontend. It follows the relational model as
*The Third Manifesto* describes it, and borrows syntax from Rust where that
helps. It is not a superset of Rust.

Each section states the rules decided so far. **Open:** marks a question that
is not decided yet. **Proposal:** marks a suggestion that is not agreed yet.
**Deferred:** marks something left for after version 1, which the language
must be able to add without changing what is already decided.

## 1. Principles

- **The relational model.** There are no nulls. Relations are sets of tuples.
  Attributes are unordered and identified by name. Every relvar has at least
  one key.
- **Static types.** Every expression has a type known before it runs. The
  types include algebraic data types (enums) and exhaustive pattern matching.
- **One language.** Anything valid in a query is valid in the language, and
  the reverse. A script, a function body and an interactive session use the
  same syntax.
- **Composition.** Relational operators take relations and return relations,
  so queries nest freely. A query is an expression, not a special statement.
- **Purity in queries.** Code that runs inside a query, a view or a
  constraint cannot change the database (§10).

## 2. Lexical structure

- **Identifiers** are written in `snake_case`, with two exceptions: type
  and shape parameters are written in `UpperCamelCase`, usually one letter
  (`T`, `S`), and constants in `UPPER_SNAKE_CASE` (`MAX_MARK`, `DEE`). A
  name may end in `?` by
  convention for a predicate (`empty?`). A name ending in `!` marks a
  procedure (§10), and that ending is enforced.
- A bare identifier is made of ASCII letters, digits and `_`, and does
  not begin with a digit. Other letters are kept out of bare names, so
  that two names that look the same, such as one with a Cyrillic `а` for
  a Latin `a`, can't be different names in ordinary code. `_` alone is
  not a name: it is the pattern that matches anything (§6.2).
- **Quoted names:** any other name is written in backticks:
  `` `unit price` ``, `` `Temp (°C)` ``, `` `CO₂` ``, or `` `type` `` for a
  name that is also a keyword. The backticks mark the name as out of the
  ordinary, so it may hold almost any text (below). They are not part of
  the name: `` `sno` `` is `sno`. A quoted name is always a name, never a
  keyword, so `` `_` `` is a name too. Labels and parameters (below)
  have bare names only.
- **Strings** use double quotes. `"#{expr}"` interpolates a value. See
  "Literals" below, for strings and for numbers and bytes.
- **Labels** are written `'name`, as in Rust (§11). A single quote is used
  for nothing else: Rocoto has no character type, so a string is never
  single-quoted.
- **Comments** are written `// ...`.
- **Parameters** are written `$name` (§13.1).
- **Ranges** are written `a..b`, or `a..<b` to leave out the end (§3.7).

**Out of scope for now:** regex literals. A `/pattern/` form would make the
lexer depend on context: after a value, `/` means division, and `//` would
be both an empty pattern and the start of a comment. A prefixed string such
as `re"pattern"` would have neither problem, and still marks the value as a
regex and not a string.

#### Quoted names

A quoted name is how a result gets the column titles people read, so it
takes the symbols those use: `` `Unit price` ``, `` `Temp (°C)` ``,
`` `m²` ``. There is no separate display label to learn. A final rename
gives the titles: ``r rename { temp -> `Temp (°C)` }``.

- A quoted name holds any characters but these, each of which would let
  two names look the same, or text look other than it reads:

  | Refused | Why |
  |---|---|
  | control characters (Unicode `Cc`), line breaks included | invisible, and a name is one line |
  | format characters (`Cf`), such as the bidi controls and U+200B ZERO WIDTH SPACE, except U+200C and U+200D | invisible; the two joiners are needed by some scripts and by emoji sequences |
  | spaces other than U+0020, and line and paragraph separators (`Zs`, `Zl`, `Zp`) | they look like a plain space |
  | a space at the start or the end | it can't be seen |
  | code points not yet assigned by Unicode | their normalization could change once they are |

- `` \` `` is a backtick in the name, and `\\` a backslash:
  `` `the \`best\` one` ``. Any other backslash is an error,
  `syntax.invalid_escape`, as in a string, so escapes can be added later
  without changing what a name already means.
- A quoted name is not empty: ``` `` ``` is an error.
- A quoted name is normalized to Unicode's NFC as it is read, so `é` is
  one name however it was typed: as one code point, or as `e` and a
  combining accent. NFC, not NFKC, so `m²` stays `m²` and is not `m2`.
- A name, bare or quoted, is at most 255 bytes once its escapes are
  read and it is normalized.
- A `?` or `!` directly after the closing backtick is not joined to the
  name, as it is after a bare one (the first rule of §2). A quoted name
  ends in `?` or `!` by having it inside the backticks: `` `ready?` ``.
- The errors are `syntax.invalid_name`, which says which character was
  refused, `syntax.invalid_escape`, `syntax.name_too_long` and
  `syntax.unterminated_name`.

The bidi controls are refused in comments and in strings too, where Trojan
Source attacks (CVE-2021-42574) hide them, so that code under review reads
as it runs. They are the nine that rustc refuses: U+202A to U+202E (the
embeddings, overrides and their pop) and U+2066 to U+2069 (the isolates
and theirs). A string can still hold them written as escapes, such as
`"\u{202E}"`, for right-to-left text. A raw string has no escapes, so it
cannot hold them. The error is `syntax.bidi_control`. It covers the
control in a string, and the whole comment or raw string otherwise.

### Keywords

**Reserved** words start statements or expressions:

```
let const fn if else match for while break continue return where is
insert update delete drop alter and or not protocol impl self
grant revoke use ref true false
```

**Contextual** words are special only in one position. Elsewhere they can be
used as names:

```
stored virtual key foreign in by of order limit offset group ungroup
rename traverse except join compose union intersect transaction begin
commit rollback tuple relation shape type constraint default desc asc as
left full derives has set cascade namespace role owner database roles
with enum
```

### Literals

Numbers are written as in Rust, and strings as in Ruby, which has the same
`#{}` interpolation.

**Booleans:** `true` and `false` are `bool`'s two values (§3.1). They are
reserved words, so they mean the same everywhere and need no expected
type: `let done = true;` makes a `bool`. No name can hide them. A field,
variable or variant with one of these names is quoted: `` `true` ``.

**Integers:** `42`, `1_000_000`, `0xff`, `0o17`, `0b1010`. An underscore
may sit between any two digits.

- A literal takes the type it is expected to have, as a decimal literal
  does (§3.1). It is an error if its value does not fit that type, so `300`
  where a `u8` is expected is a type error, not a run-time one.
- There are no suffixes such as Rust's `5u8`. Where nothing gives a type,
  as in `let n = 5;`, an integer literal is an `i64`, and `i32::from(5)`
  asks for another.
- An integer literal also fits an expected decimal type, or a float type
  when the float holds its value exactly.
- Where an operand begins, a `-` written directly before a literal is
  part of it. So `-128` is an `i8`, though `128` alone is not. A `-` after
  an operand subtracts: `5-2` and `n -2` are subtractions, not `5` or `n`
  followed by `-2`.

**Numbers with a point or an exponent:** `12.50`, `0.5`, `2.5e-3`, `1e6`.
There must be a digit on each side of the point.

- With a point and no exponent, a literal is exact. Where nothing gives a
  type it is the decimal its digits spell: `12.50` is a
  `decimal<4, 2>`, so money written out stays exact.
- With an exponent, a literal is a float, and an `f64` where nothing gives
  a type.
- Either kind may take an expected float type. It is rounded to the
  nearest float, as in Rust, because few decimal fractions are exact in
  binary.

**Strings:** `"…"`. A string may span lines. These are its escapes:

| Escape | Means |
|---|---|
| `\n`, `\r`, `\t`, `\0` | newline, carriage return, tab, the zero character |
| `\\`, `\"` | a backslash, a double quote |
| `\#` | a `#`, so that `"\#{x}"` is the text `#{x}`, not an interpolation |
| `\u{1F600}` | the character with that code point: 1 to 6 hex digits, and not a surrogate |

Any other backslash is a lexical error. `#{expr}` interpolates the value of
`expr`.

**Raw strings:** `r"…"`, as in Rust. They have no escapes and no
interpolation, so `r"C:\temp"` is seven characters. To put a `"` in one,
put the same number of `#`s on each side: `r#"a "quoted" word"#`.

**Bytes:** `b"…"`, as in Rust, and `br"…"` raw. Their characters must be
ASCII. They take the escapes of strings except `\u` and `\#`, and add
`\x7f`, one byte by its two hex digits. There is no interpolation.

## 3. Types

### 3.1 Built-in scalar types

| Type | Notes |
|---|---|
| `bool` | Built in as ``enum { `false`, `true` }`` (§3.2), deriving `ordered`, so `false < true`. Its variants are written `true` and `false` (§2), or in full as ``bool::`true` ``. A `match` on one is checked like any other. It is stored and sent as Arrow's `Boolean`, not in the tagged form of other enums (§13). |
| `i8 i16 i32 i64`, `u8 u16 u32 u64` | |
| `f32 f64` | NaN is excluded; see §4. |
| `decimal<p, s>` | Exact decimals, for money. See below. |
| `str` | UTF-8 text. |
| `bytes` | |
| `date`, `time<p>`, `timestamp<p>`, `duration<p>` | See "Times" below. |
| `uuid` | Stored as 16 bytes, not as text: Arrow's `FixedSizeBinary(16)`, with its canonical `arrow.uuid` extension type. Written `uuid("…")`, and ordered by its bytes. |

`f128` is dropped, because Arrow has no 128-bit float.

#### Decimals

`decimal<p, s>` holds numbers of up to `p` digits, `s` of them after the
point: `decimal<12, 2>` holds up to `9999999999.99`. `p` and `s` are const
parameters (§3.5), so `decimal<10, 2>` and `decimal<12, 2>` are different
types.

- `p` is from 1 to 76, and `s` from 0 to `p`. Precision up to 38 is stored
  as Arrow's `Decimal128`, and above that as `Decimal256`.
- A literal such as `12.50` takes the expected type. It is an error if it
  needs more digits than that type has.
- Addition, subtraction and multiplication give a result type that holds
  the exact result, as in SQL:

  | Operation | Result scale | Result precision |
  |---|---|---|
  | `a + b`, `a - b` | `max(s1, s2)` | `max(p1 - s1, p2 - s2) + max(s1, s2) + 1` |
  | `a * b` | `s1 + s2` | `p1 + p2` |
  | `a / b` | `max(s1, s2)` | `(p1 - s1) + s2 + max(s1, s2)` |
  | `sum` | `s` | `p + 10` |

  The scale never shrinks, so no digits are lost silently. A precision
  above 76 is capped at 76, and a result that does not fit is a run-time
  error, as integer overflow is. A result whose scale would be above 76,
  as for `decimal<40, 40> * decimal<40, 40>`, is a type error: round an
  operand first.
- `x.round(2)` gives scale 2, rounding half away from zero. Its argument
  must be a constant, because it decides the result type.
- Widening, to a type with at least as many digits before and after the
  point, is lossless, so it is one of the standard library's coercions
  (§3.6). `decimal<10, 2>` and `decimal<12, 4>` can then be
  compared and added.
- Division keeps the larger of the two scales and truncates toward zero, as
  integer division does: `decimal<4, 2>` `1.00 / 3.00` is `0.33`. Integer
  division is then the case where both scales are 0, so `1 / 3` is `0` and
  `-7 / 2` is `-3`. The result is deterministic. For more digits, widen an
  operand first, as in `decimal<12, 6>::from(a) / b`. `round` can only
  remove digits, not recover them. Division by zero is an error.

#### Times

- `date` is a calendar day, with no time of day and no zone.
- `timestamp<p>` is an instant: a point on the timeline, stored as UTC.
  No zone is stored with it, so two timestamps are equal exactly when
  they are the same instant, wherever they were written. This is what
  Postgres's `timestamptz` holds; Postgres's plain `timestamp` is the
  wall-clock type deferred below.
- `time<p>` is a time of day, from midnight up to but not including the
  next midnight, with no zone. There are no leap seconds.
- `duration<p>` is an exact length of time, which can be negative. It
  is a count of seconds and fractions of one, not of calendar units:
  "one month" or "one day" across a daylight-saving change are not
  durations.

The const parameter `p` is the precision: how many digits after the
second a value keeps. It is 0, 3, 6 or 9, that is seconds, milliseconds,
microseconds or nanoseconds. These are the units Arrow stores; any
other `p` is a type error. **`p` defaults to 6**, so `timestamp` is
`timestamp<6>`, microseconds, as in Postgres (§3.5).

- A `timestamp<9>` is a signed 64-bit count of nanoseconds since
  1970-01-01T00:00:00Z, so it reaches only from
  1677-09-21T00:12:43.145224192Z to 2262-04-11T23:47:16.854775807Z,
  both included. A value outside that range is an error, as integer
  overflow is. The other precisions reach far past any
  date in use.
- Showing a timestamp in a time zone is an explicit conversion, for
  display. It is not part of the type, and there is no session zone that
  changes what a value means.
- **Deferred:**
  - A wall-clock timestamp, with no zone: "9am", wherever it is read.
  - A zoned timestamp that keeps its zone with each value, as Java's
    `ZonedDateTime` does. Arrow stores a zone per column, not per value,
    so this would be a struct of an instant and a zone name, which costs
    space in every value. That is why it is not the default.
  - Calendar periods, such as "one month", which a `duration` cannot
    hold. Notes for when they come up:
    - A `period` would hold months and days, written in ISO 8601's date
      part: `period("P1Y2M10D")`, or `months(3)`. A year is 12 months.
    - Two periods are equal exactly when their months and their days
      are, so `P12M` is `P1Y` but `P1M` is not `P30D`. That keeps `=` an
      equivalence. Postgres's `interval` instead treats a month as 30 days
      when comparing, so two intervals it calls equal can give different
      dates when added to one. Periods are not ordered.
    - `date + period` needs no zone. It adds the months, then the days,
      and a day past the end of a month becomes its last day:
      2026-01-31 plus `P1M` is 2026-02-28.
    - `timestamp + period` needs a time zone, because a month later in
      London may be a different number of hours away. It comes with zones
      (below).
    - A period might also carry an exact part, as ISO 8601's `P1MT12H`
      and JavaScript's `Temporal.Duration` do, so that one stored value
      can say "a month and twelve hours". The parts would apply in order,
      months, days, then the exact time, which is also what
      `t + months(1) + hours(12)` does. This would be `period` with a
      precision, not a third type.
  - Conversions that need a time zone: the date or the time of day of a
    timestamp in a zone, and showing one in a zone. They need the time
    zone database, which is a question for the standard library.
  - Text formats other than the ones below.

**Writing times.** Each time type has a text form, from ISO 8601. Its
constructor takes the text, as `uuid("…")` does, and a value prints as it.
A literal string is checked at compile time, and any other string at run
time.

| Type | Constructor | Text form |
|---|---|---|
| `date` | `date("2026-12-30")` | `YYYY-MM-DD` |
| `time<p>` | `time("12:30:05.250")` | `HH:MM:SS`, then `p` digits after a point |
| `timestamp<p>` | `timestamp("2026-12-30T12:30:05Z")` | a date, `T`, a time, then `Z` |
| `duration<p>` | `duration("PT1H30M")` | `PT`, then hours, minutes and seconds |

- The precision comes from the expected type, as a decimal literal's does,
  and is 6 where nothing gives one. Text with more digits after the second
  than `p` allows is an error, as `"12:30:05.1234"` is for a `time<3>`.
  Fewer digits are filled with zeros.
- A timestamp's text must end with an offset: `Z`, or one such as
  `+01:00` or `-05:00`, which is converted to UTC. Text without one would
  be a wall-clock time, which is deferred. A timestamp prints in UTC, with
  `Z`.
- Years are four digits. A year outside 0000 to 9999 is written in ISO
  8601's expanded form, with a sign and at least five digits:
  `+10000-01-01`, `-00001-12-31`.
- Times and timestamps print exactly `p` digits after the second, as a
  decimal prints its scale's digits: a `timestamp<3>` prints as
  `2026-12-30T12:30:05.000Z`. `time<0>` and `timestamp<0>` have no point.

**Durations** use only ISO 8601's time part: `PT1H30M`, `PT90S`,
`PT0.250S`, `-PT5M`.

- The hours, minutes and seconds are each optional, but there must be one.
  Each is a whole number of any size, so `PT36H` and `PT90M` are fine.
  Only the seconds may have a fraction, of at most `p` digits.
- ISO 8601's `Y`, `W`, `D`, and `M` before the `T`, are refused. They are
  calendar units, which are periods (deferred, above), and a duration is
  exact. The error says so, and suggests hours where they fit, as `PT48H`
  for `P2D`.
- A leading `-` makes it negative, as in ISO 8601-2 and Java.
- A duration prints in its shortest form: largest units first, parts that
  are zero left out, and trailing zeros of the fraction dropped. So 5,400
  seconds prints as `PT1H30M`, and zero as `PT0S`. Unlike a timestamp, a
  duration names its parts, so leaving out a zero part loses nothing.
- The standard library also has `hours(n)`, `minutes(n)`, `seconds(n)`,
  `millis(n)`, `micros(n)` and `nanos(n)`, which build a duration from an
  integer: `minutes(5) + seconds(30)`. As with text, the expected type
  gives the precision. A unit finer than it, such as `millis(n)` for a
  `duration<0>`, is a type error.

**Precisions.** A value of one precision becomes another only by an
explicit conversion, except where nothing can be lost:

- A `time<p>` coerces to a finer precision (§3.6): a `time<3>` passes
  where a `time<6>` is expected. A day is the same length in any unit, so
  this cannot fail.
- A `timestamp` or `duration` does not, because a finer unit has less
  range: `timestamp<0>` reaches 292 billion years from 1970, and
  `timestamp<6>` only 292 thousand. `timestamp<9>::from(t)` converts
  explicitly, and a value outside the range is a run-time error, as
  integer overflow is.
- `t.trunc(3)` converts to a coarser precision, here 3. Its argument must
  be a constant, because it decides the result type, as `round`'s does for
  decimals. A time or timestamp truncates toward the past, as a clock
  does: `12:30:05.999` becomes `12:30:05`, before 1970 as after. A
  duration truncates toward zero, as integer division does, so
  `-PT1.5S` becomes `-PT1S`.

**Arithmetic.** Both operands must have the same precision; convert one
first if they do not. A result outside its type's range is a run-time
error.

| Operation | Result |
|---|---|
| `timestamp<p> - timestamp<p>` | `duration<p>`, from the second to the first |
| `timestamp<p> + duration<p>`, `timestamp<p> - duration<p>` | `timestamp<p>` |
| `duration<p> + duration<p>`, `duration<p> - duration<p>`, `-duration<p>` | `duration<p>` |
| `duration<p> * n`, `n * duration<p>`, for any integer `n` | `duration<p>` |
| `duration<p> / n` | `duration<p>`, truncated toward zero; dividing by zero is an error |
| `date - date` | `i32`, a count of days |
| `date + n`, `date - n`, for an `i32` `n` | `date`, `n` days later or earlier |

- Every time type is ordered, earliest or shortest first.
- `now()` (§10.1) is a `timestamp<6>`.
- A `time` has no arithmetic. `time("23:00:00") + hours(2)` would pass
  midnight, and whether that is the next day is a question for wall-clock
  times, which are deferred.

**Deferred:** a `json` type. It is a large undertaking, so it is not in
version 1, but it is likely to follow soon after: Postgres's `jsonb` is
heavily used. Notes for when it comes up:

- **Storage:** documents would be stored as compact structured data, like
  Postgres's `jsonb`, not as text, so they can be queried without being
  parsed again.
- **Equality:** this needs a canonical form, because relations are sets.
  Two documents that differ only in key order or number spelling (`1.0`
  and `1`) must be equal.
- **`null`:** JSON's `null` is a value inside a document, not a missing
  value, so it does not conflict with the rule of no nulls.
- **Querying:** a jq-style language, for example through the `jaq` crate,
  could provide path and filter expressions.
- **Static typing:** results of such queries are `json`, and turning them
  into typed values is a checked conversion that can fail. Pattern matching
  on `json` values may be the natural way to do that.

### 3.2 User-defined types

A type is a base type, optionally restricted by `where`, with an optional
default. Inside `where`, `self` is the value.

```
stored type qty = i32 where self >= 0 derives { ordered, numeric } default qty(0);

stored type address = tuple { street: str, postcode: str }
  where self.postcode.len() = 4;
```

A `where` only narrows. A value must first be a value of the type it
restricts, and then satisfy the predicate, so no `where` can admit a value
its type does not. Over `qty`, `type small = qty where self < qty(1000)`
holds the `qty` values below 1000: `qty`'s own `self >= 0` still applies, and
cannot be overridden. The same holds for an enum field's `where`.

A restriction goes only in a type's declaration, where a nominal type is
defined: on the type, or on one of an enum's fields. The other `where`s,
of a relational restriction (§7), a `match` guard (§6.2) and a generic
function's constraints on a shape (§3.5), do not restrict a type's values.
Tuple and relation types are structural (§3.3), so a predicate in a
heading, such as `relation { qty: i32 where qty >= 0 }`, would make it part
of the type's identity. So an attribute is restricted by giving it a
restricted type, such as `qty`; a declared tuple type restricts its
attributes together with its own `where`, as `address` does; and a relvar's
rules about its values are constraints (§9).

A type's structure is public. `a.street` reads a component of an `address`,
which is what Tutorial D's `THE_STREET(a)` does. *The Third Manifesto* hides
only the physical representation, and in Rocoto the engine chooses that, so
there is nothing else to hide. A type over a base type such as `i32` has no
field to name, and its value is read with a conversion: `i32::from(q)`.

An enum is a sum type. A variant has no fields, positional fields
`name(T, ...)`, or named fields `name { a: T, ... }`. A field can carry its
own `where`, in which the field's own name refers to its value. A named
field's name cannot be all digits, as `` `0` `` could be (§2): that is a
positional field, so write it as one. On the wire, positional fields are
named by their positions (§13).

```
stored type arrow = enum { flint, steel };

stored type weapon = enum {
  crossbow(arrow),
  rifle { caliber: f32 where caliber > 0.0, auto: bool },
};

stored type distance = enum {
  kilometres(i32 where self >= 0),
  metres(f64 where self >= 0.0 and self < 1000.0),
} default distance::kilometres(0);
```

Enums replace Tutorial D's POSSREPs, but they mean something different. Two
possreps describe the *same* value (`DISTANCE(M := 1000)` equals
`DISTANCE(KM := 1)`). Two enum variants are different values: `kilometres(0)`
is not `metres(0.0)`. Use functions to convert between units.

A variant with no fields is a value by itself, written without parentheses,
as in Rust: `arrow::flint`, `priority::high`. `arrow::flint()` is an error,
because there are no fields to give. Patterns are written the same way.

Where the expected type is a known enum, a variant can be written without
its type, as `none` already is:

```
stored type order_status = enum { pending, shipped, delivered };

orders where status = shipped
insert orders [ { ono: ono(1), status: pending } ]
match status { pending => 0, shipped => 1, delivered => 2 }
```

- Names in scope win. If an attribute, variable or constant is named
  `shipped`, then `shipped` means it, and the variant is written
  `order_status::shipped`. A warning says when a name hides a variant of
  the expected type. Likewise, a warning says when an attribute hides a
  variable: after `let email = ...`, `users where email = email` compares
  the attribute with itself.
- In a pattern, a bare name that is a variant of the matched type is that
  variant. Any other bare name binds a new variable. Rust has the same rule,
  and a misspelt variant there silently becomes a catch-all. In Rocoto an
  arm that can never match is an error, which catches the typo when arms
  follow it. When it is the last arm, its binding is unused, and that draws
  a warning, which names the closest variant.
- Rust's leading `::` means the crate root, and Swift's leading `.` means a
  member of the expected type. Neither fits Rocoto, where `::` is a path and
  `.` reads a field.

Types and enums can be generic (§3.5).

Tutorial D's `ORDERED` and `ORDINAL` types become protocols: `ordered` and
`discrete` (§3.6).

### 3.3 Tuple, relation and array types

```
tuple { sno: sno, sname: name }       // a tuple type
relation { sno: sno, sname: name }    // a relation type
i32[]                                 // an array: ordered, repeats allowed
tuple { n: i32 }[]
```

- A *heading* is a set of `name: type` pairs, and the order is irrelevant.
  Results still show their attributes in an order, for display (§13).
  Tuple and relation types are structural: two with the same heading are the
  same type.
- An attribute can have any type, including tuple and relation types, which
  gives nested relations.
- `tuple {}` is the type of the empty tuple, whose one value is `{}`
  (§5).
- `fn(T, U) -> V` is the type of a function (§10). Leaving out `-> V`
  means `-> tuple {}`, as it does in a declaration, so `fn(str)` takes a
  string and gives nothing.
- As in Rust, a function type's result reaches as far as it can:
  `fn(i32) -> i32[]` gives an array. Parentheses group a type, as in
  `(fn(i32) -> i32)[]`, which parses but is refused by the checker
  (§7.5). `(T)` is just `T`, and `()` is no type.
- `[]` and `?` apply to the type before them, left to right: `i32?[]` is
  an array of options, and `i32[]?` an option of an array.
- A type's arguments close with `>`, even where the next token begins
  with one: in `let n: option<i32>= 1`, the `>=` is `>` and then `=`.
  Likewise `str??` is an option of an option, though `??` alone is an
  operator (§6.3).
- `struct` is not needed: a tuple is already a struct with named, unordered
  fields.
- Rust-style positional tuples `(a, b)` are not included.

### 3.4 Shapes

A shape is a named heading. It is not a type: no value has the type
`shipment`. It is used to build tuple and relation types.

```
shape shipment = { sno: sno, pno: pno, qty: qty };

type shipment_rel = relation { ...shipment, created_at: timestamp };
type shipment_tpl = tuple { ...shipment };
```

- `...s` spreads a shape into a heading.
- `...s except { a, b }` spreads all of `s` but `a` and `b`. Naming an
  attribute that `s` does not have is an error, so a typo is not silently
  ignored.
- Spreading an attribute name that is already present is an error. A heading
  is a set, and silently replacing an attribute's type would be surprising.
  To replace an attribute, say so with `except`:

  ```
  type small_shipment = relation { ...shipment except { qty }, qty: u16 };
  ```

  This is the same form as projection on values (§7.2), applied to
  headings.
- Naming a shape where a type is expected is an error, which suggests the fix:
  "`shipment` is a shape, not a type; did you mean `tuple { ...shipment }`?"

### 3.5 Generics

Types, enums and functions take parameters in angle brackets. A parameter
is a type, a shape or a constant:

- `<T>` stands for any type.
- `<S: shape>` stands for a set of attributes (§3.4).
- A const parameter is a value fixed at compile time, as in Rust's
  `[T; N]`. `decimal<p, s>` (§3.1) has two. An argument must be a literal
  or a `const` (§9), so `decimal<12, 2>` and `decimal<12, SCALE>` are both
  allowed.

#### Const parameters

Users can supply const arguments, as in `type money = decimal<12, 2>;`, but
not declare const parameters of their own.

A built-in type's const parameter can have a default, which applies when
the angle brackets are left out: `timestamp` is `timestamp<6>` (§3.1).
`decimal` has none, so `decimal` alone is an error. Defaults for
user-declared parameters come with those parameters (below).

**Deferred:** user-declared const parameters, such as
`type fixed<const S: u8> = decimal<38, S>`. Declaring them is cheap, since
monomorphisation handles them as it handles type parameters. Arithmetic on
them is not: a function over `decimal<p1, s1>` and `decimal<p2, s2>` would
need result types such as `decimal<p1 + p2, s1 + s2>`, computed from its
arguments. The built-in operators have these rules built in (§3.1). For
user code, it needs type-level arithmetic and a way to decide when two
computed types are equal, which Rust has left unstable for years
(`generic_const_exprs`).

#### Generic types

```
type pair<T> = tuple { left: T, right: T };
type extent<T> = enum { point(T), between { from: T, to: T } };
```

**Deferred:** recursive types, such as
`type tree<T> = enum { leaf(T), node { left: tree<T>, right: tree<T> } }`.
The engine holds values as Arrow columns, whose types are finite, so a
type that contains itself has no column type. In version 1 a type cannot
refer to itself, directly or through other types. Most trees in a database
are better as relations, with `traverse` (§7.8) to walk them.

A stored relvar, constraint or view always uses concrete types, such as
`relation { email: option<str> }`. A generic type is never stored without
its arguments.

#### Optional values

`option<T>` is built in: `enum { none, some(T) }`. It is how Rocoto says
"there may be no value", in place of SQL's `NULL`.

```
stored let users: relation { id: user_id, email: option<str> } key { id };

users where email is some(e) and e = "a@example.com"
users { ..., contact: match email { some(e) => e, none => "(none)" } }
```

Because `option<T>` is an ordinary value, it avoids SQL's problems with
nulls:

- `none = none` is `true`, so it works in sets, keys and joins. There is no
  three-valued logic.
- The type says whether a value can be missing, and the compiler makes every
  `match` handle `none`.

Sugar:

- `T?` as a type means `option<T>`. There `?` is an operator on the
  type, so space may come before it, as before any operator: `T ?` is
  `T?`, though the space is unusual. A `?` after a *name* is the
  predicate convention of §2, and is unrelated. Directly after a bare
  name it is part of the name, so nothing may come between them, and
  `empty ?` is not `empty?`. A quoted name is not joined to a `?` after
  its closing backtick, and has its `?` inside instead, where a space may
  come before it: `` `ready ?` ``.
- `a ?? b` gives the value inside `a` if it is `some`, and otherwise `b`.
- A value of type `T` is accepted where `option<T>` is expected, and
  becomes `some(value)`. This is not special-cased: it is the standard
  library's `impl<T> coerce<T> for option<T>` (§3.6).
- `none` needs no type annotation where the expected type is known. That is
  ordinary type inference, not a conversion.

Options also make outer joins well-typed (§7.1).

`result<T, E>` is built in too, for failures the caller handles (§14.2).

#### Generic functions and bounds

```
fn first_or<T>(a: T[], fallback: T) -> T { ... }

fn largest<T: ordered>(r: relation { v: T, ... }) -> option<T> { ... }
```

A bound says what a parameter must support: `shape`, or one or more protocols
(§3.6), as in `<T: ordered + numeric>`. A type parameter never stands for
a function type (§7.5), and every other type has equality (§4), so
equality needs no bound.

#### Generic headings

Shape parameters give row polymorphism: a type that says "at least these
attributes".

```
fn big<S: shape>(r: relation { qty: qty, ...S }) -> relation { qty: qty, ...S } {
  r where qty > qty(1000)
}
```

- `S` stands for whatever other attributes the argument has, and the result
  type keeps them. This is why a variable is used and not subtyping: a
  subtype would lose the extra attributes.
- A bare `...` is an anonymous rest, for when the result does not mention it:
  `relation { sno: sno, ... }`.
- `where` constrains a shape variable with `has`, and `not` negates it.
  Constraints are joined with `and`:

  ```
  fn retype<S: shape>(r: relation { ...S }) -> relation { ...S except { qty }, qty: u16 }
    where S has { qty }

  fn tag<S: shape>(r: relation { ...S }) -> relation { ...S, src: str }
    where not (S has { src })
  ```

  - `S has { a, b }` means `S` contains both `a` and `b`. It is needed for
    `...S except { a }` and for using `a` in the body.
  - `not (S has { a })` means `S` does not contain `a`. It is needed to add
    `a` safely.
  - `not` takes one attribute at a time: write
    `not (S has { a }) and not (S has { b })`. As a boolean,
    `not (S has { a, b })` would mean "missing at least one", which tells the
    checker nothing it can use, so it is an error.
  - `or` is not allowed, for the same reason.
- Joining two open headings (`...A` with `...B`) requires that they share no
  attributes. The general case, with shared attributes of equal types, is
  left out for now.

#### Implementation

Generic functions are type-checked once, where they are defined. Each call
site then instantiates them with concrete types and headings. The engine
only ever sees concrete types and schemas.

### 3.6 Protocols

A protocol names a set of operators that a type can support. Protocols are how
user-defined operators extend the built-in ones: `<` works on any type that
implements `ordered`, and `+` on any type that implements `numeric`.

```
protocol ordered {
  fn cmp(a: self, b: self) -> ordering;    // ordering = enum { less, equal, greater }

  // A default implementation: types that implement `cmp` get it free.
  fn lt(a: self, b: self) -> bool { a.cmp(b) = ordering::less }
}

protocol discrete: ordered {
  fn first() -> self;
  fn last() -> self;
  fn next(a: self) -> self?;
  fn prev(a: self) -> self?;
}

stored type priority = enum { low, medium, high } derives { discrete };

impl ordered for version {
  fn cmp(a: self, b: self) -> ordering { ... }
}
```

- `impl` gives a protocol's operators for a type. `derives` asks for the
  obvious implementation. For an enum, that orders variants as they are
  declared. For a restricted type such as `qty`, it reuses the base type's.
- A derived operator that returns `self` checks its result against the
  type's `where`, as a constructor does, so it can never make an invalid
  value. At worst it panics: `qty(1) - qty(2)` does, as overflow does.
- Whether that is an acceptable meaning depends on the protocol. For
  `ordered` it never arises, because `cmp` returns an `ordering`. For
  `numeric` it is right. For `discrete` it is not: `next` should give the
  next valid value, and a derived `first()` on `qty` would be `i32`'s, and
  panic on every call. So a type with a `where` cannot derive `discrete`.
  It can implement it with `impl discrete for qty`.
- A type without a `where` holds exactly its base type's values, so it can
  derive any protocol its base implements, even if the base is
  restricted: `type stock = qty derives { discrete }` works once `qty`
  implements `discrete`.
- Which protocols can be derived across a `where` is stated for each
  built-in protocol. User-defined protocols (below) will need a way to
  declare it.
- A restricted type gets no operators from its base type unless it asks.
  `qty` can derive `ordered` and `numeric`, but a type such as `user_id = i64`
  should not get arithmetic just because `i64` has it.
- Protocol operators are functions, so they are pure (§10) and can be used in
  queries, views and constraints.
- The built-in scalar types implement `ordered`, and the numeric types also
  implement `numeric`.

| Built-in protocol | Gives |
|---|---|
| `ordered` | `< <= > >=`, `min`, `max`, `order by` |
| `discrete` | `first`, `last`, `next`, `prev`, on top of `ordered` |
| `numeric` | `+ - * /`, unary `-`, `sum`, `avg` |
| `from<T>` | Conversion from `T`: `qty::from(5)` (below) |
| `coerce<T>` | The `from<T>` conversion, applied without being asked (below) |
| `aggregate<T, R>` | An accumulator over values of `T`, giving `R`: `sum`, `avg`, `mean::over(r, e)` (§7.5) |
| `enumerable<T>` | Values of `T` in order: `for`, `map`, `filter`, `find`, `fold` (§3.8) |

`discrete` means every value but the last has a definite next one, and every
value but the first a definite previous one. Integers, dates and enums that
derive it are discrete; floats and strings are ordered but not discrete. The names avoid
`ord`, `ordinal` and `num`: the first two read as one word and its prefix,
and whole words are clearer.

#### Conversions

`from<T>` is a protocol with a type parameter, as in Rust:

```
protocol from<T> {
  fn from(v: T) -> self;
}

impl from<i32> for qty { fn from(v: i32) -> qty { qty(v) } }
```

A conversion is explicit by default. `qty::from(5)` is fine, but passing `5`
where a `qty` is expected is still a type error, so nominal types keep
their meaning. A type that also implements `coerce<T>` gets the
conversion applied wherever a `T` is given and the type is expected.
`coerce<T>` has no operators of its own. It requires `from<T>`, and says
that conversion may happen without being asked:

```
protocol coerce<T>: from<T> {}

impl<T> from<T> for option<T> { fn from(v: T) -> T? { some(v) } }
impl<T> coerce<T> for option<T> {}

impl from<i32> for i64 { ... }
impl coerce<i32> for i64 {}                // lossless widening
```

- A coercion is applied only where the expected type is already known, and
  only one step at a time. So `5` where `i32??` is expected is an error.
  Write `some(5)`, and that `some` then converts.
- A coercion must be lossless and must never fail.
- It is an ordinary protocol, not a keyword or a kind of `impl`, so the
  rules for which conversions happen silently are the rules for who may
  implement a protocol.
- In version 1, only the standard library implements `coerce`: `T` to
  `T?`, and widening between numeric types, decimals included (§3.1). An
  `impl coerce` in user code is an error. If users could, a user-written
  `impl coerce<i64> for user_id` would let any integer pass as a user id,
  which is the mistake nominal types exist to catch.

- A protocol may give default implementations, which an `impl` can replace.
  `ordered` needs only `cmp`, and the rest of `<`, `<=`, `min` and `max` follow.
- Users can implement the built-in protocols for their own types, except
  `coerce`.
- **Deferred:** user-defined protocols. The mechanism is cheap, but the rules
  for who may implement which protocol for which type are not (Rust's orphan
  rule). Protocols and impls are stored objects that can sit in different
  namespaces under different owners. This waits for namespaces and
  privileges.

The word is `protocol`, as in Swift and Elixir. Rust calls the same idea a
trait. As in Rust, Rocoto chooses an implementation at compile time, by
argument type or by expected result type (`qty::from(5)`,
`priority::first()`).

#### Calling protocol operators

Both forms are allowed, as in Rust:

```
a.cmp(b)            // method form: shorthand for the next line
ordered::cmp(a, b)  // qualified: the protocol name is a namespace, as in Elixir
cmp(a, b)           // bare, when the argument types say which `cmp` is meant
```

A name can be defined more than once: by several protocols, or by
functions as well. A bare call picks the one whose parameter types fit its
arguments, at compile time:

```
count(sp)              // the aggregate: `sp` is a relation (§7.5)
count(1..10)           // `enumerable::count`: a range (§3.8)
(1..10).step(2)        // `range`'s `step`, not `aggregate::step`
```

- The call must be qualified only where more than one definition fits, as
  in `cmp(a, b)` when `a`'s type implements two protocols that both define
  `cmp`. The error lists the candidates.
- Where the arguments do not decide, the expected result type can, as for
  `from(5)` where a `qty` is expected, or `first()` where a `priority` is
  (§3.6). If neither decides, the call must be qualified:
  `qty::from(5)`, `priority::first()`.

### 3.7 Ranges

`range<T>` is a built-in generic type, for any `T` that is `discrete`
(§3.6). `a..b` includes its end, and `a..<b` excludes it:

```
1..10                              // 1 to 10: range<i64>
0..<n                              // 0 to n - 1
date("2026-01-01")..date("2026-12-31")
priority::low..priority::high      // an enum that derives `discrete`

for i in 0..<count(a) { ... }
(1..5).contains(x)
```

- A range is finite, because both ends are required. There is no `a..` or
  `..b`: a loop over a range always ends, and an open end gives no last
  value. Ranges over types that are only `ordered`, such as floats, are
  left out for the same reason.
- A range is an ordinary value, with `contains`, `count`, `first` and
  `last`. `first` and `last` give `T?`, because a range can be empty.
- A range whose end comes before its start is empty: `5..1` has no values,
  and so does `n..<n`. There are no ranges that count down.
- Equality is on the values a range holds, so `1..<5 = 1..4`, and all empty
  ranges of a type are equal (§4).
- A range is `enumerable` (§3.8), giving its values in order, so a `for`
  loop over a range is deterministic and is allowed in a function (§10), as
  a loop over an array is.
- `..` binds less tightly than arithmetic, so `0..n - 1` is `0..(n - 1)`.
  It does not chain: `a..b..c` is an error.
- The lexer tells `..` and `..<` from `...`, the spread (§3.4), by taking
  the longest match.
- `r.step(n)` keeps every `n`th value, starting from the first:
  `(0..10).step(5)` holds 0, 5 and 10, and `(0..<10).step(5)` holds 0
  and 5. A step is a count of `next`s, so it works for any `discrete`
  type: `(d1..d2).step(7)` is every seventh day. `n` must be at least 1,
  and `step(0)` panics. A stepped range is still a `range<T>`, and
  `contains`, `count` and equality use the values it holds.
- There is no classic `for (i = 0; i < n; i++)` loop. A range covers
  counting, and `while` covers the rest.
- A `duration` (§3.1) is a length of time, not a range: it has no ends. A
  range of timestamps can be added later without changing these rules.

A query can join with a range by turning it into a relation, as SQL's
`generate_series` does. A report with a row for every day, including days
with no orders, starts from a relation of dates:

```
let days = (d1..d2).map(|day| { day }).to_relation();    // relation { day: date }
```

The attribute's name comes from the closure's tuple literal (§5,
punning), so no name is ever passed as a value. `to_relation` is in §3.8.

### 3.8 Enumeration

`enumerable<T>` is the protocol of things whose values come in an order:
arrays and ranges. A type implements one operator, a fold that can stop
early, and gets the rest as defaults:

```
type control<A> = enum { more(A), done(A) };

protocol enumerable<T> {
  fn fold_until<A>(e: self, init: A, f: fn(A, T) -> control<A>) -> A;

  fn fold<A>(e: self, init: A, f: fn(A, T) -> A) -> A { ... }
  fn map<U>(e: self, f: fn(T) -> U) -> U[] { ... }
  fn filter(e: self, f: fn(T) -> bool) -> T[] { ... }
  fn find(e: self, f: fn(T) -> bool) -> T? { ... }    // stops at the first match
  fn take(e: self, n: u64) -> T[] { ... }
  fn skip(e: self, n: u64) -> T[] { ... }
  fn count(e: self) -> u64 { ... }
  fn to_array(e: self) -> T[] { ... }
}

impl<T> enumerable<T> for T[] { ... }
impl<T: discrete> enumerable<T> for range<T> { ... }

fn to_relation<S: shape>(a: tuple { ...S }[]) -> relation { ...S }
```

- `fold_until` calls `f` on each value in order. `more(acc)` goes on, and
  `done(acc)` stops, and either way `acc` is the result so far. This is
  Rust's `ControlFlow`, under names that do not clash with `step` or
  `break`. Without it, `find` on `1..1_000_000` would visit every value.
- This is internal iteration: the collection drives the loop and calls the
  closure, as Ruby's `each` does. Nothing is suspended and resumed, so
  there are no generators, and closures can still always be inlined
  (§10).
- `to_relation` turns an array of tuples into a relation, dropping
  duplicates. It is explicit because it loses order and duplicates, so it
  cannot be a `coerce` (§3.6). As with any function, `a.to_relation()` and
  `to_relation(a)` are the same call (§6).
- Users can implement `enumerable` for their own types (§3.6).

A `for` loop is shorthand for `fold_until`:

```
let total = 0;
for i in 1..10 {
  if i > limit { break; }
  total := total + i;
}
```

- The variables that the body assigns, `total` here, are the accumulator.
  The end of the body is `more`, `continue` is `more` early, and `break` is
  `done`.
- Between `for` and `in` is a pattern (§6.2) that every element matches:
  a name, `_`, or one that takes a tuple apart, as in
  `for { sno, qty, ... } in shipments { … }`. One that can fail, such as
  `some(x)`, is an error, since the loop would have nothing to do with
  the rest: filter first. The `for` head ends at its first `{` (§6.1), so
  as after `is`, a variant's named fields there need parentheses.
- So a `for` over an array or a range is pure and allowed in a function:
  it only changes the function's own local variables.

**Relations are not enumerable.** A fold over a relation could depend on the
order of its tuples, and a relation has none. Relations have the
order-free protocol instead, `aggregate` (§7.5), whose `step` and `merge`
must not depend on order. A relation becomes an array with `order by`
(§7.6), or in a procedure with `to_array!()`, whose order is unspecified
(§10).

#### Laziness

A fold takes one value at a time, so it streams. A loop over a 10M-tuple
scan holds only its accumulator, and `done` stops the scan.

A chain does not build its intermediate arrays. Closures are inlined and
the code is pure, so `a.map(f).filter(g).fold(init, h)` compiles to one
loop over `a` that calls `h(acc, f(x))` wherever `g(f(x))` holds, as Rust's
iterator chains do. An array is built in full only where §7.6 says so: for
random access, for its length, or when it is kept and read more than once.

Two things need more than a fold, and are left out:

- **Stepping two lazy sequences together,** as in a `zip`. One producer
  drives a fold, so the other would have to be built first. Arrays and
  ranges can be zipped by position, and relations have no order to zip
  by: `join` combines them.
- **Pausing partway and resuming later,** as a cursor across requests
  does. That belongs to the client protocol, where Flight already streams
  results (§13).

## 4. Equality and ordering

Relations are sets, so every type's `=` must be a true equivalence:
reflexive, symmetric and transitive. This affects every attribute, not just
keys, because removing duplicates compares whole tuples.

**Floats:**

- `f32` and `f64` cannot hold NaN. An operation that would produce NaN is an
  error, as division by zero is.
- `-0.0` is stored as `0.0`.
- Infinities are allowed.

With these rules IEEE equality is an equivalence, so floats can appear in
relations and in keys. Keys on floats remain a bad idea, because computed
values rarely compare equal (`0.1 + 0.2 != 0.3`). So declaring a key that
includes a float attribute is allowed but draws a warning. This includes a
float inside a user type or a tuple-valued attribute.

**Functions** cannot be compared, so `=` on two functions is a type error.
They are not values that other types can hold (§7.5), so every other type
has equality.

Ordering comes from the `ordered` protocol (§3.6). An enum is ordered only if
it derives or implements `ordered`.

## 5. Values

```
qty(250)                                  // a type's constructor
arrow::flint                              // an enum variant with no fields
weapon::crossbow(arrow::flint)            // an enum variant with a field
weapon::rifle { caliber: 7.62, auto: true }

tuple { sno: sno("S1"), status: 20 }      // a tuple
{ sno: sno("S1"), status: 20 }            // a tuple, `tuple` inferred

relation [ { sno: sno(1) }, { sno: sno(2) } ]   // a relation
relation { sno: sno } []                       // an empty relation
[1, 2, 3]                                      // an array
```

- `[...]` is a relation when the expected type is a relation, as in
  `insert s [...]` or a `let` with a relation type. Otherwise it is an array.
- An empty relation needs its heading: `relation { sno: sno } []`.
- The standard library names the two relations with no attributes: `DEE`
  is `relation {} [{}]`, which has one tuple, and `DUM` is
  `relation {} []`, which has none. They act as true and false for
  relations: `r join DEE` is `r`, and `r join DUM` is empty.
- `DEE` and `DUM` are constants (§9), not virtual relvars. A relvar is a
  variable in the catalog that can be dropped, renamed and granted. These
  are fixed values, like `true` and `false`, and the same in every
  database.

#### Punning

In every brace form, a bare name `a` means `a: a`, where the second `a`
is always read as a name. That matters only for a contextual word that
can begin an expression (§6.3): `{ commit }` means
`` { commit: `commit` } ``.
There is one rule, not one per construct:

| Form | Written | Means |
|---|---|---|
| Tuple literal | `{ sno, status: 20 }` | `{ sno: sno, status: 20 }`, from names in scope |
| Projection (§7.2) | `s { sno, city }` | `s { sno: sno, city: city }`, from the input tuple |
| Nesting (§7.3) | `supplier: { sno, sname }` | `supplier: { sno: sno, sname: sname }` |
| Pattern (§6.2) | `{ sno, status: 20, ... }` | binds `sno`, and tests `status = 20` |

Projection is then not a special case: it builds a new tuple from the input
tuple's attributes, which are in scope. `...` lines up too. In a value it
keeps the remaining attributes. In a pattern it ignores them, and `...rest`
binds them as a tuple, the reverse of spreading `...rest` into a value.

Ruby writes the pun `sno:`, because a bare `{ sno }` there is a block. In
Rocoto a `{` in expression position starts a tuple when it is followed by
`}`, by a name and then `,`, `:` or `}`, or by `...`. Otherwise it starts a
block. A block whose only content is a name gains nothing from the braces,
so nothing is lost, and the parser needs to look only two tokens ahead.
A contextual word (§2) counts as a name here, and a pun is always a
name, so `r { commit }` reads the attribute `commit` (§6.3).

## 6. Scalar expressions

- **Arithmetic:** `+ - * /` and unary `-`. Integer `/` truncates toward
  zero, as in Rust (§3.1).
- **Comparison:** `= != < <= > >=`.
- **Boolean:** `and or not`, and `^` for exclusive or. `^` is also
  exclusive union of relations (§7.1), and on booleans it means the same
  thing: true when exactly one side is. Tutorial D's `EQUIV` is just `=` on
  booleans, so there is no separate operator.
- **Attribute access:** `t.sno`, on tuples and on structured types (§3.2).
- **Method calls:** `x.f(args)` means `f(x, args)`, for functions and protocol
  operators (§3.6). `t.sno` reads a field and `t.sno()` calls a method, so
  the parentheses tell them apart even when the names are the same.
  `(t.f)(x)` calls whatever the field `t.f` holds.
- **Indexing:** `a[i]` is an element of an array (§7.6).
- An argument list may end with a comma, as any list may: `f(a, b,)`.
- Relational operators are not methods. A query is written
  `s join sp where qty > 100`, never `s.join(sp).where(...)`, so there is
  one way to write it.

### 6.1 Conditionals

```
if status > 20 { "high" } else if status > 10 { "medium" } else { "low" }
```

The head of `if`, `while`, `match` and `for` ends at the first `{`, which
opens the body. `for t in r { sno }` could otherwise mean a loop over
`r { sno }` or a loop whose body is `sno`. Rust has the same rule for
struct literals. So in a head, braces after an expression are not the brace
form (§7.2) and do not start a tuple. To use one there, add parentheses:

```
for t in (r { sno, city }) { ... }
if (t { sno }) = key { ... }
```

A `{` that the syntax before it requires is not the body: a clause's own,
after `rename`, `by`, `order by` and `traverse` (§6.3), and a tuple pattern
after `is` or `for` (below and §6.2). So a loop can run over an ordered
query as written, but a brace form after the clause, as in a summary, still
opens the body and needs parentheses:

```
for t in sp order by { qty desc } { ... }
for t in (sp group items by { sno } { sno, n: count(items) }) { ... }
```

After `is`, a pattern that begins with `{` is a tuple pattern (§6.2), so
`if t is { sno, ... } { ... }` needs no parentheses. But a `{` after a path
opens the body, as it does after an expression. So named fields need
parentheses in a head:

```
if w is (weapon::rifle { caliber, ... }) { ... }
if w is arrow::flint { ... }              // a variant with no fields, then the body
```

### 6.2 Pattern matching

```
match status {
  n where n > 20 => "high",
  n where n > 10 => "medium",
  _ => "low",
}
```

- A match must be exhaustive.
- A guard is written `where`, not Rust's `if`.
- Arms use `=>`, and `->` is kept for return types and for `rename` (§7.3).
- Arms are separated by commas, and the last may have one too. As in
  Rust, an arm whose body ends in a block needs none: a block, `if`,
  `match`, `while`, `for` or a `transaction` block. Such a body ends at
  its `}`, as a statement that begins with one does (§10), so
  `n => if a { b } else { c } - 1` is an error: write `(if …) - 1`. A
  body `{ a }` is a tuple (§5), not a block, so it needs its comma.
- A guard is an expression, and ends at `=>`. A clause (§6.3) in it needs
  parentheses.

| Pattern | Matches |
|---|---|
| `_` | anything |
| `n` | anything, and binds it as `n`, unless `n` is a variant of the matched type (§3.2) |
| `order_status::shipped`, `app::limit` | that variant, or a value equal to that constant (§9) |
| `some(n)`, `distance::metres(m)` | a variant, and its fields by position |
| `weapon::rifle { caliber, auto: true, ... }` | a variant, and its fields by name |
| `{ sno, status: 20, ... }` | a tuple, by its attributes |
| `20`, `-1`, `"London"`, `b"\x00"`, `true` | a value equal to the literal |
| `0..<18`, `65..`, `..0` | a value in the range |
| `a @ 0..<18`, `s @ (pending \| shipped)` | what the pattern after `@` matches, and binds it as `a` or `s` |
| `pending \| shipped` | what either pattern matches |
| `(p)` | what `p` matches |

- A quoted name is a name, so `` `_` `` binds a variable called `_`.
- In braces, a bare name binds the field of that name (§5, punning),
  even when it is also the name of a variant: `{ pending }` binds a field
  called `pending`. To test for the variant, write it out:
  `{ status: pending }`. `true` and `false` are not names (§2), so
  `{ true }` is an error. A field of that name is bound as `` { `true` } ``,
  and tested as `` { `true`: true } ``.
  `name: p` matches the field with `p`. Without `...`, every field must be
  listed. `...` stands for the remaining fields, and `...rest` binds them
  as a tuple. There is at most one, and it comes last.
- A variant with no fields is written without parentheses (§3.2).
- A literal takes the type of what it matches, as in an expression (§2).
  A string pattern has no interpolation, since its value must be known.
- A range's ends are literals of the same type. A range pattern is a test
  and is never enumerated, so, unlike a range value (§3.7), it needs only
  `ordered` (§3.6), and either end may be left out: `65..` is `n >= 65`.
- `|` binds most loosely, and each alternative must bind the same names,
  with the same types. In a pattern it is never union, so
  `x is pending | shipped` tests for either variant.
- `@` binds more tightly than `|`, so `s @ pending | shipped` is
  `(s @ pending) | shipped`, which is an error, since only one side binds
  `s`. The name before `@` always binds, even when the matched type has a
  variant of that name. Unlike a guard, the pattern after `@` counts
  when the checker decides whether a match is exhaustive.
- A pattern counts towards the depth limit (§6.3), as an expression does.
- **Deferred:** array patterns. A guard covers them for now.

`x is pattern` tests a match and returns a `bool`. The pattern reaches as
far as a pattern can, so in `x is some(n) and n > 0` it ends before `and`.
Names it binds are in
scope to the right of `and`, but not under `or` or `not`, as with Rust's let
chains:

```
characters where weapon is weapon::rifle { caliber, auto: true, ... } and caliber > 12.0
```

**Deferred until after the first release:** whether a `where ... is` test
should narrow a later `match`, so that the excluded arms can be left out.
That is flow typing.

### 6.3 Precedence

The parser sees symbols, not types, so a symbol binds the same way
whatever its operands are: `-` is subtraction and difference (§7.1), `*`
multiplication and product, `^` exclusive or and exclusive union. From
tightest to loosest:

| | Operators | Grouping |
|---|---|---|
| 1 | `a.f`, `a.f(…)`, `f(…)`, `a[i]`, the brace form `a { … }` (§7.2) | left to right |
| 2 | unary `-` | prefix |
| 3 | `*`, `/`, `&`, `join`, `left join`, `full join`, `compose` | left to right |
| 4 | `+`, `-`, `\|`, `^` | left to right |
| 5 | `=~`, `!~` | left to right |
| 6 | `??` | right to left |
| 7 | `..`, `..<` | does not chain |
| 8 | `=`, `!=`, `<`, `<=`, `>`, `>=`, `is` | does not chain |
| 9 | `not` | prefix |
| 10 | `and` | left to right |
| 11 | `or` | left to right |
| 12 | the clauses: `where`, `rename`, `group … by`, `ungroup`, `order by … offset … limit`, `traverse` | left to right |
| 13 | closures `\|x\| e`, `return`, `break`, `continue`, `commit`, `rollback` | prefix |

- `&` binds like `*`, and `|` like `+`, as "and" and "or" do in Boolean
  algebra. A join of relations with no common attributes is their product,
  so `join` and `*` share a level. `^` is addition without carry, so it
  sits with `+`.
- So `^` binds more tightly than `=`, and an exclusive or of two
  comparisons needs parentheses: `(a > 1) ^ (b > 1)`. Without them,
  `a > 1 ^ b > 1` chains two comparisons, which is an error.
- Comparisons do not chain: `a < b < c` is an error
  (`syntax.chained_operator`), not `(a < b) < c`. Write `a < b and b < c`. A range includes its start,
  so `(a..<c).contains(b)` is `a <= b and b < c`.
- `not` binds more loosely than comparisons, as in SQL and Python, so
  `not a = b` is `not (a = b)`, and `not x is some(_)` is
  `not (x is some(_))`.
- So `not` begins only an operand that may bind as loosely as it: a whole
  expression, or an operand of `and`, `or` or `not`. `a = not b` is an
  error, though it could only mean `a = (not b)`, because it looks like
  `not (a = b)`. Write the parentheses.
- `??` binds more tightly than `..`, so `1..limit ?? 10` is
  `1..(limit ?? 10)`, and more loosely than arithmetic, so
  `a ?? 0 + 1` is `a ?? (0 + 1)`, as in Swift and C#.
- A `-` written directly before a literal is part of it (§2), so `-1.abs()`
  calls `abs` on `-1`, while `-x.abs()` is `-(x.abs())`.

An expression may be at most 256 deep, counting each operator and each
pair of parentheses around what it applies to, so `((a))` and `- - a`
are 3 deep. A deeper one is `syntax.too_deep`, so that no script can
exhaust the stack of whatever reads it.

A clause applies to everything before it, so a query reads from left to
right, as SQL does:

```
s join sp where qty > 100 and city = "Paris" order by { qty desc }
// is ((s join sp) where (qty > 100 and city = "Paris")) order by { qty desc }
```

- A clause's own operands, such as the predicate of `where` and the
  counts of `offset` and `limit`, take any expression but a clause. So a
  predicate runs to the next clause, and `r where a or b where c` is
  `(r where a or b) where c`.
- A brace form directly after a clause that ends in a name or a `}`,
  as `group … by { … }`, `rename { … }`, `traverse { … }`, `ungroup x`
  and an `order by { … }` with no `offset` or `limit` do, applies to the
  clause's result. That is how a summary is written:
  `sp group items by { sno } { sno, total: sum(items, qty) }`.
- A clause that ends in an expression, as `where`, `offset` and `limit`
  do, ends where that expression does, so a brace form after it is part
  of the expression. In `s where city = "Paris" { sno }` it projects
  `"Paris"`, which is a type error: write `(s where city = "Paris")
  { sno }`. In `r order by { k } limit cfg { n }.n`, the count is
  `cfg { n }.n`. `update` has `set` for the same reason (§8).
- Levels 1 to 11 bind more tightly than a clause, so a restriction used
  as one of their operands needs parentheses:
  `(s where status > 10) join sp`.
- The prefix forms of level 13 reach as far to the right as they can,
  clauses included, wherever they begin: `return r where p` returns
  `r where p`, in `|t| t where p` the closure's body is `t where p`, and
  even inside a predicate, `r where return s where p` returns
  `s where p`.
- A closure always has a body, and `break` and `continue` never take an
  operand. `return e` may leave out `e`, and `commit` and `rollback` may
  leave out their label and their value (§11.1): `rollback 'tx none`,
  `rollback 'tx`, `rollback`. A value is there when the next token can
  begin an expression, so `rollback; x` and `{ commit; }` have none, as
  with Rust's `return`.

The `{` that ends the head of `if`, `while`, `match` and `for` is §6.1.
Some forms are told apart by the tokens that follow:

- Where an operand begins, a contextual word (§2) that begins an
  expression is that expression, not a name, when the next token fits
  it. Two rules come first, and the word is a name in both:

  - A pun (§5) is a name, whatever the word: `r { commit }` reads the
    attribute `commit`, and `{ commit }` is the tuple
    `` { commit: `commit` } ``. A block that only commits is `{ commit; }`.
  - In the head of `if`, `while`, `match` and `for`, a `{` ends the head
    (§6.1), so `if transaction { … }` tests a variable named
    `transaction`. A transaction block in a head needs parentheses,
    with or without a label: `if (transaction 'tx { … }) { … }`.

  Elsewhere:

  | Word | Followed by | Begins |
  |---|---|---|
  | `commit`, `rollback` | anything | leaving a transaction (§11.1) |
  | `transaction` | a label or `{` | a transaction block (§11.1) |
  | `tuple` | `{` | a tuple (§5) |
  | `relation` | `{` or `[` | a relation (§5) |
  | `union`, `intersect`, `join`, `compose` | `{` | the n-ary forms (§7.1) |

  So `let x = commit;` leaves a transaction, and `union { a, b }` is a
  union, not a projection of a variable named `union`. A quoted name is
  always a name (§2): `` `union` { a, b } `` projects that variable, and
  ``let x = `commit`;`` reads one named `commit`. Outside those two
  rules, then, an attribute named `commit` or `rollback` is quoted:
  ``commits where `commit` = $id``, though `if commit { … }` needs no
  backticks. Their form can take a value, so the token after the word
  could not tell it from a name.
- `left` and `full` are operators only before `join`.
- After `...`, or the value it spreads, `except` followed by `{` begins
  the names to leave out (§3.4, §7.2), so `...except { a }` keeps all but
  `a`, and `` ...`except` { a } `` spreads a projection of a variable
  named `except`.
- After a name, `<` begins type arguments when its `>` is followed by
  `::`, as in `decimal<12, 6>::from(a)`, so expressions need no turbofish
  (Rust's `::<`). A comparison can never be followed that way, because
  comparisons do not chain and `::` begins no operand.

## 7. Relational expressions

### 7.1 Operators

| Operation | Rocoto | Notes |
|---|---|---|
| Restriction | `r where p` | |
| Union | `a \| b`, `union { a, b, c }` | Headings must be identical. |
| Intersection | `a & b`, `intersect { a, b, c }` | Headings must be identical. It is not a join. |
| Difference | `a - b` | Headings must be identical. |
| Exclusive union | `a ^ b` | Symmetric difference. |
| Product | `a * b` | Headings must be disjoint. |
| Natural join | `a join b`, `join { a, b, c }` | On all common attributes. |
| Left outer join | `a left join b` | Every tuple of `a`. Each attribute only `b` has becomes optional: `T` becomes `T?`, and is `none` where nothing matched. |
| Full outer join | `a full join b` | Both sides kept. The attributes only one side has become optional. |
| Composition | `a compose b`, `compose { a, b, c }` | Join, then drop the common attributes. |
| Matching (semi-join) | `a =~ b` | |
| Not matching (anti-join) | `a !~ b` | |
| Subset, superset | `a <= b`, `a < b`, `a >= b`, `a > b` | A partial order: `not (a < b)` does not imply `a >= b`. |
| Disjoint union | `disjoint_union(a, b)` | An error if `a` and `b` share a tuple. |
| Included difference | `included_minus(a, b)` | An error unless `b <= a`. |

Outer joins are not part of the relational model, because the missing side
would need nulls. Options make them well-typed instead. If an attribute is
already optional, it becomes `T??`. That keeps "no matching tuple" (`none`)
distinct from "a match whose value is `none`" (`some(none)`). There is no
right join: write `b left join a`.

`&` is kept strict on purpose. A join of relations with the same heading *is*
their intersection, but with static types a heading mismatch should be an
error, not a silent join.

### 7.2 Projection and extension

One brace form covers projection, extension and removal. Expressions inside
it are evaluated against the input tuple, which is in scope whole, removed
attributes included.

```
s { sno, city }                              // project
s { ..., doubled: status * 2 }               // extend: `...` keeps every attribute
s { ... except { status } }                  // all but `status`
s { ... except { bar }, foo: bar * 2 }       // remove `bar`, add `foo` computed from it
```

- An added name that already exists in the output is an error. Use `update`
  to change a value.
- Removing attributes can make tuples equal, and duplicates are removed.
- The same form works on a single tuple: `t { sno, sname }`.

### 7.3 Sugar

`r rename { old -> new }` is shorthand for `r { ... except { old }, new: old }`,
except that it shows `new` where `old` was, not last (§13).

Tutorial D's `WRAP` and `UNWRAP` have no keywords. They are rarely used, and
the brace form already says them:

```
r { ... except { sno, sname }, supplier: { sno, sname } }   // wrap
r { ... except { supplier }, ...supplier }                  // unwrap
```

Spreading a tuple value (`...supplier`) adds its attributes. The clash rule
of §3.4 applies, and `...supplier except { sno }` leaves out `sno`, as with
a shape. What `...` spreads is an operand, as a prefix operator's is
(§6.3): `...t.supplier` spreads a field, and `...(a ?? b)` needs
parentheses.

### 7.4 Grouping

```
sp group items by { sno }      // { sno, items: relation { pno, qty } }
r ungroup items
```

`group x by { k }` keeps the attributes `k`, and nests every other attribute
in a relation-valued attribute named `x`. This is the reverse of Tutorial D's
`GROUP`, which names the nested attributes.

Summarizing is grouping and then extending, with every name in view:

```
sp group items by { sno } { sno, total: sum(items, qty) }
```

There is no `summarize`, as there is no `WRAP`: the brace form already says
it.

A group is never empty, so a supplier with no shipments has no tuple here.
To include it, group first and then use a left join (§7.1):

```
(s left join (sp group items by { sno }))
  { sno, total: match items { some(i) => sum(i, qty), none => qty(0) } }
```

The order matters. Joining first and grouping afterwards gives a supplier
with no shipments a group with one tuple, `{ pno: none, qty: none }`, so
`count(items)` would be 1, not 0.

Relational division (Tutorial D's `DIVIDEBY`) has no operator either. "The
suppliers who supply every part" is a group and a superset test (§7.1):

```
(sp group items by { sno }) where items { pno } >= p { pno }
```

If there are no parts at all, division says every supplier qualifies, but
a supplier with no shipments has no group here. Use the left join above if
that case matters.

### 7.5 Aggregates

`count(r)`, `sum(r, e)`, `avg(r, e)`, `min(r, e)` and `max(r, e)`, where `e`
is evaluated for each tuple of `r`.

- `e` is a function of the tuple. `sum(sp, qty * price)` is shorthand for
  `sum(sp, |t| t.qty * t.price)`: where a parameter's type is a function of
  a tuple, a bare expression can be given, with the tuple's attributes in
  scope, as in the brace form (§7.2).
- A function type such as `fn(tuple { ...S }) -> T` can only be a
  parameter's type or a local `let`'s, never a `stored let`'s (§9), and
  never part of another type: not an
  array's element, an option's, a type argument, an attribute's type or a
  function's result. Every closure is inlined where it is called (§10), so
  it must be known where it is called, and one taken from an array by an
  index known only at run time could not be. It also cannot be compared
  (§4). A stored function can still take one as a parameter. To choose
  between strategies, `match` on an enum and call a named function in
  each arm (§6.1).
- `sum` and `count` of an empty relation are `0`. `avg`, `min` and `max` of
  one have no value, so they return `T?`.

#### The `aggregate` protocol

An aggregate is an accumulator. The engine computes it in parallel over
parts of a relation and then merges the parts, so it is not a loop over the
tuples in order.

```
protocol aggregate<T, R> {
  fn init() -> self;
  fn step(acc: self, v: T) -> self;        // fold in one value
  fn merge(a: self, b: self) -> self;      // combine two partial results
  fn finish(acc: self) -> R;

  // Given: `mean::over(sp, qty)`
  fn over<S: shape>(r: relation { ...S }, f: fn(tuple { ...S }) -> T) -> R { ... }
}

type mean = tuple { total: i64, n: i64 };

impl aggregate<i64, f64?> for mean {
  fn init() -> mean { { total: 0, n: 0 } }
  fn step(acc: mean, v: i64) -> mean { { total: acc.total + v, n: acc.n + 1 } }
  fn merge(a: mean, b: mean) -> mean { { total: a.total + b.total, n: a.n + b.n } }
  fn finish(acc: mean) -> f64? { if acc.n = 0 { none } else { f64::from(acc.total) / f64::from(acc.n) } }
}
```

- The built-in aggregates are implemented this way in the standard
  library, and users can implement `aggregate` for their own types (§3.6).
- A relation has no order, so the result must not depend on one: `step`
  and `merge` must give the same result whatever order values arrive in.
  The compiler cannot check this, so it is the implementer's promise.
  Floating-point addition keeps it only approximately, so a float sum can
  differ in its last digits between runs. `mean` sums integers, which is
  exact.
- The protocol maps directly onto the engine's own accumulators, so a
  user-defined aggregate runs in parallel like a built-in one.

#### Percentiles

**Deferred:** `percentile(r, e, p)` and `median(r, e)`, as built-in
aggregates over any type that implements `ordered`. They give the value at
rank `p` (from `0.0` to `1.0`), with no interpolation, so they work on
dates and strings as well as numbers. They return `T?`, which is `none` for
an empty relation.
They are ordinary functions to the language, so adding them later needs no
change to it.

These are built in, not written with `aggregate`, because an exact
percentile has to see every value. The engine can do that without holding
them all in memory: it reads them in order from an index if there is one,
and otherwise sorts, spilling to disk when memory runs out.
`approx_percentile(r, e, p)` keeps a small fixed-size sketch instead
(t-digest), which is an ordinary `aggregate` and merges in parallel.

#### Boolean aggregates

`all(r, e)` is true when `e` holds for every tuple of `r`, and `any(r, e)`
when it holds for at least one. `all` of an empty relation is `true`, and
`any` of one is `false`. Tutorial D's `EXACTLY(n, r, e)` is
`count(r where e) = n`, so it has no name of its own.

#### Relations of relations

`union(r, e)` and `intersect(r, e)` combine a relation-valued `e` across
the tuples of `r`, as `sum` combines numbers:

```
union(sp group items by { sno }, items)    // every { pno, qty }, from all groups
```

`union` of an empty relation is the empty relation of `e`'s type.
`intersect` of one would be every possible tuple of that type, which cannot
be built, so `intersect` returns `relation { ... }?`, and `none` for an
empty relation.

### 7.6 Ordering

An ordering is not a relation, so `order by` returns an array:

```
(sp group items by { sno } { sno, total: sum(items, qty) }) order by { total desc } offset 20 limit 10
// : tuple { sno: sno, total: qty }[]
```

- `order by { ... } offset m limit n` is one postfix operator. `offset`
  and `limit` are optional, and allowed only after `order by`, in that
  order, which is the order they apply in: skip `m`, then keep `n`, as
  `a.skip(m).take(n)` does. SQL's standard `OFFSET … FETCH FIRST` has the
  same order. On a relation alone they would pick arbitrary tuples.
- Each sort key is an attribute name, then `asc`, the default, or `desc`:
  `order by { total desc, sno }`. To sort by a computed value, name it
  first with an extension, `r { ..., value: qty * price } order by
  { value desc }`, as a view would, whose keys and indexes can then
  cover it.
- Tuples that tie on the sort keys are ordered by their remaining
  attributes, in a fixed order the engine chooses. So the result, and what
  `limit` keeps, is always deterministic. Above, two suppliers with the same
  `total` always come out in the same order.
- Using a relational operator on the result, as in
  `(r order by { x }) where ...`, is a type error, and the message says
  why: restrict before ordering.
- Arrays have their own functions, such as `take(a, n)`, `skip(a, n)` and
  `sort_by(a, ...)`, for arrays from anywhere, most of them from
  `enumerable` (§3.8). `order by` is how a relation becomes one.
- Results reach the client as relations, in whatever order the engine
  produces them, so a query needs no `order by` unless the order matters.
- `r.to_array!()` is an array in no particular order. Its order may differ
  on every call, so it is a procedure (§10.1), allowed only where `!` is.
  `to_relation` (§3.8) goes the other way, from an array to a relation.

Code is evaluated where it is written, but the operations of `enumerable`
(§3.8) compute their values only when something reads them:

```
[1, 1 / 0]                          // panics: a literal's values are computed
[1, 0].map(|x| 1 / x).take(1)       // [1]: `map` only ever runs on 1
```

- Everything written directly is computed where it stands: a literal's
  values, a `let`, the body of a `for` loop.
- A value that `map`, `filter`, `take` or another `enumerable` operation
  produces is computed when it is read, and at most once. One that is
  never read is never computed, so a panic in it never happens.
- Reading every value, as `count` or a whole fold does, computes every
  value, and panics if one does.
- This is one type, not an array and a separate iterator as in Rust. The
  only thing laziness changes is which panics happen, and only in
  functions passed to an operation.

Within those rules the engine chooses how to run it, and no code can tell,
only time and memory can. The engine streams an
array to whatever reads it from front to back, as `limit`, a `for` loop or
the client does, and builds it in full only when code needs random access
(`a[i]`) or its length, or keeps it and reads it more than once. So there
is no separate iterator type, and a chain such as `a.map(f).filter(g)`
runs as one loop (§3.8).

### 7.7 Extraction

- `sole(r)` returns the single tuple of `r`, and is an error
  unless `r` has exactly one. This is Tutorial D's `TUPLE FROM`.
- Attribute access is `t.sno`, and the components of a structured type are
  read the same way (`a.street`), so Tutorial D's `THE_` operators are not
  needed.
- Enum fields are read by pattern matching. `w.caliber` is an error on a
  `weapon`, because only one of its variants has that field.

**Deferred:** image relations, either as built-in functions or as operators.

### 7.8 Traversal

`r traverse { a -> b }` is transitive closure. `r` is a set of edges from
`a` to `b`, and the result has every pair `{ a, b }` that one or more edges
connect:

```
mm traverse { major -> minor }

// mm:  { P1, P2 }, { P2, P3 }, { P3, P4 }      P1 contains P2, and so on
// =>   those, plus { P1, P3 }, { P1, P4 }, { P2, P4 }
```

- `a` and `b` must have the same type, and `r` must have no other
  attributes. The arrow gives the direction, because a heading has no order.
- The braces hold attribute names, as with `rename`. That is why this is an
  operator and not a function.
- It always ends, cycles included: it only adds pairs, and there are
  finitely many. On a cycle, a value reaches itself.
- It answers questions such as "what does P1 contain, at any depth", "who
  reports to this manager, directly or not" and "can A reach B". The
  engine runs it as one recursive query.
- **Deferred:** general recursion, like SQL's `WITH RECURSIVE`, for path
  lengths, paths and shortest routes. Unlike `traverse`, it could run
  forever on a cycle, because a computed attribute such as `depth + 1`
  keeps making new tuples.

## 8. Updates

```
insert s [ { sno: sno("S6"), sname: name("Brown"), status: 30, city: "Paris" } ];
insert s other;

delete s where city = "London";
delete s =~ (s where status < 10);     // delete the tuples that match

update s where city = "London" set { status: status + 5 };
update s set { status: 0 };            // every tuple

s := s where status >= 20;             // relational assignment
s := s where status >= 20,             // multiple assignment: every right-hand
sp := sp =~ (s where status >= 20);    // side is evaluated first, then all are assigned
```

`update` needs `set` to end its condition: without it,
`where city = "London" { ... }` would parse as the brace form applied to
`"London"`.

- `insert` is an error if any tuple's key is already present, even when the
  whole tuple is identical. This catches the same data being processed
  twice, and it is what SQL users expect. It is Tutorial D's `D_INSERT`,
  not its `INSERT`.
- An insert that accepts duplicates is a union, and is written as one:
  `s := s | other`.
- `delete` removes whatever matches, which may be nothing. There is no
  strict form (Tutorial D's `I_DELETE`).
- `insert`, `delete` and `update` return the tuples they affected, as
  Postgres's `RETURNING` does: those added, with defaults filled in; those
  removed; and the new values of those changed. The result can be ignored.

  ```
  let added = insert orders [ { item: "widget" } ];   // with its generated key
  if count(delete s where status < 10) > 0 { ... }
  ```

#### Insert or replace

Relational assignment already gives "insert, or replace the tuple with the
same key":

```
s := (s !~ new { sno }) | new;
```

`s !~ new { sno }` keeps the tuples of `s` whose key is not in `new`, and
the union adds `new`.

**Open:** a form for "insert, or update the existing tuple with an
expression", like SQL's `ON CONFLICT ... DO UPDATE`. With assignment it is
three parts: the new keys, the untouched tuples and the merged ones.
Decided so far: like the other updates, it returns the tuples it leaves in
place of the incoming ones, without saying which were inserted and which
were merged, because a caller should not need to know. The syntax is still
to be found, and it should not need a run of new keywords, as SQL's does.

## 9. Declarations

`stored` is a prefix, like Rust's `pub`. A stored object is in the catalog
and is durable. Without `stored`, an object exists only in the current
script or session.

A declaration with `stored`, and `alter`, `drop`, `grant` and `revoke`
(§9.1, §12.2), are statements only at the top level of a script or
session, not inside a block, function or procedure. Anything declared in
a body is local to it, as `let x` in `fn foo() { let x = 42; x }` is, and
a stored object outlives every body. So the catalog changes only through
statements someone wrote and can read, and a stored function's names all
exist when it is checked (§12.1). One elsewhere is
`syntax.not_at_top_level`. A migration is a script, atomic between
`begin` and `commit` (§11).

```
stored let sp: relation { sno: sno, pno: pno, qty: qty }
  key { sno, pno }
  foreign key { sno } in s
  foreign key { pno } in p
  = [ { sno: sno(1), pno: pno(2), qty: qty(10) } ];    // optional; empty by default

stored virtual let london_suppliers: _ key { sno } = s where city = "London";

stored constraint valid_marks = empty?(exam_marks where mark < 0 or mark > 100);

let counter: i32 = 0;
stored let order_count: i64 = 0;       // a stored variable need not be a relation
stored let order_ids: sequence<i64>;

const MAX_MARK: i32 = 100;
stored const SUPPLIER_CITIES = relation { city: str } [ { city: "London" }, { city: "Paris" } ];
```

- `const` names a value fixed when it is declared. Its expression must be
  evaluable then: literals, constructors, other constants and functions
  (§10), but no relvars. No statement can assign to it. `stored const` puts
  it in the catalog, where it is changed with `alter` and dropped like any
  other object (§9.1).
- By convention constant names are upper case, as in Rust. The standard library declares
  `const DEE = relation {} [{}];` and `const DUM = relation {} [];` (§5).

- A stored variable of any type is durable and is read and assigned like a
  relvar. It is equivalent to a relvar with one tuple, and a procedure that
  names it may change it (§10).
- A relvar can have several keys, and none of them is special.
- A key names attributes of the relvar, each once. No two tuples of the
  relvar agree on all of them. `key {}` names none, so the relvar holds at
  most one tuple. A relvar with no key written has one, its whole heading,
  which holds for any relation, as a relation is a set.
- A key is irreducible: one that holds every attribute of another key is
  an error, as the smaller key already says what it would. So is a key
  declared twice. Like a constraint, this is checked when the transaction
  commits, so a schema can move from one key to another without a moment
  in which neither holds: add the new key and drop the old in one
  transaction (§9.1).
- A key cannot hold an attribute whose type holds a relation: a
  relation-valued attribute, or a tuple, array, option or enum with one
  inside. Keys are stored in order, and a relation has none. So a relvar
  with such an attribute declares a key, as its whole heading can't be
  one.
- A foreign key `foreign key { a, b } in r` says that each tuple's `a` and
  `b` are those of a tuple of `r`. `r` is a relvar or view whose
  attributes `a` and `b` have the same types, and `{ a, b }` holds every
  attribute of one of its keys, so each tuple names exactly one tuple of
  `r`. It need not be a key itself: `{ a, b }` still names one tuple when
  `r`'s key is `{ a }`, so a key made smaller leaves the foreign keys into
  it as they were.
- A view that is a foreign key's target cannot read the clock, however
  indirectly, for the reason a constraint cannot (§10.1). A view of the
  rows not yet expired would lose a tuple as time passed, with no update
  to check, and the foreign key would no longer hold.
- Keys follow a type. Where the type is to be inferred from the value,
  `_` stands in for it: `let r: _ key { k } = [ { k: 1 } ]`. Keys with no
  type before them, as in `let r key { k }`, are an error. `_` is a whole
  type only, not part of one, and a `let` with no value needs a type
  written out, as there is nothing to infer it from.
- `virtual` before `let` (after `stored`, if any) declares a view. Its
  keys are declared in the same way, and its value is its definition,
  which it needs.
- A view can be updated where the update translates unambiguously into
  updates of the relvars under it.
- A view is a named expression, evaluated each time it is read. Which
  object each name refers to is fixed when the view is declared (§12.1),
  but every value is read when the view runs: relvars and constants alike
  give their current values. So a later `app::rank` cannot take over a
  `rank` the view found in the standard library, and an `alter const` is
  still seen the next time the view runs. The dependency rules (§9.1) keep
  every object a view refers to from being dropped under it.
- A stored function that returns a relation is a parameterized view. Its
  arguments can be fixed with a literal or a `stored const`:

  ```
  stored fn above(min: i32) -> relation { sno: sno, sname: name, status: i32, city: str } {
    s where status > min
  }

  stored virtual let top: _ key { sno } = above(10);
  stored virtual let top: _ key { sno } = above(MIN_STATUS);
  ```

  `virtual` is still needed beside it, because a view declares keys and can
  be the target of an update, and a function can do neither.

#### Stored objects depend only on stored objects

A stored object can use only other stored objects and the standard library.
It outlives the session, so it cannot rest on something that ends with it.
This covers everything a stored object names, directly or through what it
calls:

- the types in a relvar's heading, and the types and shapes they are built
  from;
- the functions, constants and relvars used in a view, a constraint, a
  default or a type's `where`;
- the `impl`s behind its operators, such as `ordered` for a `<` on a user
  type.

```
type temp_id = i64;
stored let t: relation { id: temp_id } key { id };    // error: `temp_id` is not stored

let min_status = 10;
stored virtual let top: _ key { sno } = s where status > min_status;   // error: `min_status` is not stored
```

The fix is to store the dependency, or to use a literal or a `stored const`.
Objects that are not stored can use stored ones freely.

#### Sequences

`sequence<T>` is a built-in generic type, for numbering
things. `T` must implement `discrete` (§3.6), as `u32` and `i64` do:

```
stored let order_ids: sequence<i64>;                     // starts at 1
stored let invoice_nos: sequence<u32> = sequence::from(1000);

stored let orders: relation { ono: i64 default order_ids.next!(), item: str } key { ono };
insert orders [ { item: "widget" } ];                    // ono filled in
```

- `next!()` gives the next number. It does not take part in the
  transaction: a number it gives is never given again, even if the
  transaction rolls back. So numbers can have gaps, and they are not
  committed in order. In exchange, concurrent inserts never wait for each
  other. A counter in an ordinary stored `i64` would be transactional, so
  every insert would conflict with every other one taking a number.
- `next!()` counts as updating nothing (§10.1), since it is outside the
  transaction, so it is allowed in defaults.
- `next!()` steps with `discrete`'s `next`. An integer sequence starts at
  1 unless given a start, and any other `T` must be given one. When `next`
  has no value, at `u32`'s maximum for example, `next!()` is an error.
- That is interior mutability, as with Rust's atomic integers: `next!()`
  changes the sequence without `ref`. The `!` still shows the effect.
- A sequence is not a value that can be compared or copied, so it can be
  the type of a stored variable and nothing else: not an attribute, a
  parameter or a result.
- The engine reserves numbers in blocks so that `next!()` rarely writes to
  disk, as Postgres does.
- For new schemas, `uuid::v7!()` keys (§3.1) need no shared counter at all.
  A sequence is for readable numbers, such as invoice numbers.

### 9.1 Changing and dropping

```
drop sp;  drop type qty;  drop constraint valid_marks;  drop fn foo;

alter sp add key { sno, pno };
alter sp drop key { sno, pno };
alter sp drop foreign key { sno } in s;
alter sp drop { qty };
alter sp rename { sno -> supplier_id };
alter const MAX_TAGS = 500;
alter sp add { updated_at: timestamp default now() } {
  updated_at: created_at,      // optional: initial values for each new attribute, per tuple
};
```

Relational assignment cannot change a relvar's type, so changing its
structure needs `alter`.

A key is changed by adding the new one and dropping the old in one
transaction. The key rules (§9) are checked when it commits, so between
the two the relvar may have both, and it is never without the old key
until the new one holds:

```
begin;
alter sp add key { sno };             // fails if two tuples share an sno
alter sp drop key { sno, pno };
commit;
```

Making a key larger, as here in reverse, can break a foreign key into
the relvar: one whose attributes hold the old key but none of the keys
left, since they no longer name one tuple. One that still holds another
key is unaffected. That `alter` is an error that names the foreign key,
as the next paragraph says of any object that depends on another.

The catalog records what each stored object depends on. Dropping an object
that others depend on is an error that names them, and so is an `alter`
that would break one, such as dropping an attribute that a view uses.
`cascade` drops the dependents too, and theirs in turn:

```
drop type qty cascade;            // drops qty and everything that uses it
alter sp drop { qty } cascade;    // drops the views and constraints that use qty
```

- It drops whatever depends on the object, base relvars included, so their
  data goes too. Dropping a type drops the relvars whose headings use it;
  it does not quietly remove one attribute from them.
- It needs the privilege to drop every object it reaches, and fails as a
  whole otherwise.
- Like `delete`, it returns what it removed: a relation of the dropped
  objects, with their kinds and names.
- It runs in a transaction like any other statement, so it can be rolled
  back.

#### Changing a constant

A stored constant is part of the schema, not the data, so a business rule
such as "up to 100 tags" changes with `alter const MAX_TAGS = 500;`, not
with an update. That is the difference from a one-tuple relvar: changing it
is a schema change, which needs the privilege to change the schema and is
checked like one.

- Constraints and type `where`s that use the constant are checked again
  with the new value, and the `alter` fails if existing data breaks one.
  Raising a limit always passes; lowering one may not.
- Views and functions see the new value the next time they run. They refer
  to the constant itself, fixed when they were declared, and read its value
  when they run (§9).
- An `alter` is an error if the constant is a type argument of a stored
  object, as in `decimal<12, SCALE>`, because that would change a stored
  type. Alter the objects that use it instead.
- The standard library's constants, such as `DEE`, cannot be changed.

Namespaces are in §12.

## 10. Functions and procedures

Every operator is a function. A procedure is a function whose name ends in
`!`, which may do more than a function can and may be called in fewer
places. Otherwise the two are the same: they are declared, take
parameters, return values and are generic in the same ways.

- **A function, `fn name`,** is pure. It cannot update anything or control
  transactions. A function can be called anywhere, including in queries,
  views, constraints and type constraints, except that one that reads the
  clock cannot be used in a constraint (§10.1). Its value is its last
  expression, or the argument to `return`.
- **A procedure, `fn name!`,** may also update variables: those it is given as
  `ref` parameters, and stored relvars it names. A procedure can only be called as
  a statement, never inside a query. The `!` makes every effect visible
  where it is called.
- A procedure can loop over a relation directly, with `for t in r { ... }`,
  which is shorthand for `for t in r.to_array!() { ... }` (§7.6). The order
  is unspecified, so this is not allowed in a function, where the result
  could depend on it, and the error says so. A function uses aggregates
  instead, or loops over an array from `order by` or a range (§3.8).
- The loop reads `r` as it was when the loop began: the transaction's
  snapshot, with the changes made before the loop. Changes the body makes
  to `r` do not feed back into the loop, so an `insert` into the relation
  being read cannot make the loop run forever (SQL's Halloween problem).
- A `ref` parameter refers to the caller's variable, a relvar or any other,
  such as an `i32`. `ref` is written at the call site too, so the arguments
  that may change are visible there. Relational assignment to a `ref`
  relvar works as `insert`, `delete` and `update` do. Those three
  are shorthand for assignment anyway: `insert s r` is `s := s | r`, with
  the key check of §8.
- Assignment cannot change the relvar's type (§9.1). With an open heading,
  the new value must keep the attributes the procedure cannot see, so it is
  built from the parameter itself. The shape variable says so:

  ```
  fn keep_big!<S: shape>(ref sp: relation { qty: qty, ...S }) {
    sp := sp where qty > qty(100);       // fine: same heading, `S` kept
    sp := relation { qty: qty } [];      // error: not `relation { qty: qty, ...S }`
  }
  ```

```
fn total_by_supplier(sp: relation { sno: sno, qty: qty, ... }) -> tuple { sno: sno, total: qty }[] {
  (sp group items by { sno } { sno, total: sum(items, qty) }) order by { sno desc }
}

fn remove_supplier!(ref sp: relation { sno: sno, ... }, n: sno) {
  delete sp where sno = n;
}

fn bump!(ref n: i32) {
  n := n + 1;
}

remove_supplier!(ref sp, sno("S1"));
bump!(ref counter);
```

- A variable cannot be passed as two `ref` arguments in one call, as in
  `f!(ref sp, ref sp)`. Two names in the procedure would refer to one
  variable, and its result would depend on the order of statements in a way
  the procedure cannot see. Swift has the same rule.
- The name is `ref`, as in C#. Rust's `mut x` parameter is a local copy
  that the caller never sees, so it would mislead. A sigil such as `&r`
  would clash with `&`, which is intersection.

The keyword is `fn`, for procedures too, since they are functions. It
names what it declares, where `def` would overlap with `let`: both would
read as "define a name". It also matches function types, so
`fn double(x: i32) -> i32` has the type `fn(i32) -> i32` (§7.5).

Every operator returns a value. One with nothing to return gives `{}`, the
empty tuple, which has exactly one value (§5). This is Rust's `()`, and
there is no `void`:

- Omitting `-> T` means `-> tuple {}`. `keep_big!` above returns `{}`.
- As in Rust, a block's value is its last expression. A `;` after it
  discards the value, and the block gives `{}`.
- Procedures return values as functions do. `insert`, `delete` and
  `update` return what they affected (§8), so a procedure can pass that on:

  ```
  fn remove_before!<S: shape>(ref orders: relation { placed: date, ...S }, cutoff: date)
    -> relation { placed: date, ...S } {
    delete orders where placed < cutoff     // no `;`: this is the result
  }
  ```

#### Statements

A block holds statements, each ended by `;` unless it is an expression
that ends in a block (below), and may end with an expression, which is
its value:

```
{
  let total = 0;                    // a declaration (§9)
  total := total + 1;               // an assignment
  for i in 1..10 {                  // an expression ending in a block:
    total := total + i;             //   no `;` after its `}`
  }
  total                             // the block's value
}
```

- An expression that ends in a block needs no `;` when it is a statement
  of its own: `if`, `match`, `while`, `for`, a `transaction` block, and a
  block. Such a statement ends at its `}`, as in Rust, so at the start of
  a statement `if a { b } - 1` is the `if`, then `-1`. To use its value
  in a larger expression there, write parentheses: `(if a { b }) - 1`.
- Assignment, `x := e`, is a statement, not an expression, so
  `f(x := 1)` is an error. It gives `{}`. What it assigns to is a name
  or a path: `n`, `s`, `app::orders`. A relvar's tuples change with
  `insert`, `update` and `delete` (§8), and other values do not change in
  place.
- A multiple assignment, `a := x, b := y;`, evaluates every right-hand
  side first, then assigns them all (§8).

#### Closures

`|x| e` is a closure. A parameter of type `fn(T) -> U` takes one, as in
`map(a, |x| x * 2)` and the aggregates of §7.5.

- The parameters are separated by commas, as in `|acc, x| acc + x`, and
  `|| e` takes none. `||` is two `|`s, so `| | e` is the same.
- Each parameter is a pattern that every argument matches (§6.2), as a
  `for` loop's is (§3.8): `shipments.map(|{ qty, ... }| qty * 2)`. One
  that can fail, such as `some(x)`, is an error. A top-level alternative
  needs parentheses, `|(a | b)| e`, since its `|` would end the
  parameters.
- A parameter may have a type, as in `|x: i32| x * 2`. Where it has none,
  the type comes from the `fn(T) -> U` the closure is passed to. There is
  no written return type.
- The body is an expression, and reaches as far to the right as it can
  (§6.3). `|t| { t }` returns a tuple, as `{ t }` is one (§5); a block is
  `|t| { t; }`, or `|t| { let u = t; u }`.

- A closure can be bound with `let`, and used where it is in scope. Its
  parameters then take their types from the closure or from the `let`,
  as in `let double = |x: i32| x * 2;` or
  `let double: fn(i32) -> i32 = |x| x * 2;`. They are not inferred from
  its uses, so that one use cannot change how another is checked, and a
  mistake is reported where the closure is written.
- It captures the variables it uses by value, when it is created. A later
  change to a variable, through `ref` for example, does not change it.
- A function type is only ever a parameter's or a local `let`'s (§7.5), so a
  closure is never held in a value or stored. Name a stored function
  instead.
- Every closure is inlined where it is called, because the engine runs
  expressions, not function values.
- **Deferred:** returning a closure from a function. Its body could depend
  on values known only at run time, so it could not be inlined in advance.

#### No user-defined operator symbols

Users cannot define new operator symbols, such as Postgres's `@>` or `->>`.

- The parser would need to know each symbol, with its precedence, before
  reading the script, yet the script may be what defines it. A stored view
  would then parse differently depending on what the catalog held.
- An operator that applies only to some types is hard to read, as
  Postgres's are. A method says what it does: `doc.contains(other)`,
  `doc.get("name")`.
- User types still get the existing operators, through protocols (§3.6): `<`
  through `ordered` and `+` through `numeric`. That needs nothing new in
  the parser, because the symbols are fixed and only their meaning for a
  type is added.

### 10.1 Time and randomness

`now()` returns the time the transaction started. Every call in a
transaction gives the same value, for every tuple and every statement, as
Postgres's `now()` does. So it is a fixed input to the transaction, not a
changing value, and `deliveries where dispatch_at > now()` is deterministic.
Two statements in one transaction agree about what "now" is.

Values that differ on every call are another matter. Their
operators are procedures, so they carry the `!`: `uuid::v7!()` and
`random!()`. A procedure that updates nothing may also be called inside an
expression, but only where procedures are allowed and in defaults. So there
are three kinds, and only one of them needs marking:

- **Pure:** most functions.
- **Fixed for the transaction:** `now()`, and any function that calls it.
  This is inferred. Rocoto sees every function's body, so it needs no
  keyword, unlike Postgres's `STABLE`, whose functions can be written in
  other languages.
- **Different on every call:** `!`, which already marks effects.

| Where | `now()` | `uuid::v7!()`, `random!()` |
|---|---|---|
| Queries and functions | Yes | No |
| Views | Yes: a view such as `overdue` changes as time passes | No |
| Defaults | Yes, evaluated when the tuple is inserted | Yes |
| Procedures | Yes | Yes |
| Constraints and type `where` | No | No |
| `const` | No | No |

- A constraint cannot read the clock, because one that held at commit
  could become false later with no update, just because time passed. This
  includes a function that calls `now()`, however indirectly, and a view
  that is a foreign key's target, since a foreign key is a constraint
  too (§9). The compiler tracks this.
- `uuid::v7!()` and `random!()` would make a function return different
  results for the same arguments, so they are only allowed where effects
  already are.

## 11. Transactions

A request with no transaction commands runs as one transaction: everything
in it commits, or none of it does. `begin`, `commit` and `rollback` set the
boundaries explicitly.

```
begin;  ...  commit;              // or rollback;

begin 'import;
delete staging;
begin 'batch;                     // nested: a savepoint inside 'import
insert staging other;
rollback 'import;                 // undoes both, and ends both
```

- A `begin` inside an open transaction starts a nested one, which is a
  savepoint. A label, `'name`, is optional. `commit` and `rollback` with no
  label act on the innermost transaction.
- Committing a nested transaction merges its changes into the enclosing
  one. Only committing the outermost makes them durable.
- `rollback 'name` undoes everything since that `begin`, and ends that
  transaction and every one begun inside it.
- A label is in scope from its `begin` until its transaction ends. Naming
  one that is not is an error (§14).
- Bare `begin`, `commit` and `rollback` are only allowed at the top level
  of a script or session, as declarations are (§9); elsewhere they are
  `syntax.not_at_top_level`. Procedures use `transaction` blocks, which nest
  within the caller's transaction and cannot split it. So no procedure can
  leave a transaction open after it returns.

### 11.1 Transaction blocks

A `transaction` block is an expression. Reaching its end commits it, and
its value is its last expression:

```
let added = transaction 'tx {
  let added = insert orders [ ... ];
  if count(added) = 0 { rollback 'tx none }
  some(added)
};
```

- `commit 'tx v` and `rollback 'tx v` leave the block `'tx` with the value
  `v`, as Rust's `break 'label v` leaves a block. Without `v` the value is
  `{}`, and without a label they act on the innermost block.
- Every way out of a block must give the same type. `commit` and `rollback`
  never produce a value where they stand, so they fit anywhere, such as an
  `if` with no `else`.
- Labels on blocks are lexical. A nested block can name an outer one, and
  `rollback 'outer` from inside it leaves both.
- A block inside an open transaction is nested, so its `commit` merges
  into the enclosing transaction (§11).
- `rollback` is for expected outcomes, such as "nothing to do, so undo".
  Failures are panics, which no block can catch (§14).

## 12. Namespaces and privileges

Authentication (how a connection proves which role it is) is out of scope
for this document. It belongs to the wire protocol, not the language. Notes for when
it comes up:

- It is likely to use public keys, a password exchange, or both, not OAuth.
  It must be strong from the first release.
- Roles live in the catalog, so the order of work is a bootstrap: first a
  system with fixed roles for testing, then authentication that reads roles
  from the queryable catalog (§12.4).

### 12.1 Namespaces

```
stored namespace shared;
stored namespace app;

stored type shared::email = str where self.contains("@");
stored let app::users: relation { id: uuid, email: shared::email } key { id };

use shared::email;     // then `email` alone names shared::email
```

- A namespace holds stored objects. A path such as `app::users` names one.
  `a::b::c` is allowed, but it is only a longer name: a namespace gives no
  special access to the ones under it.
- A name is looked up through `use` first, then in the current namespace,
  then in the standard library. An explicit import always wins, so a name
  the standard library adds later cannot take over a name a script
  imported. A `use` that hides an object in the current namespace draws a
  warning.
- A stored object's names are resolved once, when it is declared, with
  the `use`s and the namespace in effect there, and the catalog keeps the
  full paths. A caller's `use`s never reach into a view, function,
  procedure or constraint, so no caller can redirect a name that runs
  with its owner's privileges (§12.2). There is no search path like Postgres's
  `search_path`, which tries namespaces in order and lets an object in one
  of them hijack a name meant for another.
- An object can use objects in other namespaces. The dependency rules
  (§9.1) apply across them, `cascade` included.
- An `impl` lives in the namespace of its type (§3.6).
- **Deferred:** moving an object to another namespace, and namespace
  templates (one schema instantiated per tenant).

### 12.2 Roles and privileges

```
stored role analyst;
stored role alice;
grant analyst to alice;                          // alice has analyst's privileges

grant read on app::users to analyst;
grant read, insert, update, delete on namespace app to app_service;
revoke delete on namespace app from app_service;
```

- A role is a user or a group. Granting a role to another gives it that
  role's privileges.
- The privileges are `read`, `insert`, `update` and `delete` on relvars and
  views, `use` on types, functions, procedures and constants, and `alter`
  and `drop` on any object. `create` on a namespace allows declaring
  objects in it. `use` reads as "may access": calling a procedure needs it.
- A grant on a namespace covers everything in it, including objects added
  later. This is the only form of default privileges. There is nothing like
  Postgres's `ALTER DEFAULT PRIVILEGES`: an object that needs different
  access from its neighbours goes in a different namespace.
- Relational assignment (`:=`) to a relvar can add and remove tuples, so it
  needs both `insert` and `delete` on it.
- Every stored object has an owner, the role that declared it.
  `alter app::users owner app_admin;` hands it to another role. Dropping a
  role that still owns objects is an error, so they are handed over first.
- Whoever wrote a name supplies the privileges for it. A stored object
  named in the body of a view, function or procedure is checked against
  the owner, who wrote it. A relvar passed as a `ref` argument is checked
  against the caller, who named it at the call site. So:
  - A role that may read a view need not be able to read the relvars under
    it. That is how rows and attributes are hidden (§12.3).
  - A procedure that names a relvar is the only way in to it for roles
    that may call the procedure but have no privileges on the relvar:

    ```
    stored fn bank::transfer!(from: account_no, to: account_no, amount: money) {
      ...                                  // checks and updates bank::accounts
    }

    grant use on bank::transfer! to tellers;    // and nothing on bank::accounts
    ```

  - A procedure that takes its relvars as `ref` arguments, as a general
    utility does, can do to them only what the caller could.
- There is no per-procedure switch, like Postgres's `SECURITY DEFINER`.
  Postgres's usual risk there, an object planted on the `search_path`, does
  not arise: Rocoto has no search path (§12.1), and parameters never become
  syntax (§13.1).
- Constraints run with the database's privileges, so a constraint is always
  checked whoever makes the change.
- `current_role()` gives the role of the connection, as a `role_name`.
  Like `now()`, it is fixed for the transaction (§10.1), so it can be used
  in views and functions, but not in constraints.
- `role_name` is a built-in type, so a role cannot be compared with an
  email or any other `str` by mistake. `role_name("alice")` makes one; it
  does not check that the role exists. Data that must name a real role
  says so with a foreign key into `sys::roles` (§12.4). Then dropping a
  role that is still named there is an error, and so the role's name
  cannot be reused while old data still points at it. Without the foreign
  key the name is only a value, as an audit log of dropped roles needs.

#### The database, and granting

```
grant create on database to platform;            // may create namespaces
grant roles on database to hr;                   // may create, drop and alter roles
grant read on namespace app to team_lead with grant;
revoke read on namespace app from team_lead cascade;
```

- A new database has one role, `admin`, which is a superuser. A superuser
  skips privilege checks, so it covers objects created later. Only a
  superuser can make another, and the last one cannot be removed.
- `create` on the database allows creating namespaces, and `roles` on it
  allows creating, dropping and altering roles. They are separate, so that
  a role can manage people without creating namespaces, or the reverse.
- The owner of an object can grant any privilege on it. The owner of a
  namespace can also alter, drop and grant on everything in it, whoever
  declared each object: a namespace's owner administers it.
- Anyone else can pass a privilege on only if it was granted `with grant`.
  Nobody can grant what they do not have.
- Granting a role needs ownership of it, or membership `with grant`. This
  is the strongest grant there is, because it gives everything the role
  holds.
- Revoking a privilege that was passed on is an error that lists the
  grants made from it. `revoke ... cascade` revokes those too.

### 12.3 Multi-tenancy

There are two patterns, and both work.

**A namespace per tenant.** Each tenant gets the same objects in its own
namespace, and a grant on the namespace is the whole boundary:

```
stored namespace acme;
stored let acme::projects: relation { pno: pno, name: str } key { pno };
grant read, insert, update, delete on namespace acme to acme_users;
```

The isolation is strong and easy to see. But the schema is repeated for
each tenant, and so is every change to it. This suits a few tenants.

**Shared relvars with a `tenant` attribute.** Every tenant's rows are in one
relvar, and tenants never get a grant on it. They use a view that keeps
only their own rows:

```
stored type tenant_id = str;

// Every project, for every tenant. Only the owner can read it.
stored let app::projects: relation { tenant: tenant_id, pno: pno, name: str }
  key { tenant, pno };

// Which tenant each role belongs to.
stored let app::tenant_roles: relation { role: role_name, tenant: tenant_id }
  key { role }
  foreign key { role } in sys::roles;

stored fn app::current_tenant() -> tenant_id {
  sole(app::tenant_roles where role = current_role()).tenant
}

// What a tenant sees: its own projects, without the `tenant` attribute.
stored virtual let portal::projects: _ key { pno } =
  (app::projects where tenant = app::current_tenant()) { ... except { tenant } };

// Every tenant's users get this role. It is the only grant they need.
stored role tenant_users;
grant read, insert, update, delete on portal::projects to tenant_users;

// Setting up a user: alice works for acme.
stored role alice;
grant tenant_users to alice;
insert app::tenant_roles [ { role: role_name("alice"), tenant: tenant_id("acme") } ];
```

Two separate facts are recorded. The grant of `tenant_users` lets alice use
the portal at all. Her tuple in `app::tenant_roles` says whose rows she
sees there. A new tenant needs no new grants or roles, only tuples in
`app::tenant_roles`.

When alice reads `portal::projects`, she sees only acme's projects, as
`relation { pno, name }`:

```
portal::projects where name = "Roadmap"          // acme's only
insert portal::projects [ { pno: pno(7), name: "Launch" } ];
// stored in app::projects as { tenant: tenant_id("acme"), pno: pno(7), name: "Launch" }
```

- The view runs with its owner's privileges (§12.2), so it can read
  `app::projects` although the tenant cannot.
- The insert works because the view fixes `tenant` to one value, so the
  removed attribute can be filled in. The view update rules (§9) need to
  say this: an attribute that a view removes, but whose value its
  restriction fixes, is filled in on insert.
- A role in `tenant_users` with no tuple in `app::tenant_roles` gets an
  error from `sole`, not every tenant's rows. The view fails
  closed.
- `app::current_tenant()` reads a relvar, which a function may do. Unlike
  `now()`, it is not fixed for the transaction: a statement after an update
  to `app::tenant_roles` sees that update, as every read does. Within one
  statement it gives one answer.
- There is one schema and one migration for every tenant. This suits many
  tenants.
- The foreign key into `sys::roles` (§12.4) means alice's role cannot be
  dropped while her tuple is there. Dropping it in the same transaction as
  deleting her tuple works, because constraints are checked at commit.
  Without the foreign key, a later role that happened to be called alice
  would see acme's rows.

### 12.4 The catalog

The catalog is ordinary relvars in a namespace of its own, `sys`. They are
read with the same language as any other data, and can be joined with it:

```
// Everything alice owns.
sys::objects where owner = role_name("alice")

// Roles that belong to no tenant.
sys::roles { role } !~ app::tenant_roles
```

- `sys` is made with the database and cannot be dropped. Nobody declares
  objects in it, a superuser included.
- Its relvars are read-only. They change only through declarations and
  grants: `stored`, `alter`, `drop`, `grant` and `revoke`. An `insert` into
  `sys::roles` is an error that says to use `stored role`.
- Every role can read them, but sees only the rows about itself: objects
  it owns or holds a privilege on, the roles it is or belongs to, and
  grants made to or by it. They are views that keep the rows for
  `current_role()`, so one tenant never sees another's namespaces, and a
  tool can show any role its own objects.
- `grant read on namespace sys` lifts the filter and shows every row, as a
  superuser sees. The names stay the same either way, so a tool needs no
  second set of queries for administrators.
- User data can have foreign keys into them, as `app::tenant_roles` does.
  A declaration that would break one is an error, like any other change
  that breaks a constraint.
- Their schema is part of the language, documented with it and versioned
  with it, not an internal detail that changes between releases. Catalog
  types such as `role_name` and an enum of object kinds come with it.

A sketch of what it holds; the exact schema is still to be written:

| Relvar | Holds |
|---|---|
| `sys::namespaces` | each namespace and its owner |
| `sys::roles` | each role (as `role`), and whether it is a superuser |
| `sys::role_members` | which roles are granted which, and `with grant` |
| `sys::objects` | each stored object: namespace, name, kind and owner |
| `sys::attributes` | each relvar's and type's attributes and their types |
| `sys::keys`, `sys::foreign_keys` | each key and foreign key |
| `sys::types` | each user type: what it is defined as, and its `where` condition |
| `sys::variants` | each enum variant and its fields |
| `sys::constraints` | each stored constraint and its expression |
| `sys::grants` | each privilege, its grantee and grantor, and `with grant` |
| `sys::dependencies` | which object depends on which (§9.1) |

Postgres lets every role read the whole catalog. In one database shared by
tenants, that would show each tenant the others' namespaces and roles.

## 13. Results and clients

Every top-level statement gives a result, a value that is sent to the
client with its Rocoto type. A relation is only one kind of
result:

```
my_sequence.next!()           // 42 : i64
order_count                   // the variable's value
sole(s where sno = sno("S1")) // a tuple
s order by { sno }            // an array, in order
s where city = "Paris"        // a relation
insert s [ ... ]              // the tuples it added (§8)
x := 5                        // {}, which shows nothing
```

- At the top level, `;` separates statements. It does not discard a value
  as it does inside a block (§10), so a script that ends each statement
  with `;` still shows each result. Assignments and declarations give
  `{}`, which the client shows as nothing.
- Each result goes over Flight as record batches, with metadata giving its
  kind and Rocoto type. A scalar is one row with one column. A tuple is one
  row. An array is rows in order. A relation is rows in any order, and
  `{}` is an empty result marked as such.
- The REPL is an ordinary client. It shows a scalar with its type, a tuple
  as one record, an array as a numbered table and a relation as a table
  with a count of its tuples. Every value, in a table or alone, is written
  as it would be in code: `qty(10)`, `some(none)`,
  `weapon::crossbow(arrow::flint)`, `"Paris"`.
- A client library does the same per call, and maps each kind to the
  language's own values. In Ruby, for example, `db.eval("my_sequence.next!()")`
  gives an `Integer`, a tuple a `Hash`, a relation a `Set` of `Hash`es, an
  array an `Array`, and `{}` gives `nil`.

Enum values, `option` and `result` included, cross in a tagged form that
loses nothing, in both directions. `bool` is the exception: it crosses as
a native Boolean (§3.1), as `auto: false` does below. Many client languages, such as Ruby and
TypeScript, have no enums of their own, and this form suits them all:

```
arrow::flint                       { kind: "flint" }
weapon::crossbow(arrow::flint)     { kind: "crossbow", fields: [{ kind: "flint" }] }
weapon::rifle { caliber: 7.62, auto: false }
                                   { kind: "rifle", fields: { caliber: 7.62, auto: false } }
some(none)                         { kind: "some", fields: [{ kind: "none" }] }
some([])                           { kind: "some", fields: [[]] }
ok(5)                              { kind: "ok", fields: [5] }
```

- The variant's name is in `kind`, never the type's name. Its fields are
  in `fields`: an array for positional fields, even just one, and an
  object for named fields. A unit variant has no `fields`, and
  `"fields": []` is rejected on input, so every value has exactly one
  form.
- The form describes itself. A reader needs no type to tell a unit
  variant from the others, or positional fields from named ones, and a
  field's name can never clash with `kind`.
- On the wire an enum is an Arrow struct, and the metadata gives its
  Rocoto type. Its `kind` field is the variant's name, dictionary-encoded.
  Its `fields` struct has a child for each variant with fields, named
  after the variant, which holds that variant's fields and is null unless
  that variant was taken:

  ```
  Struct {
    kind:   Dictionary<u8, Utf8>                    // "fists" | "crossbow" | "rifle"
    fields: Struct {
      crossbow: Struct { 0: i64 }?                  // null unless kind = "crossbow"
      rifle:    Struct { caliber: f64, auto: bool }?
    }
  }
  ```

  Positional fields are named by position, `0`, `1` and so on, as in
  `crossbow: Struct { 0: i64 }`. A named field's name is never all digits
  (§3.2), so a reader can always tell positional fields from named ones,
  and turn them into the array of the tagged form. A field that is itself an enum is that enum's
  own struct, so `weapon::crossbow(arrow::flint)` nests one inside the
  other.

  An enum whose variants have no fields is just its `kind`. This matches
  the tagged form above: `kind` is `kind`, and the child of `fields` that
  is not null is `fields`. Variant names sit one level below `kind`, so a
  variant may itself be called `kind` or `fields`. Any Arrow reader shows it sensibly without knowing Rocoto's
  types, and it is close to how the engine holds enums, so sending one
  copies no values. A null child is not a value, only a variant not taken,
  so the rule of no nulls (§1) still holds. Arrow's union type was
  considered, but it is less widely supported and costs a conversion in
  each direction.
- `some(none)` and `none` stay different, so a value read from one result
  can be sent back as a parameter (§13.1) and mean the same thing.
- A client library can offer conveniences on top, such as a method that
  turns an `option` into its value or `nil`. The caller asks for that
  explicitly; it is not what a result gives by default.
- A client can generate its language's types from the catalog (§12.4). In
  TypeScript the tagged form is then a discriminated union, which
  `switch (w.kind)` narrows and checks for exhaustiveness. Ruby's pattern
  matching (`case w in { kind: "crossbow", fields: [a] }`) needs nothing
  generated.

#### Attribute order

A heading is a set (§3.3), but a result is shown as a table, and Arrow's
columns come in an order. So every result has a display order for its
attributes. It is presentation only: no type, comparison, join or key ever
sees it, and two relations that differ only in it are equal.

```
stored let readings: relation { site: str, taken: timestamp, temp: f64 } key { site, taken };

readings                                       // site, taken, temp: as declared
readings where temp > 30.0                     // site, taken, temp: kept
readings { temp, site }                        // temp, site: as written
readings rename { temp -> `Temp (°C)` }        // site, taken, `Temp (°C)`: renamed in place
readings join sites                            // every attribute, in name order
(readings join sites) { `Site`: name, `Temp (°C)`: temp }   // `Site`, `Temp (°C)`
```

- A relvar, a stored variable and a type show their attributes in the
  order their declaration wrote them, as SQL's `SELECT *` does.
  `alter … add` puts new attributes last.
- A brace form (§7.2) shows them in the order it writes them. A bare
  `...` shows the input's remaining attributes at its place, in the
  input's order: those that `except` does not remove and the form does
  not move. An entry moves an attribute when its value is that attribute,
  unchanged: `sno`, or `sno: sno`. So `r { sno, ... }` moves `sno` to the
  front. Any other value for a name that `...` still brings is the
  clash of §7.2: `s { ..., status: 0 }` is an error, and changing a value
  is `update`'s job. `s { ... except { status }, status: 0 }` removes it
  first, so it is fine, and shows the new `status` where it is written.
- A spread of a value, `...t`, shows `t`'s attributes at its place, in
  `t`'s order. It is not a rest, so a name it shares with the rest of the
  form is still a clash (§3.4): `r { ...supplier, sno }` is an error if
  `supplier` has `sno`.
- What keeps the heading keeps the order: `where`, `order by`, `offset`
  and `limit`, `sole`, and the operators that need matching headings or
  return their left operand's, `|`, `&`, `-`, `^`, `=~` and `!~`, which
  take the order of their left operand. `insert`, `delete` and `update`
  return their tuples (§8) in their relvar's order.
- `rename` keeps each attribute where it was, under its new name. Its
  expansion in §7.3 is the same relation, but would put the new name
  last, so it is the shorthand that says the order.
- Everything else that builds a heading, such as `join`, `*`, `compose`,
  `group`, `ungroup` and `traverse`, shows its attributes in name order.
  Names are compared by their Unicode code points, one after another,
  with no case folding and no locale, so `B` comes before `a`, `Z` before
  `é`, and every client sees the same order. A final brace form gives
  any other order.
- The same rules apply inside: a relation-valued attribute, a tuple and an
  array of tuples have an order for their own attributes.
- The order is worked out from the code, by the checker, never from the
  values. So a relation or an array has one order for all its tuples,
  at every depth, as its one Arrow schema needs, and a computed relation
  gets its order from the operators that built it, whatever its tuples
  hold.
- Where values from several places meet, the first written that has an
  order there decides, at every depth: the first tuple of a literal, the
  first branch of an `if` or a `match`, the left operand of `|`. One with
  no tuple at that depth, such as a `none`, gives none, so in
  `[{ v: none }, { v: some({ b: 1, a: 2 }) }]` the `v`s show `b, a`. If
  none has an order, it is name order. So
  `[{ a: 1, b: 2 }, { b: 3, a: 4 }]` shows `a, b`, and in
  `[{ v: relation { b: i64, a: i64 } [] }, { v: relation [{ a: 1, b: 2 }] }]`
  every `v` shows `b, a`, from the first `v`'s written type.
- A function passes order through. A parameter takes its argument's
  order, and a type written on a parameter or a result says which
  attributes there are, not their order: `big(r)` in §3.5 shows `r`'s
  order, though its parameter type writes `qty` first. Each call is
  checked with its own arguments' orders, as a generic function is
  instantiated at each call (§3.5).
- Where nothing in the code gives an order, it is name order. A request
  parameter (`$x`, §13.1) is one such place: its value arrives with the
  request, and the order a client sent it in is data, not code. So a
  prepared `id($x)` shows `$x`'s attributes in name order.
- An empty literal takes its written type's order, as in
  `relation { sno: sno, city: str } []`, or, with no type written, name
  order.

So a query gets the columns people read from one final brace form or
`rename`, with quoted names for the titles (§2). Clients keep the order:
the Arrow schema lists the columns in it, and a client library builds its
records in it, as a Ruby `Hash` keeps the order of its keys.

### 13.1 Parameters

A client passes values separately from the script's text, by
name, so a value can never become syntax. The script reads each one as
`$name`:

```
users where email = $email and created > $since
```

```ruby
db.eval("users where email = $email and created > $since",
        email: "a@example.com", since: Date.new(2026, 1, 1))
```

- `$` is used for nothing else, so `$email` cannot be hidden by an
  attribute, a variable or a namespace of the same name. `email = $email`
  is unambiguous.
- A parameter takes its type from where it is used, as a literal does
  (§3.1). In `users where id = $id`, `$id` is a `user_id`, because that is
  what `=` with `id` expects. The server converts the value it was sent,
  checking the type's `where`, and rejects the request before running
  anything if a value is missing, extra, or cannot be converted.
- Where nothing gives a type, as in `$a + $b` alone, a parameter has the
  type its value has on the wire, such as `str` or `i64`. A constructor
  says otherwise: `qty($n) + qty($m)`.
- A parameter used in two places must get the same type from both.
- So a script needs no declarations, and is one statement when its query
  is. It can be prepared once, type-checked, and run many times with
  different values, as Flight SQL's prepared statements are. Preparing
  happens before any value is sent, so every parameter must then get its
  type from where it is used: `$a + $b` alone can be run, but not
  prepared.
- Parameters exist only for the request, so no stored object can use them
  (§9).

A client sends only names and values, never types. Where the wire type is
not the one wanted, the script converts it, as other databases' clients do
with a cast.

## 14. Errors

### 14.1 Panics

A failure at run time is a panic. It aborts the whole request, and nothing
can catch it: there is no `try`.

- A key or constraint violation, division by zero, overflow,
  `sole` on a relation without exactly one tuple, and `next!()`
  on an exhausted sequence all panic. So does `panic("message")`, which,
  like `rollback`, fits wherever a value is expected.
- A panic undoes everything not yet committed: the request's transaction
  with all its nested ones, or, if the session began a transaction in an
  earlier request, that whole transaction. Undoing only an inner block
  would amount to catching it.
- The client gets an error (§14.3). If it has already received results of
  earlier statements, the error says they were undone.
- Pure code can panic, as division by zero shows, so a function that may
  panic is still a function.

### 14.2 Results

`result<T, E>` is a built-in enum, `enum { ok(T), err(E) }`, for failures
that the caller is expected to handle. It is an ordinary value: an `err`
that reaches the client is sent like any other value, not turned into an
abort. A script turns one into a panic explicitly:

```
let id = parse_id($text).expect("not a valid id");    // panics on err
let n = parse_count($text).unwrap();                 // panics with a default message
```

**Deferred:** Rust's `?` for passing an `err` on. `?` already means both a
predicate name and `T?`.

### 14.3 Error codes

Every error has a code: a dotted name whose first part is its category.
A client can handle a category with a prefix check, without listing every
code. A code is never reused or given a new meaning, and it is the
contract: messages can change.

| Category | Found | Examples | The client usually |
|---|---|---|---|
| `syntax` | parsing | `syntax.unexpected_token`, `syntax.unterminated_string` | fixes the script |
| `name` | resolving names | `name.unknown`, `name.ambiguous` | fixes the script |
| `type` | type checking | `type.mismatch`, `type.not_exhaustive`, `type.heading_clash` | fixes the script |
| `param` | binding parameters | `param.missing`, `param.unexpected`, `param.invalid` | fixes the call |
| `privilege` | checking access | `privilege.denied` | escalates |
| `constraint` | running | `constraint.key`, `constraint.foreign_key`, `constraint.type`, `constraint.named` | reports it |
| `runtime` | running | `runtime.division_by_zero`, `runtime.overflow`, `runtime.cardinality`, `runtime.exhausted`, `runtime.panic` | reports it, or fixes the code |
| `schema` | changing the schema | `schema.dependency`, `schema.incompatible` | fixes the change |
| `transaction` | running | `transaction.conflict`, `transaction.no_label` | retries a `conflict` |
| `system` | anywhere | `system.io`, `system.internal` | retries later, or reports a bug |

- The first five are found before anything runs, so nothing has changed.
  The rest happen while the request runs, and it is undone.
- `transaction.conflict` is the one error a client should simply retry.
  Under MVCC it is common, so a driver can retry it automatically, but only
  if the request committed nothing before the conflict. A request that
  commits one transaction and then conflicts in a later one must not be
  replayed whole, because the first would then be applied twice.
- Nor can a driver retry a request alone when it ran inside a transaction
  that an earlier request began. The conflict undoes that whole
  transaction (§14.1), earlier requests included, so the driver reports
  the conflict, and the caller replays the transaction from its `begin`.

Every error carries:

- `code`, as above;
- `message`, for people;
- `spans`, where in the script, with labels, as rustc shows them;
- `help`, an optional suggestion, such as "did you mean `tuple { ...shipment }`?";
- `details`, fields particular to the code: for `constraint.key`, the
  relvar, the key and the values that clashed;
- `statement` and `undone`: which statement failed, and whether results
  already sent were undone.

Each code has a page of documentation, which the CLI shows with
`rocoto explain constraint.key`, as `rustc --explain` does.

## 15. Tutorial D coverage

| Tutorial D | Rocoto |
|---|---|
| `VAR ... BASE/REAL RELATION ... KEY` | `stored let x: relation {...} key {...}` |
| `INIT` | `= value` |
| `VAR ... VIRTUAL` | `virtual let x: _ key {...} = expr` |
| `TYPE ... POSSREP` | `type x = base where ...`, or `enum` (with different meaning, §3.2) |
| `CONSTRAINT` | `stored constraint x = expr` |
| `FOREIGN KEY ... REFERENCES` | `foreign key {...} in r` |
| `UNION INTERSECT MINUS XUNION TIMES` | `\| & - ^ *` |
| `D_UNION I_MINUS` | `disjoint_union`, `included_minus` |
| `JOIN COMPOSE` | `join`, `compose` |
| `MATCHING`, `NOT MATCHING` | `=~`, `!~` |
| projection, `ALL BUT`, `EXTEND` | `{ a, b }`, `{ ... except {...} }`, `{ ..., x: e }` |
| `RENAME` | `rename`, sugar for the brace form (§7.3) |
| `WRAP UNWRAP` | the brace form, with no keywords (§7.3) |
| `SUMMARIZE` | `group ... by` then the brace form (§7.4) |
| `GROUP UNGROUP` | `group ... by`, `ungroup` |
| `TUPLE FROM`, `FROM`, `THE_` | `sole(r)`, `t.a`, `a.street`, pattern matching |
| `TABLE_DEE`, `TABLE_DUM` | `DEE`, `DUM` |
| read-only and update operators | `fn`, `fn name!` |
| `ORDERED`, `ORDINAL` | the protocols `ordered` and `discrete` |
| `DIVIDEBY` | `group`, then `>=` (§7.4) |
| `TCLOSE` | `traverse { a -> b }` (§7.8) |
| `INSERT`, `D_INSERT` | `s := s \| r`, `insert` (§8) |
| `I_DELETE` | `delete`, which returns what it removed (§8) |
| `IMAGE_IN` | deferred (§7.7) |
