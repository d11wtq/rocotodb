//! A hand-written recursive-descent parser for a Tutorial D subset.
//!
//! Relational and scalar expressions are parsed with precedence climbing
//! (Pratt parsing). Each grammar rule is one method; the comment above it
//! gives the rule it implements.
//!
//! Relational operator precedence, tightest first:
//!
//! 1. postfix `{ ... }` (projection) and `RENAME { ... }`
//! 2. infix `JOIN`, `UNION`, `INTERSECT`, `MINUS`, `MATCHING`, `NOT MATCHING`
//!    (all left-associative, same precedence)
//! 3. postfix `WHERE p`
//!
//! So `Users JOIN Orders WHERE total > 10 { name }` parses as
//! `((Users JOIN Orders) WHERE total > 10) { name }`.

use tbd_core::ir::*;
use tbd_core::{ScalarType, Span, Value};
use thiserror::Error;

use crate::lexer::{Tok, lex};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

type Result<T> = std::result::Result<T, ParseError>;

/// Words with special meaning; they cannot be used as names.
const KEYWORDS: &[&str] = &[
    "ALL",
    "ANALYZE",
    "AND",
    "AS",
    "BASE",
    "BEGIN",
    "BUT",
    "BY",
    "COMMIT",
    "CONSTRAINT",
    "COUNT",
    "DELETE",
    "END",
    "EXPLAIN",
    "EXTEND",
    "FALSE",
    "INSERT",
    "INTERSECT",
    "IS_EMPTY",
    "JOIN",
    "KEY",
    "MATCHING",
    "MAX",
    "MIN",
    "MINUS",
    "NOT",
    "OPERATOR",
    "OR",
    "POSSREP",
    "REAL",
    "RELATION",
    "RENAME",
    "RETURN",
    "RETURNS",
    "ROLLBACK",
    "SUM",
    "SUMMARIZE",
    "TRANSACTION",
    "TRUE",
    "TUPLE",
    "TYPE",
    "UNION",
    "UPDATE",
    "VAR",
    "WHERE",
];

const BP_WHERE: u8 = 10;
const BP_INFIX: u8 = 20;
const BP_POSTFIX: u8 = 30;

/// The deepest expression the parser accepts, counting both recursion in the
/// parser and the depth of the expression tree it builds. See
/// [`tbd_core::ir::MAX_DEPTH`].
pub const MAX_DEPTH: usize = tbd_core::ir::MAX_DEPTH;

/// Parses a script: zero or more statements separated by `;`.
pub fn parse(src: &str) -> Result<Vec<Statement>> {
    let tokens = lex(src)?;
    let mut p = Parser {
        tokens,
        pos: 0,
        eof: Span::new(src.len(), src.len()),
        nesting: 0,
    };
    let mut out = Vec::new();
    while !p.at_end() {
        if p.eat(&Tok::Semi) {
            continue;
        }
        out.push(p.statement()?);
        if !p.at_end() {
            p.expect(&Tok::Semi)?;
        }
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<(Tok, Span)>,
    pos: usize,
    eof: Span,
    /// Current recursion depth of `rel_expr`/`scalar_expr`.
    nesting: usize,
}

fn too_deep<T>(span: Span) -> Result<T> {
    Err(ParseError {
        message: format!("expression is nested too deeply (the limit is {MAX_DEPTH} levels)"),
        span,
    })
}

/// Depth of a relational expression tree, as written (views are not
/// expanded here). Only called on trees whose subtrees are already known
/// to be within `MAX_DEPTH`, so its own recursion is bounded.
fn rel_depth(e: &RelExpr) -> usize {
    e.shape(&|_| None).depth
}

fn scalar_depth(e: &ScalarExpr) -> usize {
    e.depth()
}

impl Parser {
    // ---- recursion limits ----------------------------------------------

    /// Runs `f` one recursion level deeper, failing past `MAX_DEPTH`.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.nesting >= MAX_DEPTH {
            return too_deep(self.span());
        }
        self.nesting += 1;
        let out = f(self);
        self.nesting -= 1;
        out
    }

    // ---- token helpers -------------------------------------------------

    fn at_end(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos).map(|(t, _)| t)
    }

    fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.tokens.get(self.pos + n).map(|(t, _)| t)
    }

    fn span(&self) -> Span {
        self.tokens
            .get(self.pos)
            .map(|(_, s)| *s)
            .unwrap_or(self.eof)
    }

    fn prev_span(&self) -> Span {
        self.pos
            .checked_sub(1)
            .and_then(|i| self.tokens.get(i))
            .map(|(_, s)| *s)
            .unwrap_or(self.eof)
    }

    fn bump(&mut self) -> Option<Tok> {
        let t = self.tokens.get(self.pos).map(|(t, _)| t.clone());
        self.pos += 1;
        t
    }

    fn error<T>(&self, expected: &str) -> Result<T> {
        let found = match self.peek() {
            Some(t) => t.describe(),
            None => "end of input".to_string(),
        };
        Err(ParseError {
            message: format!("expected {expected}, found {found}"),
            span: self.span(),
        })
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == Some(tok) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, tok: &Tok) -> Result<()> {
        if self.eat(tok) {
            Ok(())
        } else {
            self.error(&tok.describe())
        }
    }

    fn is_kw(&self, kw: &str) -> bool {
        self.is_kw_at(0, kw)
    }

    fn is_kw_at(&self, n: usize, kw: &str) -> bool {
        matches!(self.peek_at(n), Some(Tok::Word(w)) if w == kw)
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_kw(&mut self, kw: &str) -> Result<()> {
        if self.eat_kw(kw) {
            Ok(())
        } else {
            self.error(&format!("`{kw}`"))
        }
    }

    /// An identifier that is not a keyword.
    fn ident(&mut self, what: &str) -> Result<String> {
        match self.peek() {
            Some(Tok::Word(w)) if !KEYWORDS.contains(&w.as_str()) => {
                let w = w.clone();
                self.pos += 1;
                Ok(w)
            }
            _ => self.error(what),
        }
    }

    /// `{ item, item, ... }` with a possibly empty list.
    fn braced_list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        self.expect(&Tok::LBrace)?;
        let mut out = Vec::new();
        if self.eat(&Tok::RBrace) {
            return Ok(out);
        }
        loop {
            out.push(item(self)?);
            if self.eat(&Tok::Comma) {
                continue;
            }
            self.expect(&Tok::RBrace)?;
            return Ok(out);
        }
    }

    // ---- statements ----------------------------------------------------

    fn statement(&mut self) -> Result<Statement> {
        let start = self.span();
        let kind = if self.eat_kw("VAR") {
            self.create_relvar()?
        } else if self.eat_kw("CONSTRAINT") {
            // CONSTRAINT name IS_EMPTY ( rel )
            let name = self.ident("a constraint name")?;
            self.expect_kw("IS_EMPTY")?;
            self.expect(&Tok::LParen)?;
            let expr = self.rel_expr(0)?;
            self.expect(&Tok::RParen)?;
            StatementKind::CreateConstraint {
                name,
                expr: ConstraintExpr::IsEmpty(expr),
            }
        } else if self.eat_kw("OPERATOR") {
            self.create_operator()?
        } else if self.eat_kw("TYPE") {
            self.create_type()?
        } else if self.eat_kw("INSERT") {
            // INSERT name rel
            let relvar = self.ident("a relvar name")?;
            let source = self.rel_expr(0)?;
            StatementKind::Insert { relvar, source }
        } else if self.eat_kw("DELETE") {
            // DELETE name [WHERE scalar]
            let relvar = self.ident("a relvar name")?;
            let predicate = self.opt_where()?;
            StatementKind::Delete { relvar, predicate }
        } else if self.eat_kw("UPDATE") {
            // UPDATE name [WHERE scalar] : { attr := scalar, ... }
            let relvar = self.ident("a relvar name")?;
            let predicate = self.opt_where()?;
            self.expect(&Tok::Colon)?;
            let assignments = self.braced_list(Self::assignment)?;
            StatementKind::Update {
                relvar,
                predicate,
                assignments,
            }
        } else if self.eat_kw("BEGIN") {
            self.expect_kw("TRANSACTION")?;
            StatementKind::Begin
        } else if self.eat_kw("COMMIT") {
            StatementKind::Commit
        } else if self.eat_kw("ROLLBACK") {
            StatementKind::Rollback
        } else if self.eat_kw("EXPLAIN") {
            // EXPLAIN [ANALYZE] rel
            let analyze = self.eat_kw("ANALYZE");
            let expr = self.rel_expr(0)?;
            StatementKind::Explain { analyze, expr }
        } else {
            StatementKind::Query(self.rel_expr(0)?)
        };
        Ok(Statement {
            kind,
            span: start.to(self.prev_span()),
        })
    }

    /// VAR name (REAL | BASE) RELATION { attr type, ... } KEY { attr, ... }
    /// or VAR name VIRTUAL ( expr ), a view. VIRTUAL is not reserved, as
    /// nothing else can follow a relvar's name.
    fn create_relvar(&mut self) -> Result<StatementKind> {
        let name = self.ident("a relvar name")?;
        if self.eat_kw("VIRTUAL") {
            self.expect(&Tok::LParen)?;
            let expr = self.rel_expr(0)?;
            self.expect(&Tok::RParen)?;
            return Ok(StatementKind::CreateView { name, expr });
        }
        if !(self.eat_kw("REAL") || self.eat_kw("BASE")) {
            return self.error("`REAL` or `VIRTUAL`");
        }
        self.expect_kw("RELATION")?;
        let heading = self.braced_list(|p| {
            let attr = p.ident("an attribute name")?;
            let ty = p.type_name()?;
            Ok((attr, ty))
        })?;
        self.expect_kw("KEY")?;
        let key = self.braced_list(|p| p.ident("an attribute name"))?;
        Ok(StatementKind::CreateRelvar { name, heading, key })
    }

    /// OPERATOR name ( param type, ... ) RETURNS type ;
    ///   RETURN scalar ;
    /// END OPERATOR
    ///
    /// or, with a body in WebAssembly (after Rel's form for foreign
    /// operators; WASM and FOREIGN are not reserved, as nothing else can
    /// follow the result type):
    ///
    /// OPERATOR name ( param type, ... ) RETURNS type
    ///   WASM FOREIGN "module"
    /// END OPERATOR
    fn create_operator(&mut self) -> Result<StatementKind> {
        let name = self.ident("an operator name")?;
        self.expect(&Tok::LParen)?;
        let mut params = Vec::new();
        if !self.eat(&Tok::RParen) {
            loop {
                let param = self.ident("a parameter name")?;
                params.push((param, self.type_name()?));
                if self.eat(&Tok::RParen) {
                    break;
                }
                self.expect(&Tok::Comma)?;
            }
        }
        self.expect_kw("RETURNS")?;
        let returns = self.type_name()?;
        let body = if self.eat_kw("WASM") {
            self.expect_kw("FOREIGN")?;
            match self.peek() {
                Some(Tok::Str(s)) => {
                    let s = s.clone();
                    self.pos += 1;
                    OperatorBody::Wasm(s)
                }
                _ => return self.error("a WASM module, as a string"),
            }
        } else {
            self.expect(&Tok::Semi)?;
            // PoC shortcut: the body is a single RETURN. Tutorial D allows
            // a sequence of statements, with variables, IF and loops.
            self.expect_kw("RETURN")?;
            let body = self.scalar_expr(0)?;
            self.expect(&Tok::Semi)?;
            OperatorBody::Expr(body)
        };
        self.expect_kw("END")?;
        self.expect_kw("OPERATOR")?;
        Ok(StatementKind::CreateOperator(OperatorDecl {
            name,
            params,
            returns,
            body,
        }))
    }

    /// A built-in type, or the name of a user-defined one.
    /// `TYPE name POSSREP { component type, ... [CONSTRAINT expr] }`, after
    /// `TYPE`.
    fn create_type(&mut self) -> Result<StatementKind> {
        let name = self.ident("a type name")?;
        self.expect_kw("POSSREP")?;
        self.expect(&Tok::LBrace)?;
        let mut components = Vec::new();
        let mut constraint = None;
        loop {
            let c = self.ident("a component name")?;
            components.push((c, self.type_name()?));
            if self.eat(&Tok::Comma) {
                continue;
            }
            if self.eat_kw("CONSTRAINT") {
                constraint = Some(self.scalar_expr(0)?);
            }
            self.expect(&Tok::RBrace)?;
            break;
        }
        Ok(StatementKind::CreateType {
            name,
            components,
            constraint,
        })
    }

    fn type_name(&mut self) -> Result<TypeName> {
        let builtin = match self.peek() {
            Some(Tok::Word(w)) => match w.as_str() {
                "INTEGER" | "INT" => Some(ScalarType::Integer),
                "CHAR" | "CHARACTER" => Some(ScalarType::Char),
                "BOOLEAN" | "BOOL" => Some(ScalarType::Boolean),
                _ => None,
            },
            _ => None,
        };
        match builtin {
            Some(t) => {
                self.pos += 1;
                Ok(TypeName::Builtin(t))
            }
            None => Ok(TypeName::Named(self.ident("a type")?)),
        }
    }

    fn opt_where(&mut self) -> Result<Option<ScalarExpr>> {
        if self.eat_kw("WHERE") {
            Ok(Some(self.scalar_expr(0)?))
        } else {
            Ok(None)
        }
    }

    /// attr := scalar
    fn assignment(&mut self) -> Result<(String, ScalarExpr)> {
        let name = self.ident("an attribute name")?;
        self.expect(&Tok::Assign)?;
        Ok((name, self.scalar_expr(0)?))
    }

    // ---- relational expressions ---------------------------------------

    fn rel_expr(&mut self, min_bp: u8) -> Result<RelExpr> {
        self.nested(|p| p.rel_expr_bp(min_bp))
    }

    fn rel_expr_bp(&mut self, min_bp: u8) -> Result<RelExpr> {
        let mut lhs = self.rel_primary()?;
        // Primaries such as EXTEND wrap a nested expression in a new node.
        if rel_depth(&lhs) > MAX_DEPTH {
            return too_deep(lhs.span);
        }
        loop {
            let start = lhs.span;
            let kind = if self.peek() == Some(&Tok::LBrace) {
                if BP_POSTFIX < min_bp {
                    break;
                }
                // rel { [ALL BUT] attr, ... }
                self.bump();
                let all_but = if self.eat_kw("ALL") {
                    self.expect_kw("BUT")?;
                    true
                } else {
                    false
                };
                let mut attrs = Vec::new();
                if !self.eat(&Tok::RBrace) {
                    loop {
                        attrs.push(self.ident("an attribute name")?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(&Tok::RBrace)?;
                }
                RelExprKind::Project {
                    input: Box::new(lhs),
                    attrs,
                    all_but,
                }
            } else if self.is_kw("RENAME") {
                if BP_POSTFIX < min_bp {
                    break;
                }
                // rel RENAME { a AS b, ... }
                self.bump();
                let pairs = self.braced_list(|p| {
                    let from = p.ident("an attribute name")?;
                    p.expect_kw("AS")?;
                    let to = p.ident("an attribute name")?;
                    Ok((from, to))
                })?;
                RelExprKind::Rename(Box::new(lhs), pairs)
            } else if let Some(op) = self.dyadic_op() {
                if BP_INFIX < min_bp {
                    break;
                }
                self.bump();
                if op == DyadicOp::NotMatching {
                    self.bump();
                }
                let rhs = self.rel_expr(BP_INFIX + 1)?;
                RelExprKind::Dyadic(op, Box::new(lhs), Box::new(rhs))
            } else if self.is_kw("WHERE") {
                if BP_WHERE < min_bp {
                    break;
                }
                self.bump();
                let pred = self.scalar_expr(0)?;
                RelExprKind::Restrict(Box::new(lhs), pred)
            } else {
                break;
            };
            lhs = RelExpr {
                kind,
                span: start.to(self.prev_span()),
            };
            // Chains like `a JOIN b JOIN c ...` deepen the tree without
            // recursing in the parser, so check the tree itself as well.
            if rel_depth(&lhs) > MAX_DEPTH {
                return too_deep(lhs.span);
            }
        }
        Ok(lhs)
    }

    fn dyadic_op(&self) -> Option<DyadicOp> {
        let Some(Tok::Word(w)) = self.peek() else {
            return None;
        };
        Some(match w.as_str() {
            "JOIN" => DyadicOp::Join,
            "UNION" => DyadicOp::Union,
            "INTERSECT" => DyadicOp::Intersect,
            "MINUS" => DyadicOp::Minus,
            "MATCHING" => DyadicOp::Matching,
            "NOT" if self.is_kw_at(1, "MATCHING") => DyadicOp::NotMatching,
            _ => return None,
        })
    }

    fn rel_primary(&mut self) -> Result<RelExpr> {
        let start = self.span();
        let kind = if self.eat(&Tok::LParen) {
            let inner = self.rel_expr(0)?;
            self.expect(&Tok::RParen)?;
            return Ok(RelExpr {
                kind: inner.kind,
                span: start.to(self.prev_span()),
            });
        } else if self.eat_kw("RELATION") {
            // RELATION { TUPLE { attr value, ... }, ... }
            RelExprKind::Literal(self.braced_list(Self::tuple_literal)?)
        } else if self.eat_kw("EXTEND") {
            // EXTEND rel : { attr := scalar, ... }
            let input = self.rel_expr(0)?;
            self.expect(&Tok::Colon)?;
            let adds = self.braced_list(Self::assignment)?;
            RelExprKind::Extend(Box::new(input), adds)
        } else if self.eat_kw("SUMMARIZE") {
            // SUMMARIZE rel BY { attr, ... } : { attr := agg, ... }
            let input = self.rel_expr(0)?;
            self.expect_kw("BY")?;
            let by = self.braced_list(|p| p.ident("an attribute name"))?;
            self.expect(&Tok::Colon)?;
            let aggs = self.braced_list(|p| {
                let name = p.ident("an attribute name")?;
                p.expect(&Tok::Assign)?;
                Ok((name, p.aggregate()?))
            })?;
            RelExprKind::Summarize {
                input: Box::new(input),
                by,
                aggs,
            }
        } else {
            RelExprKind::Relvar(self.ident("a relation expression")?)
        };
        Ok(RelExpr {
            kind,
            span: start.to(self.prev_span()),
        })
    }

    /// TUPLE { attr expr, ... }
    fn tuple_literal(&mut self) -> Result<Vec<(String, ScalarExpr)>> {
        self.expect_kw("TUPLE")?;
        self.braced_list(|p| {
            let attr = p.ident("an attribute name")?;
            let e = p.scalar_expr(0)?;
            Ok((attr, e))
        })
    }

    fn literal(&mut self) -> Result<Value> {
        let too_large = |span| {
            Err(ParseError {
                message: "integer literal is too large".into(),
                span,
            })
        };
        let v = match self.peek() {
            Some(Tok::Int(i)) => match i64::try_from(*i) {
                Ok(i) => Value::Integer(i),
                Err(_) => return too_large(self.span()),
            },
            // The lexer keeps the magnitude unsigned, so that the sign can
            // be applied here and `i64::MIN` is representable.
            Some(Tok::Minus) if matches!(self.peek_at(1), Some(Tok::Int(_))) => {
                let start = self.span();
                self.bump();
                let Some(Tok::Int(i)) = self.peek() else {
                    unreachable!()
                };
                match 0i64.checked_sub_unsigned(*i) {
                    Some(v) => Value::Integer(v),
                    None => return too_large(start.to(self.span())),
                }
            }
            Some(Tok::Str(s)) => Value::Char(s.clone()),
            Some(Tok::Word(w)) if w == "TRUE" => Value::Boolean(true),
            Some(Tok::Word(w)) if w == "FALSE" => Value::Boolean(false),
            _ => return self.error("a literal value"),
        };
        self.bump();
        Ok(v)
    }

    /// COUNT() | SUM(attr) | MIN(attr) | MAX(attr)
    fn aggregate(&mut self) -> Result<Aggregate> {
        let start = self.span();
        let func = match self.peek() {
            Some(Tok::Word(w)) => match w.as_str() {
                "COUNT" => AggFunc::Count,
                "SUM" => AggFunc::Sum,
                "MIN" => AggFunc::Min,
                "MAX" => AggFunc::Max,
                _ => return self.error("an aggregate (COUNT, SUM, MIN or MAX)"),
            },
            _ => return self.error("an aggregate (COUNT, SUM, MIN or MAX)"),
        };
        self.bump();
        self.expect(&Tok::LParen)?;
        let arg = if self.peek() == Some(&Tok::RParen) {
            None
        } else {
            Some(self.ident("an attribute name")?)
        };
        self.expect(&Tok::RParen)?;
        Ok(Aggregate {
            func,
            arg,
            span: start.to(self.prev_span()),
        })
    }

    // ---- scalar expressions -------------------------------------------

    fn scalar_expr(&mut self, min_bp: u8) -> Result<ScalarExpr> {
        self.nested(|p| p.scalar_expr_bp(min_bp))
    }

    fn scalar_expr_bp(&mut self, min_bp: u8) -> Result<ScalarExpr> {
        let start = self.span();
        let mut lhs =
            if self.peek() == Some(&Tok::Minus) && matches!(self.peek_at(1), Some(Tok::Int(_))) {
                // A negative literal, folded here so `i64::MIN` can be written.
                let v = self.literal()?;
                ScalarExpr {
                    kind: ScalarExprKind::Literal(v),
                    span: start.to(self.prev_span()),
                }
            } else if self.eat_kw("NOT") {
                let inner = self.scalar_expr(3)?;
                ScalarExpr {
                    kind: ScalarExprKind::Not(Box::new(inner)),
                    span: start.to(self.prev_span()),
                }
            } else if self.eat(&Tok::Minus) {
                let inner = self.scalar_expr(7)?;
                ScalarExpr {
                    kind: ScalarExprKind::Neg(Box::new(inner)),
                    span: start.to(self.prev_span()),
                }
            } else {
                self.scalar_primary()?
            };
        // Prefix operators also add a tree level on top of their operand.
        if scalar_depth(&lhs) > MAX_DEPTH {
            return too_deep(lhs.span);
        }
        while let Some((op, l_bp, r_bp)) = self.binop() {
            if l_bp < min_bp {
                break;
            }
            self.bump();
            let rhs = self.scalar_expr(r_bp)?;
            let span = lhs.span.to(rhs.span);
            lhs = ScalarExpr {
                kind: ScalarExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
                span,
            };
            if scalar_depth(&lhs) > MAX_DEPTH {
                return too_deep(lhs.span);
            }
        }
        Ok(lhs)
    }

    /// The operator at the cursor, with its left and right binding power.
    fn binop(&self) -> Option<(BinOp, u8, u8)> {
        Some(match self.peek()? {
            Tok::Word(w) if w == "OR" => (BinOp::Or, 1, 2),
            Tok::Word(w) if w == "AND" => (BinOp::And, 2, 3),
            // `a < b < c` parses as `(a < b) < c`, which the type checker
            // then rejects (BOOLEAN compared with INTEGER).
            Tok::Eq => (BinOp::Eq, 4, 5),
            Tok::Ne => (BinOp::Ne, 4, 5),
            Tok::Lt => (BinOp::Lt, 4, 5),
            Tok::Le => (BinOp::Le, 4, 5),
            Tok::Gt => (BinOp::Gt, 4, 5),
            Tok::Ge => (BinOp::Ge, 4, 5),
            Tok::Plus => (BinOp::Add, 5, 6),
            Tok::Minus => (BinOp::Sub, 5, 6),
            Tok::Concat => (BinOp::Concat, 5, 6),
            Tok::Star => (BinOp::Mul, 6, 7),
            Tok::Slash => (BinOp::Div, 6, 7),
            _ => return None,
        })
    }

    fn scalar_primary(&mut self) -> Result<ScalarExpr> {
        let start = self.span();
        let kind = match self.peek() {
            Some(Tok::LParen) => {
                self.bump();
                let inner = self.scalar_expr(0)?;
                self.expect(&Tok::RParen)?;
                return Ok(ScalarExpr {
                    kind: inner.kind,
                    span: start.to(self.prev_span()),
                });
            }
            Some(Tok::Int(_) | Tok::Str(_)) => ScalarExprKind::Literal(self.literal()?),
            Some(Tok::Word(w)) if w == "TRUE" || w == "FALSE" => {
                ScalarExprKind::Literal(self.literal()?)
            }
            // Aggregates are keywords, but `COUNT(...)` here is still a
            // call, so the type checker can say where aggregates belong.
            Some(Tok::Word(w))
                if matches!(w.as_str(), "COUNT" | "SUM" | "MIN" | "MAX")
                    && self.peek_at(1) == Some(&Tok::LParen) =>
            {
                let name = w.clone();
                self.bump();
                self.bump();
                ScalarExprKind::Call(name, self.call_args()?)
            }
            _ => {
                let name = self.ident("a scalar expression")?;
                if self.eat(&Tok::LParen) {
                    ScalarExprKind::Call(name, self.call_args()?)
                } else {
                    ScalarExprKind::Attr(name)
                }
            }
        };
        Ok(ScalarExpr {
            kind,
            span: start.to(self.prev_span()),
        })
    }

    /// `arg, ... )`, after the opening parenthesis of an operator call.
    fn call_args(&mut self) -> Result<Vec<ScalarExpr>> {
        let mut args = Vec::new();
        if self.eat(&Tok::RParen) {
            return Ok(args);
        }
        loop {
            args.push(self.scalar_expr(0)?);
            if self.eat(&Tok::RParen) {
                return Ok(args);
            }
            self.expect(&Tok::Comma)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(src: &str) -> StatementKind {
        let mut stmts = parse(src).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert_eq!(stmts.len(), 1);
        stmts.remove(0).kind
    }

    fn query(src: &str) -> RelExprKind {
        match one(src) {
            StatementKind::Query(e) => e.kind,
            other => panic!("not a query: {other:?}"),
        }
    }

    #[test]
    fn var_declaration() {
        let k = one("VAR Users REAL RELATION { user_id INTEGER, name CHAR } KEY { user_id };");
        assert_eq!(
            k,
            StatementKind::CreateRelvar {
                name: "Users".into(),
                heading: vec![
                    ("user_id".into(), TypeName::Builtin(ScalarType::Integer)),
                    ("name".into(), TypeName::Builtin(ScalarType::Char))
                ],
                key: vec!["user_id".into()],
            }
        );
    }

    #[test]
    fn precedence_where_binds_loosest() {
        // ((Users JOIN Orders) WHERE total > 10) { name }
        let RelExprKind::Project { input, attrs, .. } =
            query("Users JOIN Orders WHERE total > 10 { name }")
        else {
            panic!()
        };
        assert_eq!(attrs, ["name"]);
        let RelExprKind::Restrict(input, _) = input.kind else {
            panic!()
        };
        assert!(matches!(
            input.kind,
            RelExprKind::Dyadic(DyadicOp::Join, _, _)
        ));
    }

    #[test]
    fn projection_binds_tighter_than_join() {
        let RelExprKind::Dyadic(DyadicOp::Join, l, r) = query("Users { user_id } JOIN Orders")
        else {
            panic!()
        };
        assert!(matches!(l.kind, RelExprKind::Project { .. }));
        assert!(matches!(r.kind, RelExprKind::Relvar(_)));
    }

    #[test]
    fn not_matching() {
        assert!(matches!(
            query("Users NOT MATCHING Orders"),
            RelExprKind::Dyadic(DyadicOp::NotMatching, _, _)
        ));
    }

    #[test]
    fn scalar_precedence() {
        let RelExprKind::Restrict(_, p) = query("R WHERE a = 1 OR b = 2 AND NOT c") else {
            panic!()
        };
        let ScalarExprKind::Binary(BinOp::Or, _, r) = p.kind else {
            panic!()
        };
        assert!(matches!(r.kind, ScalarExprKind::Binary(BinOp::And, _, _)));
    }

    #[test]
    fn operator_calls_and_concatenation() {
        let RelExprKind::Restrict(_, p) = query("R WHERE LENGTH(a || \"x\") > ABS(-1)") else {
            panic!()
        };
        let ScalarExprKind::Binary(BinOp::Gt, l, r) = p.kind else {
            panic!()
        };
        let ScalarExprKind::Call(name, args) = l.kind else {
            panic!()
        };
        assert_eq!(name, "LENGTH");
        assert!(matches!(
            args[..],
            [ScalarExpr {
                kind: ScalarExprKind::Binary(BinOp::Concat, ..),
                ..
            }]
        ));
        assert!(matches!(r.kind, ScalarExprKind::Call(_, ref a) if a.len() == 1));
        assert!(matches!(
            query("R WHERE F() = G(a, b, c)"),
            RelExprKind::Restrict(..)
        ));
    }

    #[test]
    fn operator_definition() {
        let StatementKind::CreateOperator(def) = one(
            "OPERATOR FULL_NAME (F CHAR, L CHAR) RETURNS CHAR; RETURN F || \" \" || L; END OPERATOR;",
        ) else {
            panic!()
        };
        assert_eq!(def.name, "FULL_NAME");
        assert_eq!(
            def.params,
            [
                ("F".into(), TypeName::Builtin(ScalarType::Char)),
                ("L".into(), TypeName::Builtin(ScalarType::Char))
            ]
        );
        assert_eq!(def.returns, TypeName::Builtin(ScalarType::Char));
        let OperatorBody::Expr(body) = def.body else {
            panic!()
        };
        assert!(matches!(
            body.kind,
            ScalarExprKind::Binary(BinOp::Concat, ..)
        ));
        // No parameters; and the statement's own `;`s don't end it early.
        let stmts =
            parse("OPERATOR ANSWER () RETURNS INTEGER; RETURN 42; END OPERATOR; R").unwrap();
        assert_eq!(stmts.len(), 2);
    }

    #[test]
    fn explain() {
        let StatementKind::Explain { analyze, expr } = one("EXPLAIN Users WHERE id > 1;") else {
            panic!("not an explain");
        };
        assert!(!analyze);
        assert!(matches!(expr.kind, RelExprKind::Restrict(..)));
        assert!(matches!(
            one("EXPLAIN ANALYZE Users;"),
            StatementKind::Explain { analyze: true, .. }
        ));
        assert!(parse("EXPLAIN;").is_err());
    }

    #[test]
    fn view_definition() {
        let StatementKind::CreateView { name, expr } =
            one("VAR Big VIRTUAL (Orders WHERE total > 1000);")
        else {
            panic!()
        };
        assert_eq!(name, "Big");
        assert!(matches!(expr.kind, RelExprKind::Restrict(..)));
        // VIRTUAL is not reserved.
        assert!(parse("VAR VIRTUAL REAL RELATION { a INTEGER } KEY { a };").is_ok());
        let e = parse("VAR V RELATION { a INTEGER } KEY { a };").unwrap_err();
        assert!(e.message.contains("`REAL` or `VIRTUAL`"), "{}", e.message);
    }

    #[test]
    fn wasm_operator_definition() {
        let src = r#"OPERATOR STEPS (N INTEGER) RETURNS INTEGER
            WASM FOREIGN "(module (memory (export \"memory\") 1))"
        END OPERATOR;"#;
        let StatementKind::CreateOperator(def) = one(src) else {
            panic!()
        };
        assert_eq!(def.returns, TypeName::Builtin(ScalarType::Integer));
        assert_eq!(
            def.body,
            OperatorBody::Wasm(r#"(module (memory (export "memory") 1))"#.into())
        );
        // WASM and FOREIGN are not reserved.
        assert!(parse("VAR WASM REAL RELATION { FOREIGN INTEGER } KEY { FOREIGN };").is_ok());
        let e = parse("OPERATOR F () RETURNS INTEGER WASM FOREIGN 1 END OPERATOR;").unwrap_err();
        assert!(
            e.message.contains("a WASM module, as a string"),
            "{}",
            e.message
        );
    }

    #[test]
    fn type_definition() {
        assert_eq!(
            one("TYPE POINT POSSREP { X INTEGER, LABEL NAME };"),
            StatementKind::CreateType {
                name: "POINT".into(),
                components: vec![
                    ("X".into(), TypeName::Builtin(ScalarType::Integer)),
                    ("LABEL".into(), TypeName::Named("NAME".into())),
                ],
                constraint: None,
            }
        );
        let StatementKind::CreateType { constraint, .. } =
            one("TYPE NAT POSSREP { N INTEGER CONSTRAINT N >= 0 };")
        else {
            panic!("not a type");
        };
        assert!(matches!(
            constraint.map(|c| c.kind),
            Some(ScalarExprKind::Binary(BinOp::Ge, ..))
        ));
        let e = parse("TYPE POINT { X INTEGER };").unwrap_err();
        assert!(e.message.contains("POSSREP"), "{}", e.message);
    }

    #[test]
    fn summarize_and_update() {
        assert!(matches!(
            query("SUMMARIZE Orders BY { user_id } : { n := COUNT(), s := SUM(total) }"),
            RelExprKind::Summarize { .. }
        ));
        assert!(matches!(
            one("UPDATE Orders WHERE order_id = 1 : { total := total + 1 }"),
            StatementKind::Update { .. }
        ));
    }

    #[test]
    fn errors_point_at_the_problem() {
        let src = "Users JOIN WHERE x";
        let e = parse(src).unwrap_err();
        assert_eq!(e.message, "expected a relation expression, found `WHERE`");
        assert_eq!(&src[e.span.start..e.span.end], "WHERE");
    }

    #[test]
    fn deep_nesting_is_rejected_without_overflowing_the_stack() {
        let n = 100_000;
        let cases = [
            format!("{}R{}", "(".repeat(n), ")".repeat(n)),
            format!("R{}", " JOIN R".repeat(n)),
            format!("R WHERE {}a", "NOT ".repeat(n)),
            format!("R WHERE {}a{}", "(".repeat(n), ")".repeat(n)),
            format!("R WHERE a{}", " + 1".repeat(n)),
            format!("R WHERE {}1", "- ".repeat(n)),
            format!("R WHERE {}a{}", "F(".repeat(n), ")".repeat(n)),
        ];
        for src in cases {
            let e = parse(&src).unwrap_err();
            assert!(e.message.contains("nested too deeply"), "{}", e.message);
        }
        // Reasonable depth is fine.
        parse(&format!("R{}", " JOIN R".repeat(MAX_DEPTH - 1))).unwrap();
    }

    #[test]
    fn prefix_operators_count_towards_tree_depth() {
        // Neither part is too deep alone, but together the tree is.
        let half = MAX_DEPTH / 2 + 8;
        let src = format!("R WHERE {}(a{})", "NOT ".repeat(half), " + 1".repeat(half));
        let e = parse(&src).unwrap_err();
        assert!(e.message.contains("nested too deeply"), "{}", e.message);
    }

    #[test]
    fn integer_literal_range() {
        let min = "RELATION { TUPLE { n -9223372036854775808 } }";
        let RelExprKind::Literal(rows) = query(min) else {
            panic!()
        };
        assert_eq!(
            rows[0][0].1.kind,
            ScalarExprKind::Literal(Value::Integer(i64::MIN))
        );
        let RelExprKind::Restrict(_, p) = query("R WHERE n = -9223372036854775808") else {
            panic!()
        };
        let ScalarExprKind::Binary(_, _, r) = p.kind else {
            panic!()
        };
        assert_eq!(r.kind, ScalarExprKind::Literal(Value::Integer(i64::MIN)));
        for bad in [
            "RELATION { TUPLE { n 9223372036854775808 } }",
            "RELATION { TUPLE { n -9223372036854775809 } }",
            "R WHERE n = 9223372036854775808",
        ] {
            assert_eq!(
                parse(bad).unwrap_err().message,
                "integer literal is too large"
            );
        }
    }

    #[test]
    fn multiple_statements_and_comments() {
        let s = parse("// hello\nBEGIN TRANSACTION; COMMIT;\nROLLBACK").unwrap();
        assert_eq!(s.len(), 3);
    }
}
