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
//!
//! Then four ways to get a fresh instance for each batch, all with fuel and
//! the memory cap, each used once and dropped:
//!
//! - on demand: instantiated when the batch arrives, as shipped;
//! - on demand, pooled: the same, with wasmtime's pooling allocator, which
//!   reserves slots for memories and tables up front and wipes a slot for
//!   reuse when its instance is dropped;
//! - background: instantiated ahead of time by one thread and handed over
//!   through a queue, then handed to another thread to drop, so the batch
//!   waits for neither;
//! - background, pooled: both.

use std::hint::black_box;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use datafusion::arrow::array::{ArrayRef, Int64Array};
use tbd_core::ScalarType;
use tbd_exec::wasm::WasmOperator;
use wasmtime::{
    Config, Engine, Instance, InstanceAllocationStrategy, InstancePre, Linker, Module,
    PoolingAllocationConfig, Store, StoreLimits, StoreLimitsBuilder, TypedFunc,
};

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

/// A fresh instance ready for one batch.
struct Ready {
    store: Store<StoreLimits>,
    instance: Instance,
}

/// Fresh instances, one per batch, made on demand or by a background thread.
struct Fresh {
    pre: InstancePre<StoreLimits>,
    /// Background only: instances made ahead, and a bin for used ones.
    queue: Option<(Receiver<Ready>, SyncSender<Ready>)>,
}

impl Fresh {
    fn new(source: &str, pooled: bool, background: bool) -> Self {
        let mut config = Config::new();
        config.consume_fuel(true);
        if pooled {
            let mut pool = PoolingAllocationConfig::new();
            pool.total_core_instances(64)
                .total_memories(64)
                .total_tables(64)
                .max_memory_size(tbd_exec::wasm::MAX_MEMORY)
                .table_elements(tbd_exec::wasm::MAX_TABLE_ELEMENTS);
            config.allocation_strategy(InstanceAllocationStrategy::Pooling(pool));
        }
        let engine = Engine::new(&config).unwrap();
        let module = Module::new(&engine, source).unwrap();
        let pre = Linker::new(&engine).instantiate_pre(&module).unwrap();
        let queue = background.then(|| {
            // A few instances kept ready; the thread blocks when the queue
            // is full and ends when the receiver is dropped.
            let (tx, rx) = sync_channel(4);
            let pre = pre.clone();
            std::thread::spawn(move || while tx.send(Self::make(&pre)).is_ok() {});
            let (bin, used) = sync_channel::<Ready>(4);
            std::thread::spawn(move || used.iter().for_each(drop));
            (rx, bin)
        });
        Fresh { pre, queue }
    }

    fn make(pre: &InstancePre<StoreLimits>) -> Ready {
        let limits = StoreLimitsBuilder::new()
            .memory_size(tbd_exec::wasm::MAX_MEMORY)
            .memories(1)
            .build();
        let mut store = Store::new(pre.module().engine(), limits);
        store.limiter(|l| l);
        let instance = pre.instantiate(&mut store).unwrap();
        Ready { store, instance }
    }

    fn batch(&self, input: &[i64]) -> i64 {
        match &self.queue {
            Some((ready, bin)) => {
                let mut ready = ready.recv().unwrap();
                let out = Self::run(&mut ready, input);
                bin.send(ready).unwrap();
                out
            }
            None => Self::run(&mut Self::make(&self.pre), input),
        }
    }

    /// Runs one batch in `ready`, leaving it to be dropped by the caller.
    fn run(ready: &mut Ready, input: &[i64]) -> i64 {
        let Ready { store, instance } = ready;
        let instance = *instance;
        store.set_fuel(tbd_exec::wasm::FUEL_PER_BATCH).unwrap();
        let alloc: TypedFunc<i32, i32> = instance.get_typed_func(&mut *store, "alloc").unwrap();
        let run: TypedFunc<(i32, i32, i32), ()> =
            instance.get_typed_func(&mut *store, "run").unwrap();
        let n = input.len();
        let base = alloc.call(&mut *store, (n as i32) * 16).unwrap() as usize;
        let memory = instance.get_memory(&mut *store, "memory").unwrap();
        let bytes: Vec<u8> = input.iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.data_mut(&mut *store)[base..base + n * 8].copy_from_slice(&bytes);
        let out = base + n * 8;
        run.call(&mut *store, (base as i32, n as i32, out as i32))
            .unwrap();
        let (rows, _) = memory.data(&*store)[out..out + n * 8].as_chunks::<8>();
        rows.iter().map(|c| i64::from_le_bytes(*c)).sum()
    }
}

/// Mean microseconds for a one-row batch, over 10,000 of them.
fn one_row_us(mut f: impl FnMut()) -> f64 {
    let start = Instant::now();
    for _ in 0..10_000 {
        f();
    }
    start.elapsed().as_nanos() as f64 / 10_000.0 / 1000.0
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

    println!("\nA fresh instance per batch; nanoseconds per row, best of 5\n");
    println!(
        "{:<8} {:>10} {:>10} {:>11} {:>11}",
        "", "on demand", "pooled", "background", "bg, pooled"
    );
    let modes = [(false, false), (true, false), (false, true), (true, true)];
    for (name, source) in [
        ("TWICE", include_str!("../wasm/double.wat")),
        ("STEPS", include_str!("../wasm/collatz.wat")),
    ] {
        let ns: Vec<f64> = modes
            .iter()
            .map(|&(pooled, background)| {
                let fresh = Fresh::new(source, pooled, background);
                time(|| {
                    for b in &batches {
                        black_box(fresh.batch(b));
                    }
                })
            })
            .collect();
        println!(
            "{name:<8} {:>10.2} {:>10.2} {:>11.2} {:>11.2}",
            ns[0], ns[1], ns[2], ns[3]
        );
    }

    // A one-row batch shows the cost of getting an instance on its own.
    let us: Vec<f64> = modes
        .iter()
        .map(|&(pooled, background)| {
            let fresh = Fresh::new(include_str!("../wasm/double.wat"), pooled, background);
            one_row_us(|| {
                black_box(fresh.batch(&[1]));
            })
        })
        .collect();
    println!(
        "{:<8} {:>9.1}µ {:>9.1}µ {:>10.1}µ {:>10.1}µ   (a one-row batch, µs)",
        "1 ROW", us[0], us[1], us[2], us[3]
    );

    // The same, with a pause between batches, as between queries: time to
    // refill the queue. Only the batch itself is timed.
    let us: Vec<f64> = modes
        .iter()
        .map(|&(pooled, background)| {
            let fresh = Fresh::new(include_str!("../wasm/double.wat"), pooled, background);
            let mut total = Duration::ZERO;
            for _ in 0..2_000 {
                // Spin rather than sleep, so the core stays awake.
                let pause = Instant::now();
                while pause.elapsed() < Duration::from_micros(200) {
                    std::hint::spin_loop();
                }
                let start = Instant::now();
                black_box(fresh.batch(&[1]));
                total += start.elapsed();
            }
            total.as_nanos() as f64 / 2_000.0 / 1000.0
        })
        .collect();
    println!(
        "{:<8} {:>9.1}µ {:>9.1}µ {:>10.1}µ {:>10.1}µ   (the same, 200 µs apart)",
        "1 ROW", us[0], us[1], us[2], us[3]
    );

    // Where a one-row batch's time goes: getting an instance, using it
    // (alloc grows memory, then run), and dropping it.
    for pooled in [false, true] {
        let fresh = Fresh::new(include_str!("../wasm/double.wat"), pooled, false);
        let mut phases = [Duration::ZERO; 3];
        for _ in 0..10_000 {
            let t0 = Instant::now();
            let mut ready = Fresh::make(&fresh.pre);
            let t1 = Instant::now();
            black_box(Fresh::run(&mut ready, &[1]));
            let t2 = Instant::now();
            drop(ready);
            let t3 = Instant::now();
            for (p, d) in phases.iter_mut().zip([t1 - t0, t2 - t1, t3 - t2]) {
                *p += d;
            }
        }
        let [make, run, drop] = phases.map(|d| d.as_nanos() as f64 / 10_000.0 / 1000.0);
        println!(
            "{:<20} instantiate {make:.1} µs, use {run:.1} µs, drop {drop:.1} µs",
            if pooled { "pooled:" } else { "on demand:" }
        );
    }

    // The shipped operator, for comparison with "on demand".
    let op = WasmOperator::compile(
        "TWICE",
        vec![ScalarType::Integer],
        include_str!("../wasm/double.wat").as_bytes(),
    )
    .unwrap();
    let one: ArrayRef = Arc::new(Int64Array::from(vec![1i64]));
    println!(
        "\nA one-row batch through tbd_exec::wasm: {:.1} µs",
        one_row_us(|| {
            black_box(op.call(std::slice::from_ref(&one), 1).unwrap());
        })
    );
}
