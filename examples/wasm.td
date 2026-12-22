// Operators whose bodies are WebAssembly, run in a sandbox one batch of
// rows at a time. Run after users_orders.td, which declares Users and
// Orders.
//
// An operator whose body is a single expression is inlined into its
// callers. One that needs loops or local state can be written in WASM
// instead (by hand, for now: in the end, Tutorial D compiled on the
// server). The module meets the contract in crates/tbd-exec/src/wasm.rs.
// It is given in the WASM text format, as a string, so its quotes are
// escaped.

// How many Collatz steps take N to 1: a loop that no expression can write.
OPERATOR STEPS (N INTEGER) RETURNS INTEGER WASM FOREIGN "
;; STEPS(N INTEGER) RETURNS INTEGER: how many Collatz steps take N to 1.
;; A loop with local state: an operator that inlining cannot express.
(module
  (memory (export \"memory\") 1)

  ;; One region at 1024, grown to fit: valid until the next call.
  (func (export \"alloc\") (param $bytes i32) (result i32)
    (local $pages i32)
    (local.set $pages
      (i32.div_u (i32.add (i32.add (local.get $bytes) (i32.const 1024)) (i32.const 65535))
                 (i32.const 65536)))
    (if (i32.gt_u (local.get $pages) (memory.size))
      (then
        (if (i32.eq (memory.grow (i32.sub (local.get $pages) (memory.size))) (i32.const -1))
          (then unreachable))))
    (i32.const 1024))

  (func $steps (param $n i64) (result i64)
    (local $count i64)
    (block $done
      (loop $next
        (br_if $done (i64.le_s (local.get $n) (i64.const 1)))
        (local.set $n
          (if (result i64) (i64.eqz (i64.and (local.get $n) (i64.const 1)))
            (then (i64.shr_s (local.get $n) (i64.const 1)))
            (else (i64.add (i64.mul (local.get $n) (i64.const 3)) (i64.const 1)))))
        (local.set $count (i64.add (local.get $count) (i64.const 1)))
        (br $next)))
    (local.get $count))

  ;; One row per call: only for comparison in the benchmark.
  (func (export \"row\") (param i64) (result i64)
    (call $steps (local.get 0)))

  ;; One batch per call.
  (func (export \"run\") (param $in i32) (param $n i32) (param $out i32)
    (local $i i32)
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (i64.store
          (i32.add (local.get $out) (i32.shl (local.get $i) (i32.const 3)))
          (call $steps
            (i64.load (i32.add (local.get $in) (i32.shl (local.get $i) (i32.const 3))))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $next))))
)
" END OPERATOR;

// How many ASCII vowels S holds.
OPERATOR VOWELS (S CHAR) RETURNS INTEGER WASM FOREIGN "
;; VOWELS(S CHAR) RETURNS INTEGER: how many ASCII vowels S holds. Shows a
;; variable-width argument: Arrow's offsets, then the UTF-8 they index.
(module
  (memory (export \"memory\") 1)

  (func (export \"alloc\") (param $bytes i32) (result i32)
    (local $pages i32)
    (local.set $pages
      (i32.div_u (i32.add (i32.add (local.get $bytes) (i32.const 1024)) (i32.const 65535))
                 (i32.const 65536)))
    (if (i32.gt_u (local.get $pages) (memory.size))
      (then
        (if (i32.eq (memory.grow (i32.sub (local.get $pages) (memory.size))) (i32.const -1))
          (then unreachable))))
    (i32.const 1024))

  (func $vowel (param $b i32) (result i32)
    (local.set $b (i32.or (local.get $b) (i32.const 32))) ;; lower case
    (i32.or
      (i32.or (i32.eq (local.get $b) (i32.const 97)) (i32.eq (local.get $b) (i32.const 101)))
      (i32.or
        (i32.or (i32.eq (local.get $b) (i32.const 105)) (i32.eq (local.get $b) (i32.const 111)))
        (i32.eq (local.get $b) (i32.const 117)))))

  (func (export \"run\") (param $offsets i32) (param $data i32) (param $n i32) (param $out i32)
    (local $i i32) (local $j i32) (local $end i32) (local $count i64)
    (block $rows_done
      (loop $row
        (br_if $rows_done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $j
          (i32.load (i32.add (local.get $offsets) (i32.shl (local.get $i) (i32.const 2)))))
        (local.set $end
          (i32.load (i32.add (local.get $offsets)
                             (i32.shl (i32.add (local.get $i) (i32.const 1)) (i32.const 2)))))
        (local.set $count (i64.const 0))
        (block $chars_done
          (loop $char
            (br_if $chars_done (i32.ge_u (local.get $j) (local.get $end)))
            (if (call $vowel (i32.load8_u (i32.add (local.get $data) (local.get $j))))
              (then (local.set $count (i64.add (local.get $count) (i64.const 1)))))
            (local.set $j (i32.add (local.get $j) (i32.const 1)))
            (br $char)))
        (i64.store (i32.add (local.get $out) (i32.shl (local.get $i) (i32.const 3)))
                   (local.get $count))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $row))))
)
" END OPERATOR;

// WASM operators are called like any other.
EXTEND Users : { vowels := VOWELS(name) } { name, vowels };

EXTEND Orders : { steps := STEPS(total) } { order_id, total, steps };

// And from operators that are inlined.
OPERATOR WORDY (S CHAR) RETURNS BOOLEAN; RETURN VOWELS(S) > 1; END OPERATOR;

(Users WHERE WORDY(name)) { name };
