// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! A thread-local set for the length of one call.
//!
//! The printer keeps a little state in thread-locals: whether it is in a
//! head ([`super::control`]), and which block begins a statement
//! ([`super::stmt`]). Each is set, a call runs, and the old value is put
//! back, by a guard, so that a panic inside the call, from a caller's
//! writer say, can't leave it set for the next print on that thread:
//!
//! ```text
//!   with(&HEAD, true, f)    HEAD = true ─ f() ─┬─ returns ─┬─ HEAD = old
//!                                              └─ panics ──┘
//! ```

use std::cell::Cell;
use std::thread::LocalKey;

/// Runs `f` with `key` set to `value`, then sets it back, whether `f`
/// returns or panics.
pub fn with<C: Copy + 'static, T>(
    key: &'static LocalKey<Cell<C>>,
    value: C,
    f: impl FnOnce() -> T,
) -> T {
    let _restore = Restore {
        key,
        outer: key.with(|c| c.replace(value)),
    };
    f()
}

/// Puts `outer` back in `key` when dropped.
struct Restore<C: Copy + 'static> {
    key: &'static LocalKey<Cell<C>>,
    outer: C,
}

impl<C: Copy + 'static> Drop for Restore<C> {
    fn drop(&mut self) {
        // The thread-local is gone only while the thread exits, when
        // nothing reads it again.
        let _ = self.key.try_with(|c| c.set(self.outer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static FLAG: Cell<bool> = const { Cell::new(false) };
    }

    #[test]
    fn the_value_is_set_back_after_a_return_and_after_a_panic() {
        assert!(with(&FLAG, true, || FLAG.get()));
        assert!(!FLAG.get());
        let caught = std::panic::catch_unwind(|| with(&FLAG, true, || panic!("in f")));
        assert!(caught.is_err());
        assert!(!FLAG.get());
    }
}
