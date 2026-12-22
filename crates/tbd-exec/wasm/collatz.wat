;; STEPS(N INTEGER) RETURNS INTEGER: how many Collatz steps take N to 1.
;; A loop with local state: an operator that inlining cannot express.
(module
  (memory (export "memory") 1)

  ;; One region at 1024, grown to fit: valid until the next call.
  (func (export "alloc") (param $bytes i32) (result i32)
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
  (func (export "row") (param i64) (result i64)
    (call $steps (local.get 0)))

  ;; One batch per call.
  (func (export "run") (param $in i32) (param $n i32) (param $out i32)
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
