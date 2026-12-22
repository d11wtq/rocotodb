//! What it costs to run an operator's body as WASM, against native code.
//!
//!   cargo run --release -p tbd-exec --example wasm_bench
//!
//! Two operators: TWICE (2 * N + 1, almost no work, so the cost of crossing
//! into WASM shows) and STEPS (Collatz steps, a loop of ~100 iterations per
//! row). Each runs over the same rows, in batches as DataFusion would give
//! them, in five ways:
//!
//! - native: the same function in Rust;
//! - per batch, as shipped: `tbd_exec::wasm`, a fresh instance per batch,
//!   with fuel;
//! - per batch, reused: one instance for every batch, with fuel;
//! - per batch, no fuel: one instance, on an engine that doesn't count steps;
//! - per batch, epochs: one instance, interrupted by a timer (wasmtime's
//!   epoch interruption) rather than by counting steps;
//! - per row: one instance, one call into WASM per row.

use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

use datafusion::arrow::array::{ArrayRef, Int64Array};
use tbd_core::ScalarType;
use tbd_exec::wasm::WasmOperator;
use wasmtime::{Config, Engine, Instance, Module, Store, TypedFunc};

const ROWS: usize = 1 << 20;
const BATCH: usize = 8192;

fn twice(n: i64) -> i64 {
    n.wrapping_mul(2).wrapping_add(1)
}

fn steps(mut n: i64) -> i64 {
    let mut count = 0;
    while n > 1 {
        n = if n % 2 == 0 {
            n / 2
        } else {
            n.wrapping_mul(3).wrapping_add(1)
        };
        count += 1;
    }
    count
}

/// The best of five runs of `f`, in nanoseconds per row.
fn time(mut f: impl FnMut()) -> f64 {
    let best = (0..5)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .min()
        .unwrap_or(Duration::ZERO);
    best.as_nanos() as f64 / ROWS as f64
}

/// How a runaway loop would be stopped.
#[derive(Clone, Copy, PartialEq)]
enum Limit {
    Fuel,
    Epoch,
    None,
}

/// One instance, kept for every call.
struct Reused {
    store: Store<()>,
    instance: Instance,
    alloc: TypedFunc<i32, i32>,
    run: TypedFunc<(i32, i32, i32), ()>,
    row: TypedFunc<i64, i64>,
}

impl Reused {
    fn new(source: &str, limit: Limit) -> Self {
        let mut config = Config::new();
        config.consume_fuel(limit == Limit::Fuel);
        config.epoch_interruption(limit == Limit::Epoch);
        let engine = Engine::new(&config).unwrap();
        let module = Module::new(&engine, source).unwrap();
        let mut store = Store::new(&engine, ());
        match limit {
            Limit::Fuel => store.set_fuel(u64::MAX).unwrap(),
            Limit::Epoch => store.set_epoch_deadline(u64::MAX),
            Limit::None => {}
        }
        let instance = Instance::new(&mut store, &module, &[]).unwrap();
        Reused {
            alloc: instance.get_typed_func(&mut store, "alloc").unwrap(),
            run: instance.get_typed_func(&mut store, "run").unwrap(),
            row: instance.get_typed_func(&mut store, "row").unwrap(),
            store,
            instance,
        }
    }

    fn batch(&mut self, input: &[i64]) -> i64 {
        let n = input.len();
        let base = self.alloc.call(&mut self.store, (n as i32) * 16).unwrap() as usize;
        let memory = self.instance.get_memory(&mut self.store, "memory").unwrap();
        let bytes: Vec<u8> = input.iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.data_mut(&mut self.store)[base..base + n * 8].copy_from_slice(&bytes);
        let out = base + n * 8;
        self.run
            .call(&mut self.store, (base as i32, n as i32, out as i32))
            .unwrap();
        // Read the results back, as the real path does.
        let (rows, _) = memory.data(&self.store)[out..out + n * 8].as_chunks::<8>();
        rows.iter().map(|c| i64::from_le_bytes(*c)).sum()
    }
}

fn main() {
    let batches: Vec<Vec<i64>> = (0..ROWS as i64)
        .collect::<Vec<_>>()
        .chunks(BATCH)
        .map(|c| c.to_vec())
        .collect();
    let arrays: Vec<ArrayRef> = batches
        .iter()
        .map(|b| Arc::new(Int64Array::from(b.clone())) as ArrayRef)
        .collect();

    println!("{ROWS} rows in batches of {BATCH}; nanoseconds per row, best of 5\n");
    println!(
        "{:<8} {:>8} {:>12} {:>8} {:>8} {:>8} {:>8}",
        "", "native", "per batch", "reused", "no fuel", "epochs", "per row"
    );
    for (name, source, native) in [
        (
            "TWICE",
            include_str!("../wasm/double.wat"),
            twice as fn(i64) -> i64,
        ),
        ("STEPS", include_str!("../wasm/collatz.wat"), steps),
    ] {
        let native_ns = time(|| {
            for b in &batches {
                black_box(b.iter().map(|&n| native(n)).collect::<Vec<_>>());
            }
        });

        let op = WasmOperator::compile(name, vec![ScalarType::Integer], source.as_bytes()).unwrap();
        let shipped_ns = time(|| {
            for a in &arrays {
                black_box(op.call(std::slice::from_ref(a), a.len()).unwrap());
            }
        });

        let mut reused = Reused::new(source, Limit::Fuel);
        let reused_ns = time(|| {
            for b in &batches {
                black_box(reused.batch(b));
            }
        });

        let mut unfuelled = Reused::new(source, Limit::None);
        let no_fuel_ns = time(|| {
            for b in &batches {
                black_box(unfuelled.batch(b));
            }
        });

        let mut epochs = Reused::new(source, Limit::Epoch);
        let epoch_ns = time(|| {
            for b in &batches {
                black_box(epochs.batch(b));
            }
        });

        let per_row_ns = time(|| {
            for b in &batches {
                for &n in b {
                    black_box(reused.row.call(&mut reused.store, n).unwrap());
                }
            }
        });

        println!(
            "{name:<8} {native_ns:>8.2} {shipped_ns:>12.2} {reused_ns:>8.2} {no_fuel_ns:>8.2} {epoch_ns:>8.2} {per_row_ns:>8.2}"
        );
    }

    // What a fresh instance per batch costs on its own.
    let op = WasmOperator::compile(
        "TWICE",
        vec![ScalarType::Integer],
        include_str!("../wasm/double.wat").as_bytes(),
    )
    .unwrap();
    let one: ArrayRef = Arc::new(Int64Array::from(vec![1i64]));
    let start = Instant::now();
    for _ in 0..10_000 {
        black_box(op.call(std::slice::from_ref(&one), 1).unwrap());
    }
    println!(
        "\nA one-row batch (instantiate, alloc, run, read): {:.1} µs",
        start.elapsed().as_nanos() as f64 / 10_000.0 / 1000.0
    );
}
