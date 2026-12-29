//! Compile-to-WASM spike: can Rocoto functions with loops and local state
//! be compiled to WASM and run once per Arrow batch, with types beyond
//! integers, and with both a wall-clock timeout and a deterministic step
//! budget for the whole statement?
//!
//! Run with `cargo run -p tbd-exec --example wasm_compile`; `BENCH=1` (with
//! `--release`) also times the generated code against native Rust.
//!
//! ```text
//!  typed IR (`Func`)          one module per function
//!  ─────────────────          ───────────────────────
//!  params, locals,   compile  run(n, start, arg ptrs.., out ptrs..) -> row
//!  while / for, if,  ───────▶   for row in start..n:
//!  break, return,               left = budget          (steps)
//!  checked i64 ops              load the row's args
//!                               body, every loop head: left -= 1,
//!                                 and if left < 0, return row
//!                               store the row's result
//!                               budget = left          (commit the row)
//!                             return n
//! ```
//!
//! The host lays out a batch's argument and result buffers in the
//! module's memory, calls `run`, and builds Arrow arrays from the results.
//! Types: `i64`, `f64` and `str` arguments; `i64`, `f64`, `bool` and
//! `option<i64>` results, the last as the filled struct the sum-types
//! spike chose (ARCHITECTURE.md).
//!
//! Two limits, as in the discussion of spike 2:
//!
//! - **A statement timeout**, by wall clock: wasmtime's epoch interruption,
//!   with a ticker thread advancing the epoch every millisecond. Not
//!   deterministic, and not meant to be.
//! - **A step budget for the whole statement**, deterministic: the
//!   generated code counts its own steps (one per row and one per loop
//!   iteration), and charges a row only when it completes. Batches and
//!   partitions draw slices of the budget from one shared pool and return
//!   what they do not use, so the total charged is the sum over rows,
//!   whatever the batching. A statement fails only when one row needs more
//!   than everything left with nothing else outstanding, which happens if
//!   and only if the rows need more than the budget in total.
//!
//! The IR below stands in for Rocoto's, after type checking. A `for` over
//! a range is compiled directly here; in the spec it is `fold_until`
//! (§3.8), which comes to the same loop.
//!
//! PoC shortcut: throwaway probe code; nothing here is meant to carry over.

use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray,
    StructArray, UInt8Array,
};
use datafusion::arrow::datatypes::{DataType, Field, Fields, Float64Type, Int64Type, Schema};
use datafusion::datasource::MemTable;
use datafusion::logical_expr::{
    ColumnarValue, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature, Volatility, col,
};
use datafusion::prelude::{SessionConfig, SessionContext};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, ExportKind, ExportSection, Function, FunctionSection,
    GlobalSection, GlobalType, Ieee64, Instruction as I, MemArg, MemArgTarget, MemorySection,
    MemoryType, Module as WasmModule, TypeSection, ValType,
};
use wasmtime::{Config, Engine, Instance, Module, Store, Trap, Val};

// ---------------------------------------------------------------------------
// The IR

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ty {
    I64,
    F64,
    Bool,
    Str,
    OptI64,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

#[derive(Clone, Debug)]
enum E {
    Param(usize),
    Local(usize),
    I(i64),
    F(f64),
    B(bool),
    Bin(Op, Box<E>, Box<E>),
    If(Box<E>, Box<E>, Box<E>),
    /// The length of a `str` parameter, in bytes.
    Len(usize),
    /// Byte `i` of a `str` parameter; out of range panics.
    Byte(usize, Box<E>),
    ToF64(Box<E>),
}

/// A function's result: a plain value, or one of `option`'s variants.
#[derive(Clone, Debug)]
enum R {
    Val(E),
    Some(E),
    None,
}

#[derive(Clone, Debug)]
enum S {
    Set(usize, E),
    While(E, Vec<S>),
    /// `for var in from..to` (`..=` when inclusive), counting by `step`.
    For {
        var: usize,
        from: E,
        to: E,
        inclusive: bool,
        step: i64,
        body: Vec<S>,
    },
    If(E, Vec<S>, Vec<S>),
    Break,
    Continue,
    Return(R),
}

#[derive(Clone, Debug)]
struct Func {
    name: &'static str,
    params: Vec<Ty>,
    /// Local variables; each starts at zero.
    locals: Vec<Ty>,
    ret: Ty,
    body: Vec<S>,
    result: R,
}

fn bin(op: Op, a: E, b: E) -> E {
    E::Bin(op, Box::new(a), Box::new(b))
}
fn p(i: usize) -> E {
    E::Param(i)
}
fn l(i: usize) -> E {
    E::Local(i)
}

// ---------------------------------------------------------------------------
// The functions under test, in Rocoto and as IR.

/// ```text
/// fn steps(n: i64) -> i64 {
///   let s = 0; let x = n;
///   while x > 1 { x := if x % 2 = 0 { x / 2 } else { 3 * x + 1 }; s := s + 1; }
///   s
/// }
/// ```
fn steps_fn() -> Func {
    Func {
        name: "steps",
        params: vec![Ty::I64],
        locals: vec![Ty::I64, Ty::I64],
        ret: Ty::I64,
        body: vec![
            S::Set(1, p(0)),
            S::While(
                bin(Op::Gt, l(1), E::I(1)),
                vec![
                    S::Set(
                        1,
                        E::If(
                            Box::new(bin(Op::Eq, bin(Op::Rem, l(1), E::I(2)), E::I(0))),
                            Box::new(bin(Op::Div, l(1), E::I(2))),
                            Box::new(bin(Op::Add, bin(Op::Mul, E::I(3), l(1)), E::I(1))),
                        ),
                    ),
                    S::Set(0, bin(Op::Add, l(0), E::I(1))),
                ],
            ),
        ],
        result: R::Val(l(0)),
    }
}

fn steps_native(n: i64) -> i64 {
    let (mut s, mut x) = (0, n);
    while x > 1 {
        x = if x % 2 == 0 { x / 2 } else { 3 * x + 1 };
        s += 1;
    }
    s
}

/// ```text
/// fn vowels(s: str) -> i64 {
///   let c = 0;
///   for i in 0..<len(s) {
///     let b = byte(s, i);
///     if b = 'a' or b = 'e' or b = 'i' or b = 'o' or b = 'u' { c := c + 1 }
///   }
///   c
/// }
/// ```
fn vowels_fn() -> Func {
    let is = |c: &u8| bin(Op::Eq, l(2), E::I(*c as i64));
    let any = b"aeiou"
        .iter()
        .map(is)
        .reduce(|a, b| bin(Op::Or, a, b))
        .unwrap();
    Func {
        name: "vowels",
        params: vec![Ty::Str],
        locals: vec![Ty::I64, Ty::I64, Ty::I64],
        ret: Ty::I64,
        body: vec![S::For {
            var: 1,
            from: E::I(0),
            to: E::Len(0),
            inclusive: false,
            step: 1,
            body: vec![
                S::Set(2, E::Byte(0, Box::new(l(1)))),
                S::If(any, vec![S::Set(0, bin(Op::Add, l(0), E::I(1)))], vec![]),
            ],
        }],
        result: R::Val(l(0)),
    }
}

fn vowels_native(s: &str) -> i64 {
    s.bytes().filter(|b| b"aeiou".contains(b)).count() as i64
}

/// ```text
/// fn smallest_factor(n: i64) -> i64? {
///   for d in (3..=n).step(2) {          // after checking 2
///     if d * d > n { break; }
///     if n % d = 0 { return some(d); }
///   }
///   none
/// }
/// ```
/// (`some(2)` for even `n`, `none` for primes and `n < 4`.)
fn factor_fn() -> Func {
    Func {
        name: "smallest_factor",
        params: vec![Ty::I64],
        locals: vec![Ty::I64],
        ret: Ty::OptI64,
        body: vec![
            S::If(bin(Op::Lt, p(0), E::I(4)), vec![S::Return(R::None)], vec![]),
            S::If(
                bin(Op::Eq, bin(Op::Rem, p(0), E::I(2)), E::I(0)),
                vec![S::Return(R::Some(E::I(2)))],
                vec![],
            ),
            S::For {
                var: 0,
                from: E::I(3),
                to: p(0),
                inclusive: true,
                step: 2,
                body: vec![
                    S::If(
                        bin(Op::Gt, bin(Op::Mul, l(0), l(0)), p(0)),
                        vec![S::Break],
                        vec![],
                    ),
                    S::If(
                        bin(Op::Eq, bin(Op::Rem, p(0), l(0)), E::I(0)),
                        vec![S::Return(R::Some(l(0)))],
                        vec![],
                    ),
                ],
            },
        ],
        result: R::None,
    }
}

fn factor_native(n: i64) -> Option<i64> {
    if n < 4 {
        return None;
    }
    if n % 2 == 0 {
        return Some(2);
    }
    let mut d = 3;
    while d <= n {
        if d * d > n {
            break;
        }
        if n % d == 0 {
            return Some(d);
        }
        d += 2;
    }
    None
}

/// ```text
/// fn harmonic(n: i64) -> f64 { let h = 0.0; for k in 1..=n { h := h + 1.0 / f64(k) } h }
/// ```
fn harmonic_fn() -> Func {
    Func {
        name: "harmonic",
        params: vec![Ty::I64],
        locals: vec![Ty::F64, Ty::I64],
        ret: Ty::F64,
        body: vec![S::For {
            var: 1,
            from: E::I(1),
            to: p(0),
            inclusive: true,
            step: 1,
            body: vec![S::Set(
                0,
                bin(
                    Op::Add,
                    l(0),
                    bin(Op::Div, E::F(1.0), E::ToF64(Box::new(l(1)))),
                ),
            )],
        }],
        result: R::Val(l(0)),
    }
}

fn harmonic_native(n: i64) -> f64 {
    let mut h = 0.0;
    for k in 1..=n {
        h += 1.0 / k as f64;
    }
    h
}

/// `fn is_long(s: str) -> bool { len(s) > 10 }`
fn is_long_fn() -> Func {
    Func {
        name: "is_long",
        params: vec![Ty::Str],
        locals: vec![],
        ret: Ty::Bool,
        body: vec![],
        result: R::Val(bin(Op::Gt, E::Len(0), E::I(10))),
    }
}

/// ```text
/// fn picky(n: i64) -> i64 {
///   let c = 0;
///   for i in 1..=n {
///     if i % 3 = 0 { continue; }
///     if i >= 5 and i <= 50 and i != 7 { c := c + 1; }
///   }
///   c - 1
/// }
/// ```
fn picky_fn() -> Func {
    let i = || l(1);
    Func {
        name: "picky",
        params: vec![Ty::I64],
        locals: vec![Ty::I64, Ty::I64],
        ret: Ty::I64,
        body: vec![S::For {
            var: 1,
            from: E::I(1),
            to: p(0),
            inclusive: true,
            step: 1,
            body: vec![
                S::If(
                    bin(Op::Eq, bin(Op::Rem, i(), E::I(3)), E::I(0)),
                    vec![S::Continue],
                    vec![],
                ),
                S::If(
                    bin(
                        Op::And,
                        bin(
                            Op::And,
                            bin(Op::Ge, i(), E::I(5)),
                            bin(Op::Le, i(), E::I(50)),
                        ),
                        bin(Op::Ne, i(), E::I(7)),
                    ),
                    vec![S::Set(0, bin(Op::Add, l(0), E::I(1)))],
                    vec![],
                ),
            ],
        }],
        result: R::Val(bin(Op::Sub, l(0), E::I(1))),
    }
}

fn picky_native(n: i64) -> i64 {
    let mut c = 0;
    for i in 1..=n {
        if i % 3 == 0 {
            continue;
        }
        if (5..=50).contains(&i) && i != 7 {
            c += 1;
        }
    }
    c - 1
}

/// `fn negate(n: i64) -> i64 { 0 - n }`: overflows for `i64::MIN`.
fn negate_fn() -> Func {
    Func {
        name: "negate",
        params: vec![Ty::I64],
        locals: vec![],
        ret: Ty::I64,
        body: vec![],
        result: R::Val(bin(Op::Sub, E::I(0), p(0))),
    }
}

/// `fn ratio(a: f64, b: f64) -> f64 { a / b }`
fn ratio_fn() -> Func {
    Func {
        name: "ratio",
        params: vec![Ty::F64, Ty::F64],
        locals: vec![],
        ret: Ty::F64,
        body: vec![],
        result: R::Val(bin(Op::Div, p(0), p(1))),
    }
}

/// `fn diff(a: f64, b: f64) -> f64 { a - b }`
fn diff_fn() -> Func {
    Func {
        name: "diff",
        params: vec![Ty::F64, Ty::F64],
        locals: vec![],
        ret: Ty::F64,
        body: vec![],
        result: R::Val(bin(Op::Sub, p(0), p(1))),
    }
}

/// `fn count_to(from: i64, to: i64) -> i64 { let c = 0; for i in from..=to { c := c + 1 } c }`
fn count_to_fn() -> Func {
    Func {
        name: "count_to",
        params: vec![Ty::I64, Ty::I64],
        locals: vec![Ty::I64, Ty::I64],
        ret: Ty::I64,
        body: vec![S::For {
            var: 1,
            from: p(0),
            to: p(1),
            inclusive: true,
            step: 1,
            body: vec![S::Set(0, bin(Op::Add, l(0), E::I(1)))],
        }],
        result: R::Val(l(0)),
    }
}

/// `fn square(n: i64) -> i64 { n * n }`: overflows past 3037000499.
fn square_fn() -> Func {
    Func {
        name: "square",
        params: vec![Ty::I64],
        locals: vec![],
        ret: Ty::I64,
        body: vec![],
        result: R::Val(bin(Op::Mul, p(0), p(0))),
    }
}

/// `fn inverse(n: i64) -> i64 { 100 / n }`
fn inverse_fn() -> Func {
    Func {
        name: "inverse",
        params: vec![Ty::I64],
        locals: vec![],
        ret: Ty::I64,
        body: vec![],
        result: R::Val(bin(Op::Div, E::I(100), p(0))),
    }
}

/// `fn tenth_byte(s: str) -> i64 { byte(s, 9) }`
fn tenth_byte_fn() -> Func {
    Func {
        name: "tenth_byte",
        params: vec![Ty::Str],
        locals: vec![],
        ret: Ty::I64,
        body: vec![],
        result: R::Val(E::Byte(0, Box::new(E::I(9)))),
    }
}

/// `fn spin(n: i64) -> i64 { while true {} 0 }`
fn spin_fn() -> Func {
    Func {
        name: "spin",
        params: vec![Ty::I64],
        locals: vec![],
        ret: Ty::I64,
        body: vec![S::While(E::B(true), vec![])],
        result: R::Val(E::I(0)),
    }
}

// ---------------------------------------------------------------------------
// The compiler

/// What to compile in, so the benchmark can price each part.
#[derive(Clone, Copy, Debug)]
struct Checks {
    /// Panic on i64 overflow (§3.1), instead of wrapping.
    overflow: bool,
    /// Count steps for the statement's step budget.
    steps: bool,
}

const ERR_OVERFLOW: i32 = 1;
const ERR_DIV_ZERO: i32 = 2;
const ERR_BOUNDS: i32 = 3;
const ERR_NAN: i32 = 4;

const GLOBAL_BUDGET: u32 = 0;
const GLOBAL_ERR: u32 = 1;

#[derive(Clone, Copy, PartialEq)]
enum Frame {
    Break,
    Continue,
    RowDone,
    Other,
}

struct Gen<'a> {
    f: &'a Func,
    checks: Checks,
    code: Vec<I<'static>>,
    /// Types of the declared locals, after the function's own parameters.
    locals: Vec<ValType>,
    n_params: u32,
    frames: Vec<Frame>,
    // Local indices.
    row: u32,
    left: u32,
    /// For each parameter: its value (i64/f64), or (address, length) for str.
    param_locals: Vec<(u32, u32)>,
    user_locals: Vec<u32>,
    /// The pointers passed to `run`, per argument and per result buffer.
    arg_ptrs: Vec<(u32, u32)>,
    out_ptrs: (u32, u32),
}

fn val_type(t: Ty) -> ValType {
    match t {
        Ty::I64 => ValType::I64,
        Ty::F64 => ValType::F64,
        Ty::Bool => ValType::I32,
        Ty::Str | Ty::OptI64 => unreachable!("not a single value"),
    }
}

fn mem(align: u32) -> MemArg {
    mem_at(0, align)
}

fn mem_at(offset: u64, align: u32) -> MemArg {
    MemArg {
        offset,
        align,
        target: MemArgTarget::Memory(0),
        ordering: None,
    }
}

impl<'a> Gen<'a> {
    fn new(f: &'a Func, checks: Checks) -> Self {
        // run(n, start, per arg: ptr (str: offsets, data), out ptr(s))
        let mut next = 2u32;
        let arg_ptrs = f
            .params
            .iter()
            .map(|t| {
                let r = if *t == Ty::Str {
                    (next, next + 1)
                } else {
                    (next, next)
                };
                next += if *t == Ty::Str { 2 } else { 1 };
                r
            })
            .collect();
        let out_ptrs = if f.ret == Ty::OptI64 {
            (next, next + 1)
        } else {
            (next, next)
        };
        next += if f.ret == Ty::OptI64 { 2 } else { 1 };
        let mut g = Gen {
            f,
            checks,
            code: vec![],
            locals: vec![],
            n_params: next,
            frames: vec![],
            row: 0,
            left: 0,
            param_locals: vec![],
            user_locals: vec![],
            arg_ptrs,
            out_ptrs,
        };
        g.row = g.local(ValType::I32);
        g.left = g.local(ValType::I64);
        for t in &f.params {
            let r = match t {
                Ty::Str => (g.local(ValType::I32), g.local(ValType::I32)),
                t => {
                    let x = g.local(val_type(*t));
                    (x, x)
                }
            };
            g.param_locals.push(r);
        }
        for t in &f.locals {
            let x = g.local(val_type(*t));
            g.user_locals.push(x);
        }
        g
    }

    fn local(&mut self, t: ValType) -> u32 {
        self.locals.push(t);
        self.n_params + self.locals.len() as u32 - 1
    }

    fn emit(&mut self, i: I<'static>) {
        self.code.push(i);
    }

    fn depth(&self, want: Frame) -> u32 {
        let i = self
            .frames
            .iter()
            .rposition(|f| *f == want)
            .expect("no such frame");
        (self.frames.len() - 1 - i) as u32
    }

    fn block(&mut self, i: I<'static>, frame: Frame) {
        self.emit(i);
        self.frames.push(frame);
    }

    fn end(&mut self) {
        self.emit(I::End);
        self.frames.pop();
    }

    fn fail(&mut self, code: i32) {
        self.emit(I::I32Const(code));
        self.emit(I::GlobalSet(GLOBAL_ERR));
        self.emit(I::Unreachable);
    }

    /// One step: `left -= 1`, and if it is used up, stop at this row
    /// without charging it.
    fn step(&mut self) {
        if !self.checks.steps {
            return;
        }
        self.emit(I::LocalGet(self.left));
        self.emit(I::I64Const(1));
        self.emit(I::I64Sub);
        self.emit(I::LocalTee(self.left));
        self.emit(I::I64Const(0));
        self.emit(I::I64LtS);
        self.block(I::If(BlockType::Empty), Frame::Other);
        self.emit(I::LocalGet(self.row));
        self.emit(I::Return);
        self.end();
    }

    /// `ptr + row * (1 << shift)`.
    fn row_addr(&mut self, ptr: u32, shift: i32) {
        self.emit(I::LocalGet(ptr));
        self.emit(I::LocalGet(self.row));
        if shift > 0 {
            self.emit(I::I32Const(shift));
            self.emit(I::I32Shl);
        }
        self.emit(I::I32Add);
    }

    fn ty(&self, e: &E) -> Ty {
        match e {
            E::Param(i) => self.f.params[*i],
            E::Local(i) => self.f.locals[*i],
            E::I(_) | E::Len(_) | E::Byte(..) => Ty::I64,
            E::F(_) | E::ToF64(_) => Ty::F64,
            E::B(_) => Ty::Bool,
            E::Bin(op, a, _) => match op {
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem => self.ty(a),
                _ => Ty::Bool,
            },
            E::If(_, a, _) => self.ty(a),
        }
    }

    fn expr(&mut self, e: &E) {
        match e {
            E::Param(i) => {
                let x = self.param_locals[*i].0;
                self.emit(I::LocalGet(x));
            }
            E::Local(i) => {
                let x = self.user_locals[*i];
                self.emit(I::LocalGet(x));
            }
            E::I(v) => self.emit(I::I64Const(*v)),
            E::F(v) => self.emit(I::F64Const(Ieee64::from(*v))),
            E::B(b) => self.emit(I::I32Const(*b as i32)),
            E::Len(i) => {
                let len = self.param_locals[*i].1;
                self.emit(I::LocalGet(len));
                self.emit(I::I64ExtendI32U);
            }
            E::Byte(i, idx) => {
                let (addr, len) = self.param_locals[*i];
                let t = self.local(ValType::I64);
                self.expr(idx);
                self.emit(I::LocalTee(t));
                // Unsigned, so a negative index is out of range too.
                self.emit(I::LocalGet(len));
                self.emit(I::I64ExtendI32U);
                self.emit(I::I64GeU);
                self.block(I::If(BlockType::Empty), Frame::Other);
                self.fail(ERR_BOUNDS);
                self.end();
                self.emit(I::LocalGet(addr));
                self.emit(I::LocalGet(t));
                self.emit(I::I32WrapI64);
                self.emit(I::I32Add);
                self.emit(I::I32Load8U(mem(0)));
                self.emit(I::I64ExtendI32U);
            }
            E::ToF64(a) => {
                self.expr(a);
                self.emit(I::F64ConvertI64S);
            }
            E::If(c, a, b) => {
                let t = val_type(self.ty(a));
                self.expr(c);
                self.block(I::If(BlockType::Result(t)), Frame::Other);
                self.expr(a);
                self.emit(I::Else);
                self.expr(b);
                self.end();
            }
            E::Bin(Op::And, a, b) => {
                self.expr(a);
                self.block(I::If(BlockType::Result(ValType::I32)), Frame::Other);
                self.expr(b);
                self.emit(I::Else);
                self.emit(I::I32Const(0));
                self.end();
            }
            E::Bin(Op::Or, a, b) => {
                self.expr(a);
                self.block(I::If(BlockType::Result(ValType::I32)), Frame::Other);
                self.emit(I::I32Const(1));
                self.emit(I::Else);
                self.expr(b);
                self.end();
            }
            E::Bin(op, a, b) => match self.ty(a) {
                Ty::I64 => self.i64_op(*op, a, b),
                Ty::F64 if matches!(op, Op::Add | Op::Sub | Op::Mul | Op::Div) => {
                    self.f64_op(*op, a, b)
                }
                Ty::F64 => {
                    self.expr(a);
                    self.expr(b);
                    self.emit(match op {
                        Op::Lt => I::F64Lt,
                        Op::Le => I::F64Le,
                        Op::Gt => I::F64Gt,
                        Op::Ge => I::F64Ge,
                        Op::Eq => I::F64Eq,
                        Op::Ne => I::F64Ne,
                        _ => unimplemented!("{op:?} on f64"),
                    });
                }
                Ty::Bool => {
                    self.expr(a);
                    self.expr(b);
                    self.emit(match op {
                        Op::Eq => I::I32Eq,
                        Op::Ne => I::I32Ne,
                        _ => unimplemented!("{op:?} on bool"),
                    });
                }
                t => unimplemented!("{op:?} on {t:?}"),
            },
        }
    }

    /// Float arithmetic, under §4's rules: dividing by zero (either
    /// sign) panics, and so does a NaN result (`inf - inf`, `0 * inf`).
    /// Infinities are allowed.
    fn f64_op(&mut self, op: Op, a: &E, b: &E) {
        let (tb, tr) = (self.local(ValType::F64), self.local(ValType::F64));
        self.expr(a);
        self.expr(b);
        if matches!(op, Op::Div) {
            // `-0.0 = 0.0` in IEEE, so one comparison covers both zeros.
            self.emit(I::LocalTee(tb));
            self.emit(I::F64Const(Ieee64::from(0.0)));
            self.emit(I::F64Eq);
            self.block(I::If(BlockType::Empty), Frame::Other);
            self.fail(ERR_DIV_ZERO);
            self.end();
            self.emit(I::LocalGet(tb));
        }
        self.emit(match op {
            Op::Add => I::F64Add,
            Op::Sub => I::F64Sub,
            Op::Mul => I::F64Mul,
            Op::Div => I::F64Div,
            _ => unreachable!(),
        });
        // NaN is the only value not equal to itself.
        self.emit(I::LocalTee(tr));
        self.emit(I::LocalGet(tr));
        self.emit(I::F64Ne);
        self.block(I::If(BlockType::Empty), Frame::Other);
        self.fail(ERR_NAN);
        self.end();
        self.emit(I::LocalGet(tr));
    }

    fn i64_op(&mut self, op: Op, a: &E, b: &E) {
        let cmp = match op {
            Op::Lt => Some(I::I64LtS),
            Op::Le => Some(I::I64LeS),
            Op::Gt => Some(I::I64GtS),
            Op::Ge => Some(I::I64GeS),
            Op::Eq => Some(I::I64Eq),
            Op::Ne => Some(I::I64Ne),
            _ => None,
        };
        if let Some(c) = cmp {
            self.expr(a);
            self.expr(b);
            self.emit(c);
            return;
        }
        let (ta, tb, tr) = (
            self.local(ValType::I64),
            self.local(ValType::I64),
            self.local(ValType::I64),
        );
        self.expr(a);
        self.emit(I::LocalSet(ta));
        self.expr(b);
        self.emit(I::LocalSet(tb));
        let get = |x| I::LocalGet(x);
        match op {
            Op::Div | Op::Rem => {
                // b = 0 panics; MIN / -1 overflows (WASM would trap anyway,
                // but this names the error).
                self.emit(get(tb));
                self.emit(I::I64Eqz);
                self.block(I::If(BlockType::Empty), Frame::Other);
                self.fail(ERR_DIV_ZERO);
                self.end();
                if matches!(op, Op::Div) {
                    self.emit(get(ta));
                    self.emit(I::I64Const(i64::MIN));
                    self.emit(I::I64Eq);
                    self.emit(get(tb));
                    self.emit(I::I64Const(-1));
                    self.emit(I::I64Eq);
                    self.emit(I::I32And);
                    self.block(I::If(BlockType::Empty), Frame::Other);
                    self.fail(ERR_OVERFLOW);
                    self.end();
                }
                self.emit(get(ta));
                self.emit(get(tb));
                self.emit(if matches!(op, Op::Div) {
                    I::I64DivS
                } else {
                    I::I64RemS
                });
                return;
            }
            _ => {}
        }
        self.emit(get(ta));
        self.emit(get(tb));
        self.emit(match op {
            Op::Add => I::I64Add,
            Op::Sub => I::I64Sub,
            Op::Mul => I::I64Mul,
            _ => unreachable!(),
        });
        self.emit(I::LocalSet(tr));
        if self.checks.overflow {
            match op {
                // Overflow iff both operands' signs differ from the result's.
                Op::Add => {
                    self.emit(get(ta));
                    self.emit(get(tr));
                    self.emit(I::I64Xor);
                    self.emit(get(tb));
                    self.emit(get(tr));
                    self.emit(I::I64Xor);
                    self.emit(I::I64And);
                    self.emit(I::I64Const(0));
                    self.emit(I::I64LtS);
                }
                // Overflow iff the operands' signs differ and the result's
                // sign differs from a's.
                Op::Sub => {
                    self.emit(get(ta));
                    self.emit(get(tb));
                    self.emit(I::I64Xor);
                    self.emit(get(ta));
                    self.emit(get(tr));
                    self.emit(I::I64Xor);
                    self.emit(I::I64And);
                    self.emit(I::I64Const(0));
                    self.emit(I::I64LtS);
                }
                // Overflow iff a != 0 and r / a != b, or a = -1 and b = MIN.
                Op::Mul => {
                    self.emit(get(ta));
                    self.emit(I::I64Const(-1));
                    self.emit(I::I64Eq);
                    self.emit(get(tb));
                    self.emit(I::I64Const(i64::MIN));
                    self.emit(I::I64Eq);
                    self.emit(I::I32And);
                    self.block(I::If(BlockType::Empty), Frame::Other);
                    self.fail(ERR_OVERFLOW);
                    self.end();
                    self.emit(get(ta));
                    self.emit(I::I64Eqz);
                    self.block(I::If(BlockType::Result(ValType::I32)), Frame::Other);
                    self.emit(I::I32Const(0));
                    self.emit(I::Else);
                    self.emit(get(tr));
                    self.emit(get(ta));
                    self.emit(I::I64DivS);
                    self.emit(get(tb));
                    self.emit(I::I64Ne);
                    self.end();
                }
                _ => unreachable!(),
            }
            self.block(I::If(BlockType::Empty), Frame::Other);
            self.fail(ERR_OVERFLOW);
            self.end();
        }
        self.emit(get(tr));
    }

    fn stmts(&mut self, ss: &[S]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &S) {
        match s {
            S::Set(i, e) => {
                self.expr(e);
                let x = self.user_locals[*i];
                self.emit(I::LocalSet(x));
            }
            S::If(c, t, e) => {
                self.expr(c);
                self.block(I::If(BlockType::Empty), Frame::Other);
                self.stmts(t);
                if !e.is_empty() {
                    self.emit(I::Else);
                    self.stmts(e);
                }
                self.end();
            }
            S::While(c, body) => {
                self.block(I::Block(BlockType::Empty), Frame::Break);
                self.block(I::Loop(BlockType::Empty), Frame::Continue);
                self.step();
                self.expr(c);
                self.emit(I::I32Eqz);
                self.emit(I::BrIf(self.depth(Frame::Break)));
                self.stmts(body);
                self.emit(I::Br(self.depth(Frame::Continue)));
                self.end();
                self.end();
            }
            S::For {
                var,
                from,
                to,
                inclusive,
                step,
                body,
            } => {
                let v = self.user_locals[*var];
                let last = self.local(ValType::I64);
                self.expr(from);
                self.emit(I::LocalSet(v));
                self.expr(to);
                self.emit(I::LocalSet(last));
                self.block(I::Block(BlockType::Empty), Frame::Break);
                self.block(I::Loop(BlockType::Empty), Frame::Other);
                self.step();
                self.emit(I::LocalGet(v));
                self.emit(I::LocalGet(last));
                self.emit(if *inclusive { I::I64LeS } else { I::I64LtS });
                self.emit(I::I32Eqz);
                self.emit(I::BrIf(self.depth(Frame::Break)));
                // `continue` leaves this block, to the increment.
                self.block(I::Block(BlockType::Empty), Frame::Continue);
                self.stmts(body);
                self.end();
                // Is there a next value? Here `v` is in the range, so
                // `last - v` fits in a u64; comparing it with the step,
                // rather than adding first, cannot wrap at i64::MAX.
                assert!(*step > 0, "ranges count up");
                self.emit(I::LocalGet(last));
                self.emit(I::LocalGet(v));
                self.emit(I::I64Sub);
                self.emit(I::I64Const(*step));
                self.emit(if *inclusive { I::I64LtU } else { I::I64LeU });
                self.emit(I::BrIf(self.depth(Frame::Break)));
                self.emit(I::LocalGet(v));
                self.emit(I::I64Const(*step));
                self.emit(I::I64Add);
                self.emit(I::LocalSet(v));
                self.emit(I::Br(self.depth(Frame::Other)));
                self.end();
                self.end();
            }
            S::Break => self.emit(I::Br(self.depth(Frame::Break))),
            S::Continue => self.emit(I::Br(self.depth(Frame::Continue))),
            S::Return(r) => {
                self.result(r);
                self.emit(I::Br(self.depth(Frame::RowDone)));
            }
        }
    }

    /// Stores the row's result into the output buffer(s).
    fn result(&mut self, r: &R) {
        let (out, vals) = self.out_ptrs;
        match (self.f.ret, r) {
            (Ty::OptI64, R::Some(_) | R::None) => {
                self.row_addr(out, 0);
                self.emit(I::I32Const(matches!(r, R::Some(_)) as i32));
                self.emit(I::I32Store8(mem(0)));
                self.row_addr(vals, 3);
                match r {
                    R::Some(e) => self.expr(e),
                    _ => self.emit(I::I64Const(0)),
                }
                self.emit(I::I64Store(mem(3)));
            }
            (Ty::I64, R::Val(e)) => {
                self.row_addr(out, 3);
                self.expr(e);
                self.emit(I::I64Store(mem(3)));
            }
            (Ty::F64, R::Val(e)) => {
                self.row_addr(out, 3);
                self.expr(e);
                self.emit(I::F64Store(mem(3)));
            }
            (Ty::Bool, R::Val(e)) => {
                self.row_addr(out, 0);
                self.expr(e);
                self.emit(I::I32Store8(mem(0)));
            }
            (t, r) => panic!("result {r:?} does not fit {t:?}"),
        }
    }

    fn run(mut self) -> (Vec<ValType>, Vec<ValType>, Vec<I<'static>>) {
        let f = self.f;
        // row = start
        self.emit(I::LocalGet(1));
        self.emit(I::LocalSet(self.row));
        self.block(I::Block(BlockType::Empty), Frame::Other);
        self.block(I::Loop(BlockType::Empty), Frame::Other);
        let (rows_exit, rows_loop) = (1, 0);
        self.emit(I::LocalGet(self.row));
        self.emit(I::LocalGet(0));
        self.emit(I::I32GeU);
        self.emit(I::BrIf(rows_exit));
        if self.checks.steps {
            self.emit(I::GlobalGet(GLOBAL_BUDGET));
            self.emit(I::LocalSet(self.left));
        }
        self.step();
        // Load the row's arguments.
        for (i, t) in f.params.iter().enumerate() {
            let (ptr, data) = self.arg_ptrs[i];
            let (x, len) = self.param_locals[i];
            match t {
                Ty::I64 => {
                    self.row_addr(ptr, 3);
                    self.emit(I::I64Load(mem(3)));
                    self.emit(I::LocalSet(x));
                }
                Ty::F64 => {
                    self.row_addr(ptr, 3);
                    self.emit(I::F64Load(mem(3)));
                    self.emit(I::LocalSet(x));
                }
                Ty::Str => {
                    // addr = data + offsets[row]; len = offsets[row + 1] - offsets[row]
                    self.row_addr(ptr, 2);
                    self.emit(I::I32Load(mem(2)));
                    self.emit(I::LocalTee(len));
                    self.emit(I::LocalGet(data));
                    self.emit(I::I32Add);
                    self.emit(I::LocalSet(x));
                    self.row_addr(ptr, 2);
                    self.emit(I::I32Load(mem_at(4, 2)));
                    self.emit(I::LocalGet(len));
                    self.emit(I::I32Sub);
                    self.emit(I::LocalSet(len));
                }
                t => unimplemented!("parameter of type {t:?}"),
            }
        }
        // Locals start at zero.
        for (i, t) in f.locals.iter().enumerate() {
            let x = self.user_locals[i];
            self.emit(match t {
                Ty::I64 => I::I64Const(0),
                Ty::F64 => I::F64Const(Ieee64::from(0.0)),
                _ => I::I32Const(0),
            });
            self.emit(I::LocalSet(x));
        }
        self.block(I::Block(BlockType::Empty), Frame::RowDone);
        self.stmts(&f.body);
        self.result(&f.result);
        self.end();
        // The row is done: charge it.
        if self.checks.steps {
            self.emit(I::LocalGet(self.left));
            self.emit(I::GlobalSet(GLOBAL_BUDGET));
        }
        self.emit(I::LocalGet(self.row));
        self.emit(I::I32Const(1));
        self.emit(I::I32Add);
        self.emit(I::LocalSet(self.row));
        self.emit(I::Br(rows_loop));
        self.end();
        self.end();
        self.emit(I::LocalGet(0));
        self.emit(I::End);
        let params = vec![ValType::I32; self.n_params as usize];
        (params, self.locals, self.code)
    }
}

/// The module for `f`: exports `run`, `memory`, `budget` and `err`.
fn compile(f: &Func, checks: Checks) -> Vec<u8> {
    let (params, locals, code) = Gen::new(f, checks).run();
    let mut m = WasmModule::new();
    let mut types = TypeSection::new();
    types.ty().function(params, [ValType::I32]);
    m.section(&types);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    m.section(&funcs);
    let mut mems = MemorySection::new();
    mems.memory(MemoryType {
        minimum: 1,
        maximum: Some(4096),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    m.section(&mems);
    let mut globals = GlobalSection::new();
    globals.global(
        GlobalType {
            val_type: ValType::I64,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i64_const(0),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    m.section(&globals);
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, 0);
    exports.export("memory", ExportKind::Memory, 0);
    exports.export("budget", ExportKind::Global, GLOBAL_BUDGET);
    exports.export("err", ExportKind::Global, GLOBAL_ERR);
    m.section(&exports);
    let mut codes = CodeSection::new();
    let mut func = Function::new_with_locals_types(locals);
    for i in &code {
        func.instruction(i);
    }
    codes.function(&func);
    m.section(&codes);
    m.finish()
}

// ---------------------------------------------------------------------------
// The statement's limits

/// A statement's step budget, shared by every batch and partition.
struct Budget {
    state: Mutex<Pool>,
    freed: Condvar,
    /// The most a batch reserves at a time.
    slice: u64,
}

struct Pool {
    remaining: u64,
    outstanding: u64,
    charged: u64,
}

impl Budget {
    fn new(total: u64) -> Self {
        Budget {
            state: Mutex::new(Pool {
                remaining: total,
                outstanding: 0,
                charged: 0,
            }),
            freed: Condvar::new(),
            slice: 1 << 20,
        }
    }

    /// Reserves up to `want` steps. Returns the amount, and whether it was
    /// everything left with nothing else outstanding: if a row cannot
    /// complete even then, the statement is over budget.
    fn reserve(&self, want: u64) -> (u64, bool) {
        let mut s = self.state.lock().unwrap();
        loop {
            if s.remaining >= want {
                s.remaining -= want;
                s.outstanding += want;
                return (want, false);
            }
            if s.outstanding == 0 {
                let all = s.remaining;
                s.remaining = 0;
                s.outstanding = all;
                return (all, true);
            }
            // Others hold reservations; they will return what they do
            // not use.
            s = self.freed.wait(s).unwrap();
        }
    }

    fn commit(&self, reserved: u64, charged: u64) {
        let mut s = self.state.lock().unwrap();
        s.outstanding -= reserved;
        s.remaining += reserved - charged;
        s.charged += charged;
        self.freed.notify_all();
    }

    fn charged(&self) -> u64 {
        self.state.lock().unwrap().charged
    }
}

/// Engines, with and without epoch interruption, and the ticker that
/// advances the epoch every millisecond.
static ENGINES: LazyLock<(Engine, Engine)> = LazyLock::new(|| {
    let plain = Engine::new(&Config::new()).unwrap();
    let mut c = Config::new();
    c.epoch_interruption(true);
    let epochs = Engine::new(&c).unwrap();
    let e = epochs.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(1));
            e.increment_epoch();
        }
    });
    (plain, epochs)
});

#[derive(Debug, PartialEq)]
enum Fail {
    Overflow,
    DivZero,
    Bounds,
    NaN,
    OverBudget,
    Timeout,
    Other(String),
}

/// A compiled function, with what one statement allows it.
struct Compiled {
    f: Func,
    module: Module,
    epochs: bool,
    /// Whether the module counts steps, and so needs a budget to run.
    steps: bool,
    budget: Option<Arc<Budget>>,
    deadline: Option<Instant>,
}

impl Compiled {
    fn new(f: Func, checks: Checks, epochs: bool) -> Self {
        let wasm = compile(&f, checks);
        let engine = if epochs { &ENGINES.1 } else { &ENGINES.0 };
        let module = Module::new(engine, &wasm).expect("generated module is valid");
        Compiled {
            f,
            module,
            epochs,
            steps: checks.steps,
            budget: None,
            deadline: None,
        }
    }

    fn with_budget(mut self, b: Arc<Budget>) -> Self {
        self.budget = Some(b);
        self
    }

    fn with_timeout(mut self, d: Duration) -> Self {
        self.deadline = Some(Instant::now() + d);
        self
    }

    /// Runs one batch: lay out buffers, call `run` until every row is done.
    fn call(&self, args: &[ArrayRef]) -> Result<ArrayRef, Fail> {
        let n = args.first().map_or(0, |a| a.len());
        if self.steps && self.budget.is_none() {
            return Err(Fail::Other("step checks need a budget".into()));
        }
        // A batch that starts after the deadline fails at once, rather
        // than being given another tick.
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(Fail::Timeout);
        }
        let mut store = Store::new(self.module.engine(), ());
        if self.epochs {
            let ticks = match self.deadline {
                Some(d) => d
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .max(1) as u64,
                None => u64::MAX / 2,
            };
            store.set_epoch_deadline(ticks);
        }
        let instance =
            Instance::new(&mut store, &self.module, &[]).map_err(|e| Fail::Other(e.to_string()))?;
        let memory = instance.get_memory(&mut store, "memory").unwrap();

        // Lay out: each argument's buffers, then the result buffers.
        let mut bytes: Vec<u8> = vec![];
        let mut ptrs: Vec<i32> = vec![];
        let base = 0usize;
        let put = |data: &[u8], bytes: &mut Vec<u8>| -> i32 {
            while bytes.len() % 8 != 0 {
                bytes.push(0);
            }
            let at = base + bytes.len();
            bytes.extend_from_slice(data);
            at as i32
        };
        for (a, t) in args.iter().zip(&self.f.params) {
            match t {
                Ty::I64 => {
                    let v = a.as_primitive::<Int64Type>();
                    ptrs.push(put(bytemuck_i64(v.values()), &mut bytes));
                }
                Ty::F64 => {
                    let v = a.as_primitive::<Float64Type>();
                    ptrs.push(put(bytemuck_f64(v.values()), &mut bytes));
                }
                Ty::Str => {
                    // A sliced array's offsets index its whole data buffer,
                    // so copy only the bytes this slice uses, and make the
                    // offsets relative to them.
                    let s = a.as_string::<i32>();
                    let offs = s.value_offsets();
                    let (first, last) = (offs[0], offs[offs.len() - 1]);
                    let rel: Vec<u8> = offs
                        .iter()
                        .flat_map(|o| (o - first).to_le_bytes())
                        .collect();
                    ptrs.push(put(&rel, &mut bytes));
                    ptrs.push(put(
                        &s.value_data()[first as usize..last as usize],
                        &mut bytes,
                    ));
                }
                _ => unreachable!(),
            }
        }
        let (out_a, out_b) = match self.f.ret {
            Ty::OptI64 => {
                let a = put(&vec![0; n], &mut bytes);
                (a, put(&vec![0; n * 8], &mut bytes))
            }
            Ty::Bool => (put(&vec![0; n], &mut bytes), 0),
            _ => (put(&vec![0; n * 8], &mut bytes), 0),
        };
        ptrs.push(out_a);
        if self.f.ret == Ty::OptI64 {
            ptrs.push(out_b);
        }
        let pages = bytes.len().div_ceil(65536) as u64;
        if pages > 1 {
            memory
                .grow(&mut store, pages - 1)
                .map_err(|e| Fail::Other(e.to_string()))?;
        }
        memory.data_mut(&mut store)[..bytes.len()].copy_from_slice(&bytes);

        let run = instance.get_func(&mut store, "run").unwrap();
        let budget_g = instance.get_global(&mut store, "budget").unwrap();
        let err_g = instance.get_global(&mut store, "err").unwrap();
        let mut start = 0usize;
        let mut want = self.budget.as_ref().map_or(0, |b| b.slice);
        while start < n {
            let reserved = self.budget.as_ref().map(|b| b.reserve(want));
            if let Some((amount, _)) = reserved {
                budget_g.set(&mut store, Val::I64(amount as i64)).unwrap();
            }
            let mut call_args = vec![Val::I32(n as i32), Val::I32(start as i32)];
            call_args.extend(ptrs.iter().map(|p| Val::I32(*p)));
            let mut ret = [Val::I32(0)];
            let r = run.call(&mut store, &call_args, &mut ret);
            if let (Some(b), Some((amount, _))) = (&self.budget, reserved) {
                let left = budget_g.get(&mut store).unwrap_i64().max(0) as u64;
                b.commit(amount, amount - left.min(amount));
            }
            if let Err(e) = r {
                return Err(match e.downcast_ref::<Trap>() {
                    Some(Trap::Interrupt) => Fail::Timeout,
                    Some(Trap::UnreachableCodeReached) => {
                        match err_g.get(&mut store).unwrap_i32() {
                            ERR_OVERFLOW => Fail::Overflow,
                            ERR_DIV_ZERO => Fail::DivZero,
                            ERR_BOUNDS => Fail::Bounds,
                            ERR_NAN => Fail::NaN,
                            c => Fail::Other(format!("error code {c}")),
                        }
                    }
                    Some(Trap::IntegerDivisionByZero) => Fail::DivZero,
                    Some(Trap::IntegerOverflow) => Fail::Overflow,
                    _ => Fail::Other(e.to_string()),
                });
            }
            let done = ret[0].unwrap_i32() as usize;
            if done > start {
                start = done;
                want = self.budget.as_ref().map_or(0, |b| b.slice);
            } else {
                // One row needs more than the slice: ask for more, unless
                // it already had everything left.
                match reserved {
                    Some((_, true)) => return Err(Fail::OverBudget),
                    _ => want = want.saturating_mul(2),
                }
            }
        }

        let data = memory.data(&store);
        let read_i64 = |at: i32| -> Vec<i64> {
            (0..n)
                .map(|i| {
                    let o = at as usize + i * 8;
                    i64::from_le_bytes(data[o..o + 8].try_into().unwrap())
                })
                .collect()
        };
        Ok(match self.f.ret {
            Ty::I64 => Arc::new(Int64Array::from(read_i64(out_a))),
            Ty::F64 => Arc::new(Float64Array::from(
                read_i64(out_a)
                    .into_iter()
                    .map(|b| f64::from_bits(b as u64))
                    .collect::<Vec<_>>(),
            )),
            Ty::Bool => Arc::new(BooleanArray::from(
                (0..n)
                    .map(|i| data[out_a as usize + i] != 0)
                    .collect::<Vec<_>>(),
            )),
            Ty::OptI64 => Arc::new(StructArray::new(
                option_fields(),
                vec![
                    Arc::new(UInt8Array::from(
                        data[out_a as usize..out_a as usize + n].to_vec(),
                    )),
                    Arc::new(Int64Array::from(read_i64(out_b))),
                ],
                None,
            )),
            Ty::Str => unreachable!(),
        })
    }
}

fn option_fields() -> Fields {
    Fields::from(vec![
        Field::new("tag", DataType::UInt8, false),
        Field::new("some", DataType::Int64, false),
    ])
}

fn bytemuck_i64(v: &[i64]) -> &[u8] {
    // SAFETY: i64 has no padding, and u8 has alignment 1.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}

fn bytemuck_f64(v: &[f64]) -> &[u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}

// ---------------------------------------------------------------------------
// In DataFusion

#[derive(Debug)]
struct Udf {
    c: Arc<Compiled>,
    signature: Signature,
    failed: Arc<Mutex<Option<String>>>,
}

impl std::fmt::Debug for Compiled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.f.name)
    }
}

impl PartialEq for Udf {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.c, &o.c)
    }
}
impl Eq for Udf {}
impl std::hash::Hash for Udf {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.c.f.name.hash(h)
    }
}

fn arrow_type(t: Ty) -> DataType {
    match t {
        Ty::I64 => DataType::Int64,
        Ty::F64 => DataType::Float64,
        Ty::Bool => DataType::Boolean,
        Ty::Str => DataType::Utf8,
        Ty::OptI64 => DataType::Struct(option_fields()),
    }
}

impl ScalarUDFImpl for Udf {
    fn name(&self) -> &str {
        self.c.f.name
    }
    fn signature(&self) -> &Signature {
        &self.signature
    }
    fn return_type(&self, _: &[DataType]) -> datafusion::error::Result<DataType> {
        Ok(arrow_type(self.c.f.ret))
    }
    fn invoke_with_args(
        &self,
        args: ScalarFunctionArgs,
    ) -> datafusion::error::Result<ColumnarValue> {
        let arrays = ColumnarValue::values_to_arrays(&args.args)?;
        self.c.call(&arrays).map(ColumnarValue::Array).map_err(|f| {
            *self.failed.lock().unwrap() = Some(format!("{f:?}"));
            datafusion::error::DataFusionError::Execution(format!(
                "{} failed: {f:?}",
                self.c.f.name
            ))
        })
    }
}

fn udf(c: Compiled) -> (ScalarUDF, Arc<Mutex<Option<String>>>) {
    let failed = Arc::new(Mutex::new(None));
    let signature = Signature::exact(
        c.f.params.iter().map(|t| arrow_type(*t)).collect(),
        Volatility::Immutable,
    );
    let u = Udf {
        c: Arc::new(c),
        signature,
        failed: failed.clone(),
    };
    (ScalarUDF::from(u), failed)
}

/// `steps(n)` over n = 1..=rows, as `parts` partitions of `batch`-row
/// batches, under `budget` steps. Returns the sum of results, or the
/// failure.
async fn steps_in_datafusion(
    rows: i64,
    parts: usize,
    batch: usize,
    budget: Arc<Budget>,
) -> Result<i64, String> {
    let ctx = SessionContext::new_with_config(SessionConfig::new().with_target_partitions(parts));
    let schema = Arc::new(Schema::new(vec![Field::new("n", DataType::Int64, false)]));
    let all = RecordBatch::try_new(
        schema.clone(),
        vec![Arc::new(Int64Array::from_iter_values(1..=rows))],
    )
    .unwrap();
    let per = (rows as usize).div_ceil(parts);
    let partitions: Vec<Vec<RecordBatch>> = (0..parts)
        .map(|p| {
            let (s, e) = (p * per, ((p + 1) * per).min(rows as usize));
            (s..e)
                .step_by(batch)
                .map(|o| all.slice(o, batch.min(e - o)))
                .collect()
        })
        .collect();
    ctx.register_table(
        "t",
        Arc::new(MemTable::try_new(schema, partitions).unwrap()),
    )
    .unwrap();
    let (f, failed) = udf(Compiled::new(
        steps_fn(),
        Checks {
            overflow: true,
            steps: true,
        },
        false,
    )
    .with_budget(budget));
    let df = ctx
        .table("t")
        .await
        .unwrap()
        .select(vec![f.call(vec![col("n")]).alias("s")])
        .unwrap();
    match df.collect().await {
        Ok(bs) => Ok(bs
            .iter()
            .map(|b| {
                b.column(0)
                    .as_primitive::<Int64Type>()
                    .values()
                    .iter()
                    .sum::<i64>()
            })
            .sum()),
        Err(_) => Err(failed.lock().unwrap().clone().unwrap_or_default()),
    }
}

// ---------------------------------------------------------------------------
// Checks

type Outcome = Result<String, String>;

fn ints(v: impl IntoIterator<Item = i64>) -> ArrayRef {
    Arc::new(Int64Array::from_iter_values(v))
}

fn strs(v: &[&str]) -> ArrayRef {
    Arc::new(StringArray::from(v.to_vec()))
}

const ALL: Checks = Checks {
    overflow: true,
    steps: true,
};

fn run_one(f: Func, args: &[ArrayRef]) -> Result<ArrayRef, Fail> {
    Compiled::new(f, ALL, false)
        .with_budget(Arc::new(Budget::new(u64::MAX / 4)))
        .call(args)
}

fn expect_fail(f: Func, args: &[ArrayRef], want: Fail) -> Outcome {
    match run_one(f, args) {
        Err(e) if e == want => Ok(String::new()),
        Err(e) => Err(format!("WRONG: failed with {e:?}, expected {want:?}")),
        Ok(_) => Err(format!("WRONG: no failure, expected {want:?}")),
    }
}

async fn checks() -> Vec<(&'static str, Outcome)> {
    let mut out: Vec<(&'static str, Outcome)> = vec![];
    let ns: Vec<i64> = (1..=10_000).collect();

    let r = run_one(steps_fn(), &[ints(ns.clone())]).map_err(|e| format!("ERR {e:?}"));
    out.push((
        "steps (while, if, i64)",
        r.and_then(|a| {
            let got = a.as_primitive::<Int64Type>().values().to_vec();
            let want: Vec<i64> = ns.iter().map(|n| steps_native(*n)).collect();
            if got == want {
                Ok(String::new())
            } else {
                Err("WRONG".into())
            }
        }),
    ));

    let words = [
        "",
        "a",
        "rocoto",
        "relational",
        "xyz",
        "queueing",
        "AEIOU",
        "naïve café",
    ];
    let r = run_one(vowels_fn(), &[strs(&words)]).map_err(|e| format!("ERR {e:?}"));
    out.push((
        "vowels (str argument, for over a range)",
        r.and_then(|a| {
            let got = a.as_primitive::<Int64Type>().values().to_vec();
            let want: Vec<i64> = words.iter().map(|w| vowels_native(w)).collect();
            if got == want {
                Ok(String::new())
            } else {
                Err(format!("WRONG: {got:?}, expected {want:?}"))
            }
        }),
    ));

    // DataFusion hands over sliced arrays: offsets that do not start at 0.
    let all = strs(&words);
    let r = run_one(vowels_fn(), &[all.slice(3, 4)]).map_err(|e| format!("ERR {e:?}"));
    out.push((
        "vowels on a sliced str array",
        r.and_then(|a| {
            let got = a.as_primitive::<Int64Type>().values().to_vec();
            let want: Vec<i64> = words[3..7].iter().map(|w| vowels_native(w)).collect();
            if got == want {
                Ok(String::new())
            } else {
                Err(format!("WRONG: {got:?}, expected {want:?}"))
            }
        }),
    ));

    let r = run_one(factor_fn(), &[ints(ns.clone())]).map_err(|e| format!("ERR {e:?}"));
    out.push((
        "smallest_factor (option result, step, break, return)",
        r.and_then(|a| {
            let s = a.as_struct();
            let tag = s
                .column(0)
                .as_primitive::<datafusion::arrow::datatypes::UInt8Type>();
            let val = s.column(1).as_primitive::<Int64Type>();
            for (i, n) in ns.iter().enumerate() {
                let got = (tag.value(i) == 1).then(|| val.value(i));
                if got != factor_native(*n) || (got.is_none() && val.value(i) != 0) {
                    return Err(format!("WRONG at {n}: {got:?}"));
                }
            }
            Ok(String::new())
        }),
    ));

    let hs: Vec<i64> = (0..500).collect();
    let r = run_one(harmonic_fn(), &[ints(hs.clone())]).map_err(|e| format!("ERR {e:?}"));
    out.push((
        "harmonic (f64 locals and result)",
        r.and_then(|a| {
            let got = a.as_primitive::<Float64Type>().values().to_vec();
            let want: Vec<f64> = hs.iter().map(|n| harmonic_native(*n)).collect();
            if got == want {
                Ok(String::new())
            } else {
                Err("WRONG: differs from native".into())
            }
        }),
    ));

    let r = run_one(is_long_fn(), &[strs(&words)]).map_err(|e| format!("ERR {e:?}"));
    out.push((
        "is_long (bool result)",
        r.and_then(|a| {
            let got: Vec<bool> = a.as_boolean().iter().map(|b| b.unwrap()).collect();
            let want: Vec<bool> = words.iter().map(|w| w.len() > 10).collect();
            if got == want {
                Ok(String::new())
            } else {
                Err(format!("WRONG: {got:?}"))
            }
        }),
    ));

    let ps: Vec<i64> = (0..100).collect();
    let r = run_one(picky_fn(), &[ints(ps.clone())]).map_err(|e| format!("ERR {e:?}"));
    out.push((
        "picky (continue, and, <=, >=, !=, -)",
        r.and_then(|a| {
            let got = a.as_primitive::<Int64Type>().values().to_vec();
            let want: Vec<i64> = ps.iter().map(|n| picky_native(*n)).collect();
            if got == want {
                Ok(String::new())
            } else {
                Err(format!("WRONG: {got:?}"))
            }
        }),
    ));
    out.push((
        "i64 overflow in - panics",
        expect_fail(negate_fn(), &[ints([1, i64::MIN])], Fail::Overflow),
    ));
    out.push((
        "i64 overflow panics",
        expect_fail(square_fn(), &[ints([3_037_000_500])], Fail::Overflow),
    ));
    out.push((
        "no overflow just below",
        match run_one(square_fn(), &[ints([3_037_000_499, -3_037_000_499])]) {
            Ok(_) => Ok(String::new()),
            Err(e) => Err(format!("WRONG: {e:?}")),
        },
    ));
    let floats = |v: &[f64]| -> ArrayRef { Arc::new(Float64Array::from(v.to_vec())) };
    let inf = f64::INFINITY;
    out.push((
        "f64: x / 0.0 and x / -0.0 panic",
        expect_fail(
            ratio_fn(),
            &[floats(&[1.0, 1.0]), floats(&[0.0, -0.0])],
            Fail::DivZero,
        ),
    ));
    out.push((
        "f64: inf - inf (NaN) panics",
        expect_fail(diff_fn(), &[floats(&[inf]), floats(&[inf])], Fail::NaN),
    ));
    out.push((
        "f64: infinities are allowed",
        match run_one(diff_fn(), &[floats(&[inf, 1e308]), floats(&[1.0, -1e308])]) {
            Ok(a)
                if a.as_primitive::<Float64Type>()
                    .values()
                    .iter()
                    .all(|v| v.is_infinite()) =>
            {
                Ok(String::new())
            }
            r => Err(format!("WRONG: {r:?}")),
        },
    ));
    let (froms, tos) = (
        [i64::MAX - 1, i64::MAX, i64::MIN, 5, 5],
        [i64::MAX, i64::MAX, i64::MIN + 2, 5, 4],
    );
    let r = Compiled::new(count_to_fn(), ALL, false)
        .with_budget(Arc::new(Budget::new(100)))
        .call(&[ints(froms), ints(tos)]);
    out.push((
        "ranges at the ends of i64 do not wrap",
        match r {
            Ok(a) if a.as_primitive::<Int64Type>().values().to_vec() == vec![2, 1, 3, 1, 0] => {
                Ok(String::new())
            }
            r => Err(format!("WRONG: {r:?}")),
        },
    ));
    out.push((
        "step checks without a budget fail rather than spin",
        match Compiled::new(steps_fn(), ALL, false).call(&[ints([5])]) {
            Err(Fail::Other(_)) => Ok(String::new()),
            r => Err(format!("WRONG: {r:?}")),
        },
    ));
    let late = Compiled::new(
        steps_fn(),
        Checks {
            overflow: true,
            steps: false,
        },
        true,
    )
    .with_timeout(Duration::from_millis(1));
    std::thread::sleep(Duration::from_millis(5));
    out.push((
        "a batch after the deadline times out",
        match late.call(&[ints([5])]) {
            Err(Fail::Timeout) => Ok(String::new()),
            r => Err(format!("WRONG: {r:?}")),
        },
    ));
    out.push((
        "division by zero panics",
        expect_fail(inverse_fn(), &[ints([5, 0])], Fail::DivZero),
    ));
    out.push((
        "byte out of range panics",
        expect_fail(
            tenth_byte_fn(),
            &[strs(&["long enough", "short"])],
            Fail::Bounds,
        ),
    ));

    // Step budget: the same total whatever the batching and parallelism.
    let rows = 20_000;
    let total = {
        let b = Arc::new(Budget::new(u64::MAX / 4));
        steps_in_datafusion(rows, 1, 8192, b.clone()).await.unwrap();
        b.charged()
    };
    // Per row: one step for the row, and one for each check of the loop's
    // condition, including the last, which exits.
    let want_total: u64 = (1..=rows).map(|n| 2 + steps_native(n) as u64).sum();
    out.push((
        "steps charged = per row, 2 + loop iterations",
        if total == want_total {
            Ok(format!("{total} steps"))
        } else {
            Err(format!("WRONG: {total}, expected {want_total}"))
        },
    ));
    for (name, parts, batch) in [
        (
            "budget = total passes: 1 partition, 8192-row batches",
            1,
            8192,
        ),
        (
            "budget = total passes: 8 partitions, 100-row batches",
            8,
            100,
        ),
        ("budget = total passes: 8 partitions, 7-row batches", 8, 7),
    ] {
        let b = Arc::new(Budget::new(total));
        let r = steps_in_datafusion(rows, parts, batch, b.clone()).await;
        out.push((
            name,
            match r {
                Ok(_) if b.charged() == total => Ok(String::new()),
                Ok(_) => Err(format!("WRONG: charged {}", b.charged())),
                Err(e) => Err(format!("WRONG: failed: {e}")),
            },
        ));
    }
    for (name, parts, batch) in [
        (
            "budget = total - 1 fails: 1 partition, 8192-row batches",
            1,
            8192,
        ),
        (
            "budget = total - 1 fails: 8 partitions, 100-row batches",
            8,
            100,
        ),
        (
            "budget = total - 1 fails: 8 partitions, 7-row batches",
            8,
            7,
        ),
    ] {
        let mut small = Budget::new(total - 1);
        small.slice = 1000; // force many reservations
        let r = steps_in_datafusion(rows, parts, batch, Arc::new(small)).await;
        out.push((
            name,
            match r {
                Err(e) if e == "OverBudget" => Ok(String::new()),
                Err(e) => Err(format!("WRONG: failed with {e}")),
                Ok(_) => Err("WRONG: passed".into()),
            },
        ));
    }
    out.push((
        "endless loop runs out of budget",
        match Compiled::new(spin_fn(), ALL, false)
            .with_budget(Arc::new(Budget::new(10_000_000)))
            .call(&[ints([1])])
        {
            Err(Fail::OverBudget) => Ok(String::new()),
            r => Err(format!("WRONG: {r:?}")),
        },
    ));

    // Timeout: no step budget, an epoch deadline of 50 ms.
    let t = Instant::now();
    let r = Compiled::new(
        spin_fn(),
        Checks {
            overflow: true,
            steps: false,
        },
        true,
    )
    .with_timeout(Duration::from_millis(50))
    .call(&[ints([1])]);
    let ms = t.elapsed().as_millis();
    out.push((
        "endless loop times out (50 ms deadline)",
        match r {
            Err(Fail::Timeout) if ms < 250 => Ok(format!("after {ms} ms")),
            Err(Fail::Timeout) => Err(format!("WRONG: took {ms} ms")),
            r => Err(format!("WRONG: {r:?}")),
        },
    ));
    out
}

// ---------------------------------------------------------------------------
// Benchmark

fn bench() {
    let ns: Vec<i64> = (1..=200_000).collect();
    let words: Vec<String> = (0..200_000)
        .map(|i| {
            "the quick brown fox jumps over the lazy dog"
                .chars()
                .cycle()
                .skip(i % 40)
                .take(20 + i % 30)
                .collect()
        })
        .collect();
    let word_refs: Vec<&str> = words.iter().map(|s| s.as_str()).collect();
    let time = |f: &mut dyn FnMut()| -> f64 {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t = Instant::now();
            f();
            best = best.min(t.elapsed().as_secs_f64() * 1e9);
        }
        best
    };
    let batches = |rows: usize| {
        (0..rows)
            .step_by(8192)
            .map(move |o| (o, 8192.min(rows - o)))
    };

    println!("\nns per row, 200k rows in 8192-row batches, best of 5\n");
    println!("{:<34}{:>10}{:>10}", "", "steps", "vowels");
    use std::hint::black_box;
    let nat_s = time(&mut || {
        for n in black_box(&ns) {
            black_box(steps_native(black_box(*n)));
        }
    }) / ns.len() as f64;
    let nat_v = time(&mut || {
        for w in black_box(&word_refs) {
            black_box(vowels_native(black_box(w)));
        }
    }) / ns.len() as f64;
    println!("{:<34}{nat_s:>10.1}{nat_v:>10.1}", "native Rust");
    let s_arr = ints(ns.clone());
    let v_arr = strs(&word_refs);
    for (name, checks, epochs, budget) in [
        (
            "WASM, no checks",
            Checks {
                overflow: false,
                steps: false,
            },
            false,
            false,
        ),
        (
            "+ overflow checks",
            Checks {
                overflow: true,
                steps: false,
            },
            false,
            false,
        ),
        (
            "+ overflow, epochs (timeout)",
            Checks {
                overflow: true,
                steps: false,
            },
            true,
            false,
        ),
        (
            "+ overflow, step budget",
            Checks {
                overflow: true,
                steps: true,
            },
            false,
            true,
        ),
        (
            "+ overflow, steps and epochs",
            Checks {
                overflow: true,
                steps: true,
            },
            true,
            true,
        ),
    ] {
        let mut per = vec![];
        for (f, arr) in [(steps_fn(), &s_arr), (vowels_fn(), &v_arr)] {
            let mut c = Compiled::new(f, checks, epochs);
            if budget {
                c = c.with_budget(Arc::new(Budget::new(u64::MAX / 4)));
            }
            let ns_total = time(&mut || {
                for (o, len) in batches(arr.len()) {
                    c.call(&[arr.slice(o, len)]).unwrap();
                }
            });
            per.push(ns_total / arr.len() as f64);
        }
        println!("{name:<34}{:>10.1}{:>10.1}", per[0], per[1]);
    }

    // The fixed cost of a batch (instance, layout, copies): vowels over
    // empty strings, and over the same strings with the loop body empty.
    let empty: Vec<&str> = vec![""; 200_000];
    let e_arr = strs(&empty);
    let c = Compiled::new(
        vowels_fn(),
        Checks {
            overflow: true,
            steps: false,
        },
        false,
    );
    let per = time(&mut || {
        for (o, len) in batches(e_arr.len()) {
            c.call(&[e_arr.slice(o, len)]).unwrap();
        }
    }) / e_arr.len() as f64;
    println!(
        "{:<34}{:>10}{per:>10.1}",
        "per-batch cost only (empty strs)", ""
    );
    let mut bare = vowels_fn();
    let S::For { body, .. } = &mut bare.body[0] else {
        unreachable!()
    };
    body.clear();
    let c = Compiled::new(
        bare,
        Checks {
            overflow: true,
            steps: false,
        },
        false,
    );
    let per = time(&mut || {
        for (o, len) in batches(v_arr.len()) {
            c.call(&[v_arr.slice(o, len)]).unwrap();
        }
    }) / v_arr.len() as f64;
    println!("{:<34}{:>10}{per:>10.1}", "loop with an empty body", "");
    let long = "x".repeat(50_000_000);
    let l_arr = strs(&[long.as_str()]);
    let t = Instant::now();
    c.call(&[l_arr]).unwrap();
    let per_iter = t.elapsed().as_secs_f64() * 1e9 / long.len() as f64;
    println!(
        "{:<34}{:>10}{per_iter:>10.2}",
        "  per iteration, one 50M-byte row", ""
    );
}

#[tokio::main]
async fn main() {
    if std::env::var("BENCH").is_ok() {
        bench();
        return;
    }
    println!();
    let mut failed = 0;
    for (name, r) in checks().await {
        match r {
            Ok(note) => println!("{name:<58}ok     {note}"),
            Err(e) => {
                failed += 1;
                println!("{name:<58}{e}")
            }
        }
    }
    if failed > 0 {
        println!("\n{failed} checks failed");
        std::process::exit(1);
    }
}
