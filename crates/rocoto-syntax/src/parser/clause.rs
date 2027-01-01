// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The clauses (§6.3, level 12), taken by the chain of
//! [`super::expr`] when it climbs from their level.
//!
//! ```text
//!   where = expr "where" expr, the predicate with no clause in it
//! ```
//!
//! A clause applies to everything before it, so `a join b where p` is
//! `(a join b) where p`. Its own operands take any expression but a
//! clause, so a predicate runs to the next clause: `r where a or b where
//! c` is `(r where a or b) where c`. Every place that takes a whole
//! expression takes a clause, but a guard (§6.2), which ends at `=>`.

use rocoto_ir::Span;

use super::Parser;
use super::error::ParseError;
use super::operand::Parsed;
use crate::ast::{Clause, ClauseKind, ExprKind, Prec};

impl Parser<'_> {
    /// `base where p`, from after its `where`, at `at`.
    pub(super) fn where_clause(&mut self, base: Parsed, at: Span) -> Result<Parsed, ParseError> {
        self.deeper(at)?;
        let predicate = self.climb(Prec::Or)?;
        self.shallower();
        let span = base.outer.to(predicate.outer);
        let depths = [base.depth, predicate.depth];
        let kind = ExprKind::Clause(Clause {
            base: Box::new(base.expr),
            kind: ClauseKind::Where(Box::new(predicate.expr)),
        });
        Parsed::node(kind, span, &depths, at)
    }
}
