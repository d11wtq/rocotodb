//! The WASM spike: operators whose bodies are WebAssembly, run in a sandbox
//! one Arrow batch at a time.
//!
//! An expression-only operator is inlined (see `tbd_core::inline`), but a
//! body with loops or local state cannot be. Here such a body is a WASM
//! module, compiled once by wasmtime, and called once per batch rather
//! than once per row, so the cost of crossing into the sandbox is spread
//! over the batch:
//!
//! ```text
//!   host (DataFusion)                      guest (WASM instance)
//!   ─────────────────                      ─────────────────────
//!   batch of n rows
//!     │  ptr = alloc(bytes)  ───────────▶  returns a region of its memory
//!     │  copy argument buffers in
//!     │  run(args.., n, out) ───────────▶  loops over the rows
//!     │  copy n results out  ◀───────────  (bounded by fuel and memory)
//!     ▼
//!   Int64 array
//! ```
//!
//! The contract a module meets:
//! - it exports `memory`, and `alloc(bytes: i32) -> i32`, which returns a
//!   region of `bytes` bytes that stays valid until the next `alloc`;
//! - it exports `run`, whose parameters are, in order: for each argument,
//!   one pointer for an INTEGER (`n` little-endian i64s) or two for a CHAR
//!   (Arrow's `n + 1` i32 offsets, then the UTF-8 data they index); then
//!   `n`; then a pointer to room for `n` i64 results;
//! - result `i` depends only on row `i` of the arguments, not on `n` or on
//!   other rows, so batch boundaries never change an answer (DataFusion
//!   treats the function as immutable). The host cannot check this: a
//!   module compiled from Tutorial D would meet it by construction, and an
//!   uploaded one would be trusted to.
//!
//! Each batch runs in a fresh instance, so no state leaks between batches
//! or queries, with its own fuel (a step budget: an endless loop stops) and
//! a cap on memory. A trap fails the statement.
//!
//! An operator declared `WASM FOREIGN "..."` is stored in the catalog with
//! its module's source, and compiled on first use by [`operator`], which
//! keeps it for the life of the process.
//!
//! PoC shortcuts: results are INTEGER only; arguments are INTEGER or CHAR;
//! the module is written by hand in the WASM text format, where the end
//! state would be compiled from Tutorial D (or uploaded).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use datafusion::arrow::array::{ArrayRef, AsArray, Int64Array};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, FieldRef, Int64Type};
use datafusion::error::DataFusionError;
use datafusion::logical_expr::{
    ColumnarValue, ReturnFieldArgs, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature,
    Volatility,
};
use tbd_core::ScalarType;
use tbd_core::ir::{OperatorBody, OperatorDef};
use wasmtime::{
    Config, Engine, Instance, InstancePre, Linker, Module, Store, StoreLimits, StoreLimitsBuilder,
    Trap, Val, ValType,
};

/// Steps one batch may take. Generous: a step is roughly one WASM
/// instruction.
pub const FUEL_PER_BATCH: u64 = 1 << 32;
/// The most memory one instance may have.
pub const MAX_MEMORY: usize = 256 << 20;
/// The most table entries (function references) one instance may have.
pub const MAX_TABLE_ELEMENTS: usize = 10_000;

#[derive(Debug, Clone, thiserror::Error)]
pub enum WasmError {
    #[error("invalid WASM operator: {0}")]
    Invalid(String),
    #[error("operator `{0}` exceeded its step limit")]
    OutOfFuel(String),
    #[error("operator `{name}` failed: {message}")]
    Trap { name: String, message: String },
}

/// One engine for the process: compiled code is tied to it.
fn engine() -> &'static Engine {
    static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
        let mut config = Config::new();
        config.consume_fuel(true);
        Engine::new(&config).expect("a default wasmtime configuration")
    });
    &ENGINE
}

/// An operator whose body is a compiled WASM module.
pub struct WasmOperator {
    name: String,
    params: Vec<ScalarType>,
    pre: InstancePre<StoreLimits>,
    fuel: u64,
}

impl WasmOperator {
    /// Compiles `source` (WASM text or binary) and checks that it meets the
    /// contract for these parameters.
    pub fn compile(name: &str, params: Vec<ScalarType>, source: &[u8]) -> Result<Self, WasmError> {
        let invalid = |e: wasmtime::Error| WasmError::Invalid(format!("{e:#}"));
        let module = Module::new(engine(), source).map_err(invalid)?;
        let pre = Linker::new(engine())
            .instantiate_pre(&module)
            .map_err(invalid)?;

        let mut want = Vec::new();
        for p in &params {
            match p {
                ScalarType::Integer => want.push(ValType::I32),
                ScalarType::Char => want.extend([ValType::I32, ValType::I32]),
                t => {
                    return Err(WasmError::Invalid(format!(
                        "{t} arguments are not supported"
                    )));
                }
            }
        }
        want.extend([ValType::I32, ValType::I32]); // n, out
        let func = |export: &str| {
            module
                .get_export(export)
                .and_then(|e| e.func().cloned())
                .ok_or_else(|| WasmError::Invalid(format!("no exported function `{export}`")))
        };
        let alloc = func("alloc")?;
        let run = func("run")?;
        let same = |got: &mut dyn Iterator<Item = ValType>, want: &[ValType]| {
            let got: Vec<ValType> = got.collect();
            got.len() == want.len() && got.iter().zip(want).all(|(g, w)| ValType::eq(g, w))
        };
        if !same(&mut alloc.params(), &[ValType::I32])
            || !same(&mut alloc.results(), &[ValType::I32])
        {
            return Err(WasmError::Invalid(
                "`alloc` must take and return an i32".into(),
            ));
        }
        if !same(&mut run.params(), &want) || run.results().len() != 0 {
            return Err(WasmError::Invalid(format!(
                "`run` must take {} i32s and return nothing",
                want.len()
            )));
        }
        if module
            .get_export("memory")
            .and_then(|e| e.memory().cloned())
            .is_none()
        {
            return Err(WasmError::Invalid("no exported `memory`".into()));
        }
        let op = WasmOperator {
            name: name.to_string(),
            params,
            pre,
            fuel: FUEL_PER_BATCH,
        };
        // Instantiated once now, under the limits a call has, so that a
        // module too large to ever run (or whose start function fails) is
        // refused here rather than at every call.
        op.instantiate().map_err(|e| {
            let e = match e {
                WasmError::Trap { message, .. } => message,
                e => e.to_string(),
            };
            WasmError::Invalid(format!("the module cannot be instantiated: {e}"))
        })?;
        Ok(op)
    }

    /// A fresh instance, with its own fuel and limits.
    fn instantiate(&self) -> Result<(Store<StoreLimits>, Instance), WasmError> {
        let mut store = Store::new(
            engine(),
            // Each limit is per memory or table, so their number is capped too.
            StoreLimitsBuilder::new()
                .memory_size(MAX_MEMORY)
                .memories(1)
                .table_elements(MAX_TABLE_ELEMENTS)
                .tables(1)
                .instances(1)
                .build(),
        );
        store.limiter(|limits| limits);
        // Set before instantiating: a start function runs then.
        store.set_fuel(self.fuel).expect("fuel is enabled");
        let instance = self.pre.instantiate(&mut store).map_err(|e| self.fail(e))?;
        Ok((store, instance))
    }

    /// The same operator with a different step budget per batch.
    pub fn with_fuel(mut self, fuel: u64) -> Self {
        self.fuel = fuel;
        self
    }

    /// Runs the operator over one batch: `args` hold `n` rows each.
    pub fn call(&self, args: &[ArrayRef], n: usize) -> Result<Int64Array, WasmError> {
        // The host's side of the contract, checked so a bad call is an
        // error rather than a panic or a read past the input.
        // `n` and the results' `n * 8` bytes must fit the guest's i32s.
        if n > i32::MAX as usize / 8 {
            return Err(self.trap(format!("a batch of {n} rows is too large")));
        }
        if args.len() != self.params.len() {
            return Err(self.trap(format!(
                "given {} arguments, expected {}",
                args.len(),
                self.params.len()
            )));
        }
        for (arg, t) in args.iter().zip(&self.params) {
            if arg.len() != n {
                return Err(self.trap(format!("an argument has {} rows, not {n}", arg.len())));
            }
            // Logical nulls, so a dictionary's null values count too.
            if arg.logical_null_count() > 0 {
                return Err(self.trap("an argument has nulls".into()));
            }
            if *t == ScalarType::Integer && arg.data_type() != &DataType::Int64 {
                return Err(self.trap(format!("an INTEGER argument is {}", arg.data_type())));
            }
        }

        // Arguments as byte buffers, in `run`'s parameter order.
        let mut buffers: Vec<Vec<u8>> = Vec::new();
        for (arg, t) in args.iter().zip(&self.params) {
            match t {
                ScalarType::Integer => {
                    let a = arg.as_primitive::<Int64Type>();
                    buffers.push(a.values().iter().flat_map(|v| v.to_le_bytes()).collect());
                }
                _ => {
                    let a = cast(arg, &DataType::Utf8).map_err(|e| self.trap(e.to_string()))?;
                    let a = a.as_string::<i32>();
                    let offsets = a.value_offsets();
                    let (start, end) = (offsets[0], offsets[n]);
                    buffers.push(
                        offsets
                            .iter()
                            .flat_map(|o| (o - start).to_le_bytes())
                            .collect(),
                    );
                    buffers.push(a.value_data()[start as usize..end as usize].to_vec());
                }
            }
        }

        let (mut store, instance) = self.instantiate()?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .expect("checked at compile");

        // One region: each buffer, then the results, 8-byte aligned.
        let align = |x: usize| x.next_multiple_of(8);
        let total = buffers.iter().map(|b| align(b.len())).sum::<usize>() + n * 8;
        let bytes = i32::try_from(total).map_err(|_| self.trap("batch too large".into()))?;
        let mut results = [Val::I32(0)];
        instance
            .get_func(&mut store, "alloc")
            .expect("checked at compile")
            .call(&mut store, &[Val::I32(bytes)], &mut results)
            .map_err(|e| self.fail(e))?;
        let base = results[0].unwrap_i32() as u32 as usize;
        if base + total > memory.data_size(&store) {
            return Err(self.trap("`alloc` returned a region outside memory".into()));
        }

        let mut params = Vec::new();
        let mut at = base;
        for b in &buffers {
            memory.data_mut(&mut store)[at..at + b.len()].copy_from_slice(b);
            params.push(Val::I32(at as i32));
            at += align(b.len());
        }
        let out = at;
        params.extend([Val::I32(n as i32), Val::I32(out as i32)]);
        instance
            .get_func(&mut store, "run")
            .expect("checked at compile")
            .call(&mut store, &params, &mut [])
            .map_err(|e| self.fail(e))?;

        let data = &memory.data(&store)[out..out + n * 8];
        let (rows, _) = data.as_chunks::<8>();
        Ok(rows.iter().map(|c| i64::from_le_bytes(*c)).collect())
    }

    fn trap(&self, message: String) -> WasmError {
        WasmError::Trap {
            name: self.name.clone(),
            message,
        }
    }

    fn fail(&self, e: wasmtime::Error) -> WasmError {
        match e.downcast_ref::<Trap>() {
            Some(Trap::OutOfFuel) => WasmError::OutOfFuel(self.name.clone()),
            Some(t) => self.trap(t.to_string()),
            None => self.trap(format!("{e:#}")),
        }
    }
}

/// A cache key: everything that the compiled operator depends on.
type Key = (String, Vec<ScalarType>, String);

/// The compiled operator for a WASM operator's definition. Each definition
/// is normally compiled once per process: compiling takes milliseconds, a
/// call microseconds. (Two first uses at the same moment may both compile
/// it; one result is kept, and both callers share it.)
///
/// PoC shortcut: the cache never shrinks. Operators cannot be dropped, so
/// it holds one entry per operator, plus any whose creation was rolled back.
pub fn operator(def: &OperatorDef) -> Result<Arc<WasmOperator>, WasmError> {
    static CACHE: LazyLock<Mutex<HashMap<Key, Arc<WasmOperator>>>> =
        LazyLock::new(Default::default);
    let OperatorBody::Wasm(source) = &def.body else {
        return Err(WasmError::Invalid(format!(
            "`{}` has no WASM body",
            def.name
        )));
    };
    let params: Vec<ScalarType> = def.params.iter().map(|(_, t)| t.clone()).collect();
    let key = (def.name.clone(), params, source.clone());
    if let Some(op) = CACHE.lock().expect("not poisoned").get(&key) {
        return Ok(op.clone());
    }
    // Compiled without the lock, so other operators' calls don't wait.
    let op = Arc::new(WasmOperator::compile(
        &key.0,
        key.1.clone(),
        source.as_bytes(),
    )?);
    let mut cache = CACHE.lock().expect("not poisoned");
    Ok(cache.entry(key).or_insert(op).clone())
}

/// The operator as a DataFusion function.
pub fn udf(op: Arc<WasmOperator>) -> ScalarUDF {
    let types = op
        .params
        .iter()
        .map(|t| match t {
            ScalarType::Integer => DataType::Int64,
            _ => DataType::Utf8,
        })
        .collect();
    ScalarUDF::new_from_impl(WasmUdf {
        signature: Signature::exact(types, Volatility::Immutable),
        op,
    })
}

#[derive(Debug)]
struct WasmUdf {
    op: Arc<WasmOperator>,
    signature: Signature,
}

impl std::fmt::Debug for WasmOperator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WasmOperator({})", self.name)
    }
}

impl PartialEq for WasmUdf {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.op, &other.op)
    }
}

impl Eq for WasmUdf {}

impl std::hash::Hash for WasmUdf {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.op.name.hash(state);
    }
}

impl ScalarUDFImpl for WasmUdf {
    fn name(&self) -> &str {
        &self.op.name
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _: &[DataType]) -> datafusion::error::Result<DataType> {
        Ok(DataType::Int64)
    }

    fn return_field_from_args(&self, _: ReturnFieldArgs) -> datafusion::error::Result<FieldRef> {
        Ok(Arc::new(Field::new(self.name(), DataType::Int64, false)))
    }

    fn invoke_with_args(
        &self,
        args: ScalarFunctionArgs,
    ) -> datafusion::error::Result<ColumnarValue> {
        let n = args.number_rows;
        let arrays = args
            .args
            .into_iter()
            .map(|a| a.into_array(n))
            .collect::<datafusion::error::Result<Vec<_>>>()?;
        let out = self
            .op
            .call(&arrays, n)
            .map_err(|e| DataFusionError::External(Box::new(e)))?;
        Ok(ColumnarValue::Array(Arc::new(out) as ArrayRef))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use datafusion::arrow::array::{
        DictionaryArray, Int32Array, Int64Array, RecordBatch, StringArray,
    };
    use datafusion::arrow::datatypes::Int32Type;
    use datafusion::prelude::{SessionContext, col};

    const COLLATZ: &str = include_str!("../wasm/collatz.wat");
    const VOWELS: &str = include_str!("../wasm/vowels.wat");

    fn ints(v: &[i64]) -> ArrayRef {
        Arc::new(Int64Array::from(v.to_vec()))
    }

    fn collatz() -> WasmOperator {
        WasmOperator::compile("STEPS", vec![ScalarType::Integer], COLLATZ.as_bytes()).unwrap()
    }

    #[test]
    fn integers_in_and_out() {
        let out = collatz().call(&[ints(&[1, 2, 3, 6, 7, 27])], 6).unwrap();
        assert_eq!(out.values().as_ref(), [0, 1, 7, 8, 16, 111]);
        // An empty batch is fine too.
        assert_eq!(collatz().call(&[ints(&[])], 0).unwrap().len(), 0);
    }

    #[test]
    fn strings_in() {
        let op =
            WasmOperator::compile("VOWELS", vec![ScalarType::Char], VOWELS.as_bytes()).unwrap();
        let all: ArrayRef = Arc::new(StringArray::from(vec![
            "x",
            "",
            "Hello",
            "AEIOU xyz",
            "tbd",
        ]));
        let out = op.call(&[all.slice(1, 4)], 4).unwrap();
        assert_eq!(out.values().as_ref(), [0, 2, 5, 0]);
    }

    #[test]
    fn endless_loops_run_out_of_fuel() {
        let forever = r#"(module (memory (export "memory") 1)
            (func (export "alloc") (param i32) (result i32) (i32.const 0))
            (func (export "run") (param i32 i32 i32) (loop $l (br $l))))"#;
        let op = WasmOperator::compile("FOREVER", vec![ScalarType::Integer], forever.as_bytes())
            .unwrap()
            .with_fuel(1_000_000);
        let e = op.call(&[ints(&[1])], 1).unwrap_err();
        assert!(matches!(e, WasmError::OutOfFuel(_)), "{e}");
        assert_eq!(e.to_string(), "operator `FOREVER` exceeded its step limit");
        // So does a real operator given too little.
        let e = collatz()
            .with_fuel(100)
            .call(&[ints(&[27])], 1)
            .unwrap_err();
        assert!(matches!(e, WasmError::OutOfFuel(_)), "{e}");
    }

    #[test]
    fn traps_fail_the_call() {
        let trap = r#"(module (memory (export "memory") 1)
            (func (export "alloc") (param i32) (result i32) (i32.const 0))
            (func (export "run") (param i32 i32 i32) unreachable))"#;
        let op = WasmOperator::compile("BOOM", vec![ScalarType::Integer], trap.as_bytes()).unwrap();
        let e = op.call(&[ints(&[1])], 1).unwrap_err().to_string();
        assert!(e.starts_with("operator `BOOM` failed:"), "{e}");
        // A region outside memory is caught before anything is written.
        let wild = r#"(module (memory (export "memory") 1)
            (func (export "alloc") (param i32) (result i32) (i32.const 65530))
            (func (export "run") (param i32 i32 i32)))"#;
        let op = WasmOperator::compile("WILD", vec![ScalarType::Integer], wild.as_bytes()).unwrap();
        let e = op.call(&[ints(&[1])], 1).unwrap_err().to_string();
        assert!(e.contains("outside memory"), "{e}");
    }

    #[test]
    fn modules_must_meet_the_contract() {
        let compile = |params, src: &str| {
            WasmOperator::compile("F", params, src.as_bytes())
                .unwrap_err()
                .to_string()
        };
        // COLLATZ's `run` takes one pointer, but a CHAR needs two.
        let e = compile(vec![ScalarType::Char], COLLATZ);
        assert!(e.contains("`run` must take 4 i32s"), "{e}");
        let e = compile(vec![], r#"(module (memory (export "memory") 1))"#);
        assert!(e.contains("no exported function `alloc`"), "{e}");
        let e = compile(vec![], "(module (func $f (param i32)) (export \"oops");
        assert!(e.starts_with("invalid WASM operator"), "{e}");
    }

    #[test]
    fn modules_that_cannot_be_instantiated_are_refused() {
        let instantiate = |src: &str| {
            let e = WasmOperator::compile("BIG", vec![], src.as_bytes())
                .unwrap_err()
                .to_string();
            assert!(
                e.starts_with("invalid WASM operator: the module cannot be instantiated"),
                "{e}"
            );
            e
        };
        let exports = r#"(func (export "alloc") (param i32) (result i32) (i32.const 0))
            (func (export "run") (param i32 i32))"#;
        // Two memories, each under the cap but over it together.
        let e = instantiate(&format!(
            r#"(module (memory (export "memory") 1) (memory 4096) {exports})"#
        ));
        assert!(e.contains("memory count"), "{e}");
        // One memory over the cap.
        let e = instantiate(&format!(
            r#"(module (memory (export "memory") 4097) {exports})"#
        ));
        assert!(e.contains("memory"), "{e}");
        // A table too large to allocate.
        let e = instantiate(&format!(
            r#"(module (memory (export "memory") 1) (table 100000000 funcref) {exports})"#
        ));
        assert!(e.contains("table"), "{e}");
        // A start function that traps.
        let e = instantiate(&format!(
            r#"(module (memory (export "memory") 1) (start $s) (func $s unreachable) {exports})"#
        ));
        assert!(e.contains("unreachable"), "{e}");
    }

    #[test]
    fn bad_arguments_are_errors() {
        let call = |args: &[ArrayRef], n| collatz().call(args, n).unwrap_err().to_string();
        assert!(call(&[], 1).contains("given 0 arguments, expected 1"));
        assert!(call(&[ints(&[1, 2])], 3).contains("2 rows, not 3"));
        let nulls: ArrayRef = Arc::new(Int64Array::from(vec![Some(1), None]));
        assert!(call(&[nulls], 2).contains("nulls"));
        let wrong: ArrayRef = Arc::new(StringArray::from(vec!["1"]));
        assert!(call(&[wrong], 1).contains("INTEGER argument is Utf8"));
        // Too many rows to address, even with no arguments to check.
        let none = r#"(module (memory (export "memory") 1)
            (func (export "alloc") (param i32) (result i32) (i32.const 0))
            (func (export "run") (param i32 i32)))"#;
        let op = WasmOperator::compile("NONE", vec![], none.as_bytes()).unwrap();
        let e = op.call(&[], 1 << 61).unwrap_err().to_string();
        assert!(e.contains("too large"), "{e}");
        // A dictionary whose keys are valid but whose value is null.
        let vowels =
            WasmOperator::compile("VOWELS", vec![ScalarType::Char], VOWELS.as_bytes()).unwrap();
        let dict: ArrayRef = Arc::new(DictionaryArray::<Int32Type>::new(
            Int32Array::from(vec![0, 1]),
            Arc::new(StringArray::from(vec![Some("a"), None])),
        ));
        let e = vowels.call(&[dict], 2).unwrap_err().to_string();
        assert!(e.contains("nulls"), "{e}");
    }

    #[tokio::test]
    async fn runs_inside_datafusion() {
        let op = Arc::new(collatz());
        let batch = RecordBatch::try_from_iter([("n", ints(&[6, 7, 27]))]).unwrap();
        let ctx = SessionContext::new();
        let df = ctx
            .read_batch(batch)
            .unwrap()
            .select(vec![udf(op.clone()).call(vec![col("n")])])
            .unwrap();
        let out = df.collect().await.unwrap();
        let steps = out[0].column(0).as_primitive::<Int64Type>();
        assert_eq!(steps.values().as_ref(), [8, 16, 111]);

        // An error inside the sandbox comes out as ours.
        let starved = Arc::new(collatz().with_fuel(10));
        let batch = RecordBatch::try_from_iter([("n", ints(&[27]))]).unwrap();
        let e = ctx
            .read_batch(batch)
            .unwrap()
            .select(vec![udf(starved).call(vec![col("n")])])
            .unwrap()
            .collect()
            .await
            .unwrap_err();
        let DataFusionError::External(e) = e.find_root() else {
            panic!("{e}")
        };
        assert!(e.downcast_ref::<WasmError>().is_some(), "{e}");
    }
}
