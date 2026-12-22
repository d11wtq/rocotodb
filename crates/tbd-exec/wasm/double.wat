;; TWICE(N INTEGER) RETURNS INTEGER: 2 * N + 1. Almost no work per row, so
;; the benchmark sees the cost of crossing into WASM.
(module
  (memory (export "memory") 1)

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

  (func $twice (param $n i64) (result i64)
    (i64.add (i64.mul (local.get $n) (i64.const 2)) (i64.const 1)))

  (func (export "row") (param i64) (result i64)
    (call $twice (local.get 0)))

  (func (export "run") (param $in i32) (param $n i32) (param $out i32)
    (local $i i32)
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (i64.store
          (i32.add (local.get $out) (i32.shl (local.get $i) (i32.const 3)))
          (call $twice
            (i64.load (i32.add (local.get $in) (i32.shl (local.get $i) (i32.const 3))))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $next))))
)
