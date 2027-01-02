// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The clauses (§6.3, level 12), taken by the chain of
//! [`super::expr`] when it climbs from their level.
//!
//! ```text
//!   where = expr "where" expr, the predicate with no clause in it
//!   order = expr "order" "by" "{" [key {"," key} [","]] "}"
//!           ["offset" expr] ["limit" expr], each count with no clause
//!   key   = name ["asc" | "desc"]
//!   group = expr "group" name "by" "{" [name {"," name} [","]] "}"
//!   ungroup = expr "ungroup" name
//!   rename = expr "rename" "{" [arrow {"," arrow} [","]] "}"
//!   traverse = expr "traverse" "{" arrow "}"
//!   arrow = name "->" name
//! ```
//!
//! The words but `where` are contextual (§2): a name, such as a sort key,
//! can be any of them, so `order by { desc desc }` sorts `desc` the other
//! way. A quoted name is never the word, as its text has its backticks.
//! The braces after `by` are the clause's own, so they open no body in a
//! head (§6.1).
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
use crate::ast::{Arrow, Clause, ClauseKind, ExprKind, Group, Order, Prec, SortKey};
use crate::lexer::Punct;

use super::error::Expected;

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

    /// `base order by { … } offset m limit n`, from after its `order`, at
    /// `at`.
    pub(super) fn order_clause(&mut self, base: Parsed, at: Span) -> Result<Parsed, ParseError> {
        self.by()?;
        self.expect(Punct::LBrace)?;
        self.deeper(at)?;
        let (keys, _, close) = self.list(Punct::RBrace, |p| Ok((p.sort_key()?, 0)))?;
        let offset = self.count("offset")?;
        let limit = self.count("limit")?;
        self.shallower();
        let end = limit
            .as_ref()
            .or(offset.as_ref())
            .map_or(close, |c| c.outer);
        let span = base.outer.to(end);
        let depths = [
            base.depth,
            offset.as_ref().map_or(0, |c| c.depth),
            limit.as_ref().map_or(0, |c| c.depth),
        ];
        let kind = ExprKind::Clause(Clause {
            base: Box::new(base.expr),
            kind: ClauseKind::Order(Order {
                keys,
                offset: offset.map(|c| Box::new(c.expr)),
                limit: limit.map(|c| Box::new(c.expr)),
            }),
        });
        Parsed::node(kind, span, &depths, at)
    }

    /// `base group x by { … }`, from after its `group`, at `at`.
    pub(super) fn group_clause(&mut self, base: Parsed, at: Span) -> Result<Parsed, ParseError> {
        let name = self.ident()?;
        self.by()?;
        self.expect(Punct::LBrace)?;
        let (keys, _, close) = self.list(Punct::RBrace, |p| Ok((p.ident()?, 0)))?;
        clause(base, ClauseKind::Group(Group { name, keys }), close, at)
    }

    /// `base ungroup x`, from after its `ungroup`, at `at`.
    pub(super) fn ungroup_clause(&mut self, base: Parsed, at: Span) -> Result<Parsed, ParseError> {
        let name = self.ident()?;
        let end = name.span;
        clause(base, ClauseKind::Ungroup(name), end, at)
    }

    /// `base rename { old -> new }`, from after its `rename`, at `at`.
    pub(super) fn rename_clause(&mut self, base: Parsed, at: Span) -> Result<Parsed, ParseError> {
        self.expect(Punct::LBrace)?;
        let (arrows, _, close) = self.list(Punct::RBrace, |p| Ok((p.arrow()?, 0)))?;
        clause(base, ClauseKind::Rename(arrows), close, at)
    }

    /// `base traverse { a -> b }`, from after its `traverse`, at `at`.
    pub(super) fn traverse_clause(&mut self, base: Parsed, at: Span) -> Result<Parsed, ParseError> {
        self.expect(Punct::LBrace)?;
        let arrow = self.arrow()?;
        let close = self.expect(Punct::RBrace)?.span;
        clause(base, ClauseKind::Traverse(arrow), close, at)
    }

    /// `from -> to`.
    fn arrow(&mut self) -> Result<Arrow, ParseError> {
        let from = self.ident()?;
        self.expect(Punct::Arrow)?;
        let to = self.ident()?;
        Ok(Arrow { from, to })
    }

    /// The word `by`, which must be next.
    fn by(&mut self) -> Result<(), ParseError> {
        match self.peek(0)? {
            Some(word) if self.is_word(word, "by") => {
                self.bump();
                Ok(())
            }
            _ => Err(self.unexpected(Expected::By)?),
        }
    }

    /// A sort key: a name, then perhaps `asc` or `desc`.
    fn sort_key(&mut self) -> Result<SortKey, ParseError> {
        let name = self.ident()?;
        let descending = match self.peek(0)? {
            Some(w) if self.is_word(w, "desc") => {
                self.bump();
                true
            }
            Some(w) if self.is_word(w, "asc") => {
                self.bump();
                false
            }
            _ => false,
        };
        Ok(SortKey { name, descending })
    }

    /// `word n`, if `word` is next: an `offset` or a `limit`, whose count
    /// takes no clause.
    fn count(&mut self, word: &str) -> Result<Option<Parsed>, ParseError> {
        match self.peek(0)? {
            Some(w) if self.is_word(w, word) => {
                self.bump();
                Ok(Some(self.climb(Prec::Or)?))
            }
            _ => Ok(None),
        }
    }
}

/// A clause with no operands of its own, whose text ends at `end`.
fn clause(base: Parsed, kind: ClauseKind, end: Span, at: Span) -> Result<Parsed, ParseError> {
    let span = base.outer.to(end);
    let clause = Clause {
        base: Box::new(base.expr),
        kind,
    };
    Parsed::node(ExprKind::Clause(clause), span, &[base.depth], at)
}
