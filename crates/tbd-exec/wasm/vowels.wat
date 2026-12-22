;; VOWELS(S CHAR) RETURNS INTEGER: how many ASCII vowels S holds. Shows a
;; variable-width argument: Arrow's offsets, then the UTF-8 they index.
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

  (func $vowel (param $b i32) (result i32)
    (local.set $b (i32.or (local.get $b) (i32.const 32))) ;; lower case
    (i32.or
      (i32.or (i32.eq (local.get $b) (i32.const 97)) (i32.eq (local.get $b) (i32.const 101)))
      (i32.or
        (i32.or (i32.eq (local.get $b) (i32.const 105)) (i32.eq (local.get $b) (i32.const 111)))
        (i32.eq (local.get $b) (i32.const 117)))))

  (func (export "run") (param $offsets i32) (param $data i32) (param $n i32) (param $out i32)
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
