//! Zantei State Script (ZSS) front-end.
//!
//! Mirrors `stateCompileZSS` and its helpers in `src/compiler.go`. ZSS is a
//! text format: `[StateDef N; key: value;]` headers, `#` comments, `if` /
//! `else if` / `else` blocks, `ctrl{param: value;}` controllers, `let`
//! locals, `$local` references, `sysVar(n) := ...` assignments and
//! `[Function Name(args) rets]` + `call` (inlined, since Go forbids
//! recursion).
//!
//! Compilation lowers to the existing [`CnsFile`] IR so that ZSS and CNS
//! states share one state table and one VM in `ikemen-sim`.

use std::collections::{BTreeMap, HashMap};

use ikemen_def::IniSection;
use thiserror::Error;

use crate::cns::{normalize_expr, CnsFile, Controller, StateDef, StateEntry, Trigger};
use crate::expr::{parse_expression, BinOp, Expr, RedirectKind, UnaryOp};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ZssError {
    #[error("ZSS line {line}: {message}")]
    Syntax { line: usize, message: String },
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Id(String),
    Str(String),
    Op(String),
}

impl Tok {
    fn text(&self) -> String {
        match self {
            Tok::Id(s) | Tok::Op(s) => s.clone(),
            Tok::Str(s) => format!("\"{s}\""),
        }
    }
    fn as_op(&self) -> Option<&str> {
        match self {
            Tok::Op(s) => Some(s.as_str()),
            _ => None,
        }
    }
    fn is_ident(&self, word: &str) -> bool {
        matches!(self, Tok::Id(s) if s.eq_ignore_ascii_case(word))
    }
}

fn lex(input: &str) -> Result<Vec<(Tok, usize)>, ZssError> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '"' {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(ZssError::Syntax {
                    line,
                    message: "unterminated string".to_string(),
                });
            }
            i += 1;
            out.push((Tok::Str(s), line));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < chars.len() && chars[i] == '.' {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            out.push((Tok::Id(chars[start..i].iter().collect()), line));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '.'
                    || chars[i] == '$')
            {
                i += 1;
            }
            out.push((Tok::Id(chars[start..i].iter().collect()), line));
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        if matches!(
            two.as_str(),
            ":=" | "==" | "!=" | "<=" | ">=" | "&&" | "||" | "**"
        ) {
            out.push((Tok::Op(two), line));
            i += 2;
            continue;
        }
        if "[]{}();:,=<>+-*/%!~&|^$".contains(c) {
            out.push((Tok::Op(c.to_string()), line));
            i += 1;
            continue;
        }
        return Err(ZssError::Syntax {
            line,
            message: format!("unexpected character: {c}"),
        });
    }
    Ok(out)
}

fn join_tokens(toks: &[(Tok, usize)]) -> String {
    toks.iter()
        .map(|(t, _)| t.text())
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone)]
enum Item {
    State {
        number: i32,
        params: IniSection,
        stmts: Vec<Stmt>,
        line: usize,
    },
    Function(ZssFunction),
}

#[derive(Debug, Clone)]
pub struct ZssFunction {
    pub name: String,
    pub args: Vec<String>,
    pub rets: Vec<String>,
    pub stmts: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    If {
        branches: Vec<(String, Vec<Stmt>)>,
        else_body: Vec<Stmt>,
        persistent: Option<i32>,
        ignore_hit_pause: Option<bool>,
    },
    Ctrl {
        name: String,
        params: Vec<(String, String)>,
        persistent: Option<i32>,
        ignore_hit_pause: Option<bool>,
        line: usize,
    },
    Assign {
        lhs: String,
        rhs: String,
        line: usize,
    },
    Let {
        name: String,
        rhs: String,
        line: usize,
    },
    Call {
        name: String,
        args: Vec<String>,
        line: usize,
    },
}

struct Parser<'a> {
    toks: &'a [(Tok, usize)],
    pos: usize,
    warnings: Vec<String>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.pos).map(|(t, _)| t)
    }
    fn peek_at(&self, offset: usize) -> Option<&'a Tok> {
        self.toks.get(self.pos + offset).map(|(t, _)| t)
    }
    fn line(&self) -> usize {
        self.toks.get(self.pos).map(|(_, l)| *l).unwrap_or(1)
    }
    fn next(&mut self) -> Option<&'a Tok> {
        let t = self.peek();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }
    fn eat_op(&mut self, op: &str) -> bool {
        if self.peek().and_then(Tok::as_op) == Some(op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_op(&mut self, op: &str) -> Result<(), ZssError> {
        if self.eat_op(op) {
            Ok(())
        } else {
            Err(ZssError::Syntax {
                line: self.line(),
                message: format!("expected '{op}', found {:?}", self.peek()),
            })
        }
    }
    /// Collects tokens until `stop` at parenthesis depth 0.
    fn take_until(&mut self, stops: &[&str]) -> Vec<(Tok, usize)> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        while let Some((tok, line)) = self.toks.get(self.pos) {
            if depth == 0 && stops.iter().any(|stop| tok.as_op() == Some(stop)) {
                break;
            }
            match tok.as_op() {
                Some("(") => depth += 1,
                Some(")") => depth -= 1,
                _ => {}
            }
            out.push((tok.clone(), *line));
            self.pos += 1;
        }
        out
    }
    fn warn(&mut self, message: impl Into<String>) {
        self.warnings
            .push(format!("ZSS line {}: {}", self.line(), message.into()));
    }

    fn parse_items(&mut self, constants: &BTreeMap<String, f32>) -> Result<Vec<Item>, ZssError> {
        let mut out = Vec::new();
        while self.pos < self.toks.len() {
            if !self.eat_op("[") {
                return Err(ZssError::Syntax {
                    line: self.line(),
                    message: "expected '[' for StateDef or Function header".to_string(),
                });
            }
            let line = self.line();
            let header = self.take_until(&["]"]);
            self.expect_op("]")?;
            if header.is_empty() {
                return Err(ZssError::Syntax {
                    line,
                    message: "empty header".to_string(),
                });
            }
            let kind = header[0].0.text().to_ascii_lowercase();
            let item = match kind.as_str() {
                "statedef" => self.parse_state_header(&header[1..], line, constants),
                "function" => self.parse_function_header(&header[1..]).map(Item::Function),
                _ => Err(ZssError::Syntax {
                    line,
                    message: format!("unknown header: {kind}"),
                }),
            };
            match item {
                Ok(it) => out.push(it),
                Err(e) => {
                    self.warnings
                        .push(format!("ZSS line {line}: {e}; skipped block"));
                    while self.pos < self.toks.len()
                        && self.peek().and_then(Tok::as_op) != Some("[")
                    {
                        self.pos += 1;
                    }
                }
            }
        }
        Ok(out)
    }

    fn parse_state_header(
        &mut self,
        toks: &[(Tok, usize)],
        line: usize,
        constants: &BTreeMap<String, f32>,
    ) -> Result<Item, ZssError> {
        let mut p = Parser {
            toks,
            pos: 0,
            warnings: Vec::new(),
        };
        let number_toks = p.take_until(&[";", "]"]);
        let mut params = IniSection::new();
        while p.pos < toks.len() {
            p.eat_op(";");
            if p.pos >= toks.len() {
                break;
            }
            let Some(Tok::Id(key)) = p.next().cloned() else {
                p.warn("invalid StateDef parameter");
                break;
            };
            if !p.eat_op(":") {
                p.warn(format!("expected ':' after {key} in StateDef"));
                break;
            }
            let value = p.take_until(&[";", "]"]);
            params.insert(&key.to_ascii_lowercase(), join_tokens(&value));
        }
        self.warnings.append(&mut p.warnings);
        let number = resolve_state_number(&join_tokens(&number_toks), constants)
            .map_err(|message| ZssError::Syntax { line, message })?;
        // Parse the block body.
        let stmts = self.parse_stmts(false)?;
        Ok(Item::State {
            number,
            params,
            stmts,
            line,
        })
    }

    fn parse_function_header(&mut self, toks: &[(Tok, usize)]) -> Result<ZssFunction, ZssError> {
        let mut p = Parser {
            toks,
            pos: 0,
            warnings: Vec::new(),
        };
        let Some(Tok::Id(name)) = p.next().cloned() else {
            return Err(ZssError::Syntax {
                line: self.line(),
                message: "missing function name".to_string(),
            });
        };
        let mut args = Vec::new();
        if p.eat_op("(") {
            let arg_toks = p.take_until(&[")"]);
            p.expect_op(")")?;
            for part in arg_toks.split(|(t, _)| t.as_op() == Some(",")) {
                if let Some((Tok::Id(a), _)) = part.first() {
                    args.push(a.to_ascii_lowercase());
                }
            }
        }
        let ret_toks = p.take_until(&["]"]);
        let mut rets = Vec::new();
        for part in ret_toks.split(|(t, _)| matches!(t.as_op(), Some(",") | Some(";"))) {
            if let Some((Tok::Id(r), _)) = part.first() {
                rets.push(r.to_ascii_lowercase());
            }
        }
        let stmts = self.parse_stmts(false)?;
        Ok(ZssFunction {
            name: name.to_ascii_lowercase(),
            args,
            rets,
            stmts,
        })
    }

    fn parse_stmts(&mut self, in_block: bool) -> Result<Vec<Stmt>, ZssError> {
        let mut out = Vec::new();
        loop {
            while self.eat_op(";") {}
            if self.peek().is_none()
                || (in_block && self.peek().and_then(Tok::as_op) == Some("}"))
                || (!in_block && self.peek().and_then(Tok::as_op) == Some("["))
            {
                break;
            }
            let line = self.line();
            // Optional `persistent(n)` and `ignoreHitPause` prefixes on `if`.
            let mut persistent = None;
            let mut ignore_hit_pause = None;
            loop {
                // `ignoreHitPause if ...` is a prefix; a bare `ignoreHitPause{...}`
                // is a standalone block handled below.
                let ignore_prefix = self.peek().is_some_and(|t| t.is_ident("ignorehitpause"))
                    && (self.peek_at(1).is_some_and(|t| t.is_ident("if"))
                        || (self.peek_at(1).is_some_and(|t| t.is_ident("persistent"))
                            && self.peek_at(2).and_then(Tok::as_op) == Some("(")));
                if ignore_prefix {
                    self.next();
                    ignore_hit_pause = Some(true);
                } else if self.peek().is_some_and(|t| t.is_ident("persistent"))
                    && self.peek_at(1).and_then(Tok::as_op) == Some("(")
                {
                    self.next();
                    self.expect_op("(")?;
                    let n = join_tokens(&self.take_until(&[")"]));
                    self.expect_op(")")?;
                    persistent = Some(n.trim().parse().unwrap_or(1));
                } else {
                    break;
                }
            }
            if self.peek().is_some_and(|t| t.is_ident("if")) {
                self.next();
                out.push(self.parse_if(persistent, ignore_hit_pause)?);
                continue;
            }
            // `ignoreHitPause{ ... }` runs its controllers even during hit pause.
            if self.peek().is_some_and(|t| t.is_ident("ignorehitpause"))
                && self.peek_at(1).and_then(Tok::as_op) == Some("{")
            {
                self.next();
                self.next();
                let body = self.parse_stmts(true)?;
                self.expect_op("}")?;
                out.push(Stmt::If {
                    branches: vec![("1".to_string(), body)],
                    else_body: Vec::new(),
                    persistent,
                    ignore_hit_pause: Some(true),
                });
                continue;
            }
            // `lhs := expr;`, where lhs may be `sysVar(1)`, `var(0)`, `map(key)`.
            let mut j = self.pos;
            let mut depth = 0i32;
            while j < self.toks.len() {
                match self.toks[j].0.as_op() {
                    Some("(") => depth += 1,
                    Some(")") => depth -= 1,
                    Some(":=") if depth == 0 => break,
                    Some("}" | "{" | ";" | "[") if depth == 0 => break,
                    _ => {}
                }
                j += 1;
            }
            if j < self.toks.len() && self.toks[j].0.as_op() == Some(":=") {
                let lhs = join_tokens(&self.toks[self.pos..j]);
                self.pos = j + 1;
                let rhs = join_tokens(&self.take_until(&[";", "}"]));
                self.eat_op(";");
                out.push(Stmt::Assign { lhs, rhs, line });
                continue;
            }
            if self.peek().is_some_and(|t| t.is_ident("let")) {
                self.next();
                let Some(Tok::Id(name)) = self.next().cloned() else {
                    return Err(ZssError::Syntax {
                        line,
                        message: "expected local variable name after let".to_string(),
                    });
                };
                self.expect_op("=")?;
                let rhs = join_tokens(&self.take_until(&[";", "}"]));
                self.eat_op(";");
                out.push(Stmt::Let {
                    name: name.to_ascii_lowercase(),
                    rhs,
                    line,
                });
                continue;
            }
            if self.peek().is_some_and(|t| t.is_ident("call")) {
                self.next();
                let (name, args) = self.parse_call_args()?;
                self.eat_op(";");
                out.push(Stmt::Call {
                    name: name.to_ascii_lowercase(),
                    args,
                    line,
                });
                continue;
            }
            if let Some(kw @ ("for" | "while" | "switch" | "break" | "continue" | "return")) = self
                .peek()
                .map(|t| t.text().to_ascii_lowercase())
                .as_deref()
            {
                self.warn("unsupported ZSS control flow statement (skipped)");
                self.skip_statement(matches!(kw, "for" | "while" | "switch"));
                continue;
            }
            if let Some(Tok::Id(head)) = self.peek().cloned() {
                if self.peek_at(1).and_then(Tok::as_op) == Some("{") {
                    self.next();
                    self.next();
                    let params = self.parse_ctrl_params()?;
                    out.push(Stmt::Ctrl {
                        name: head.to_ascii_lowercase(),
                        params,
                        persistent,
                        ignore_hit_pause,
                        line,
                    });
                    continue;
                }
            }
            self.warn(format!(
                "unsupported ZSS statement (skipped): {:?}",
                self.peek()
            ));
            self.next();
        }
        Ok(out)
    }

    fn skip_statement(&mut self, has_block: bool) {
        if has_block {
            // Consume a `for`/`while`/`switch` header (including semicolons in
            // `for (...; ...; ...)`), then its balanced `{ ... }` body.
            let mut parens = 0i32;
            while let Some(tok) = self.next() {
                match tok.as_op() {
                    Some("[") if parens <= 0 => return,
                    Some("(") | Some("[") => parens += 1,
                    Some(")") | Some("]") => parens -= 1,
                    Some("{") if parens <= 0 => break,
                    _ => {}
                }
            }
            let mut braces = 1i32;
            while let Some(tok) = self.next() {
                match tok.as_op() {
                    Some("{") => braces += 1,
                    Some("}") => {
                        braces -= 1;
                        if braces <= 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        } else {
            while let Some(tok) = self.peek() {
                if tok.as_op() == Some(";") {
                    self.next();
                    break;
                }
                if tok.as_op() == Some("}") {
                    break;
                }
                self.next();
            }
        }
    }

    fn parse_if(
        &mut self,
        persistent: Option<i32>,
        ignore_hit_pause: Option<bool>,
    ) -> Result<Stmt, ZssError> {
        let mut branches = Vec::new();
        let cond = join_tokens(&self.take_until(&["{"]));
        self.expect_op("{")?;
        let body = self.parse_stmts(true)?;
        self.expect_op("}")?;
        branches.push((cond, body));
        let mut else_body = Vec::new();
        while self.peek().is_some_and(|t| t.is_ident("else")) {
            self.next();
            if self.peek().is_some_and(|t| t.is_ident("if")) {
                self.next();
                let cond = join_tokens(&self.take_until(&["{"]));
                self.expect_op("{")?;
                let body = self.parse_stmts(true)?;
                self.expect_op("}")?;
                branches.push((cond, body));
            } else {
                self.expect_op("{")?;
                else_body = self.parse_stmts(true)?;
                self.expect_op("}")?;
                break;
            }
        }
        Ok(Stmt::If {
            branches,
            else_body,
            persistent,
            ignore_hit_pause,
        })
    }

    fn parse_call_args(&mut self) -> Result<(String, Vec<String>), ZssError> {
        let Some(Tok::Id(name)) = self.next().cloned() else {
            return Err(ZssError::Syntax {
                line: self.line(),
                message: "expected function name after call".to_string(),
            });
        };
        let mut args = Vec::new();
        if self.eat_op("(") {
            let arg_toks = self.take_until(&[")"]);
            self.expect_op(")")?;
            // Split at top-level commas only: arguments can contain
            // `ifElse(a, b, c)` or ranges `anim = [5051, 5059]`.
            let mut start = 0usize;
            let mut depth = 0i32;
            let mut in_str = false;
            for (i, (t, _)) in arg_toks.iter().enumerate() {
                match t {
                    Tok::Str(_) => in_str = !in_str,
                    Tok::Op(op) if !in_str => match op.as_str() {
                        "(" | "[" => depth += 1,
                        ")" | "]" => depth -= 1,
                        "," if depth == 0 => {
                            let part = &arg_toks[start..i];
                            if !part.is_empty() {
                                args.push(join_tokens(part));
                            }
                            start = i + 1;
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            let tail = &arg_toks[start..];
            if !tail.is_empty() {
                args.push(join_tokens(tail));
            }
        }
        Ok((name, args))
    }

    fn parse_ctrl_params(&mut self) -> Result<Vec<(String, String)>, ZssError> {
        let mut params = Vec::new();
        loop {
            while self.eat_op(";") {}
            if self.eat_op("}") {
                break;
            }
            let line = self.line();
            let Some(Tok::Id(key)) = self.next().cloned() else {
                return Err(ZssError::Syntax {
                    line,
                    message: "expected controller parameter".to_string(),
                });
            };
            if !self.eat_op(":") {
                return Err(ZssError::Syntax {
                    line,
                    message: format!("expected ':' after {key}"),
                });
            }
            let value = self.take_until(&[";", "}"]);
            params.push((key.to_ascii_lowercase(), join_tokens(&value)));
        }
        Ok(params)
    }
}

fn resolve_state_number(src: &str, constants: &BTreeMap<String, f32>) -> Result<i32, String> {
    // `join_tokens` inserts spaces between tokens, so compact before matching.
    let compact: String = src.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = compact.to_ascii_lowercase();
    // StateDef +1 is the special internal state -10 in Go's scanStateDef.
    if lower == "+1" {
        return Ok(-10);
    }
    if let Some(inner) = lower
        .strip_prefix("const(")
        .and_then(|v| v.strip_suffix(')'))
    {
        return constants
            .get(inner)
            .copied()
            .map(|value| value as i32)
            .ok_or_else(|| format!("unknown StateDef constant '{}'", inner));
    }
    compact
        .parse()
        .map_err(|_| format!("invalid StateDef number '{}'", src))
}

fn and_expr(a: Expr, b: Expr) -> Expr {
    if a == Expr::Int(1) {
        return b;
    }
    if b == Expr::Int(1) {
        return a;
    }
    Expr::Binary {
        op: BinOp::LogicalAnd,
        left: Box::new(a),
        right: Box::new(b),
    }
}

fn not_expr(a: Expr) -> Expr {
    Expr::Unary {
        op: UnaryOp::Not,
        expr: Box::new(a),
    }
}

fn expr_to_source(e: &Expr) -> String {
    match e {
        Expr::Int(v) => v.to_string(),
        Expr::Float(v) => format!("{v:?}"),
        Expr::Str(s) => format!("\"{s}\""),
        Expr::Ident(s) | Expr::Const(s) => s.clone(),
        Expr::Unary { op, expr } => {
            let op = match op {
                UnaryOp::Neg => "-",
                UnaryOp::Pos => "+",
                UnaryOp::Not => "!",
                UnaryOp::BitNot => "~",
            };
            format!("{op}({})", expr_to_source(expr))
        }
        Expr::Binary { op, left, right } => {
            let op = match op {
                BinOp::Pow => "**",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Mod => "%",
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::BitAnd => "&",
                BinOp::BitXor => "^",
                BinOp::BitOr => "|",
                BinOp::LogicalAnd => "&&",
                BinOp::LogicalOr => "||",
                BinOp::Eq => "=",
                BinOp::Ne => "!=",
                BinOp::Lt => "<",
                BinOp::Le => "<=",
                BinOp::Gt => ">",
                BinOp::Ge => ">=",
            };
            format!("({} {op} {})", expr_to_source(left), expr_to_source(right))
        }
        Expr::Call { name, args } => format!(
            "{name}({})",
            args.iter()
                .map(expr_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Redirect { kind, args, expr } => {
            let name = match kind {
                RedirectKind::Parent => "parent",
                RedirectKind::Root => "root",
                RedirectKind::P2 => "p2",
                RedirectKind::StateOwner => "stateowner",
                RedirectKind::Helper => "helper",
                RedirectKind::Target => "target",
                RedirectKind::Partner => "partner",
                RedirectKind::Enemy => "enemy",
                RedirectKind::EnemyNear => "enemynear",
                RedirectKind::PlayerId => "playerid",
                RedirectKind::Player => "player",
                RedirectKind::PlayerIndex => "playerindex",
                RedirectKind::HelperIndex => "helperindex",
            };
            let prefix = if args.is_empty() {
                name.to_string()
            } else {
                format!(
                    "{name}({})",
                    args.iter()
                        .map(expr_to_source)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            format!("{prefix}, {}", expr_to_source(expr))
        }
    }
}

/// Shared compiler state: functions defined in earlier ZSS files take
/// precedence, as in Go's `stateCompileZSS`.
#[derive(Debug, Default)]
pub struct ZssCompiler {
    pub functions: HashMap<String, ZssFunction>,
    pub warnings: Vec<String>,
    scope: HashMap<String, String>,
    scope_seq: usize,
}

impl ZssCompiler {
    pub fn new() -> Self {
        Self::default()
    }

    fn fresh_slot(&mut self, name: &str) -> String {
        let slot = format!("$s{}_{}", self.scope_seq, name.to_ascii_lowercase());
        self.scope_seq += 1;
        slot
    }

    fn slot(&mut self, name: &str) -> String {
        let key = name.trim_start_matches('$').to_ascii_lowercase();
        if let Some(slot) = self.scope.get(&key) {
            return slot.clone();
        }
        let slot = self.fresh_slot(&key);
        self.scope.insert(key, slot.clone());
        slot
    }

    /// Compiles one ZSS file into the common CNS IR.
    pub fn compile_file(
        &mut self,
        text: &str,
        constants: &BTreeMap<String, f32>,
    ) -> Result<CnsFile, ZssError> {
        let toks = lex(text)?;
        let mut p = Parser {
            toks: &toks,
            pos: 0,
            warnings: Vec::new(),
        };
        let items = p.parse_items(constants)?;
        self.warnings.extend(p.warnings);
        let mut out = CnsFile::default();
        let mut seen_in_file = std::collections::HashSet::new();
        for item in items {
            match item {
                Item::Function(f) => {
                    if !seen_in_file.insert(f.name.clone()) {
                        self.warnings
                            .push(format!("ZSS: duplicate function {} in same file", f.name));
                    } else if !self.functions.contains_key(&f.name) {
                        // First loaded function wins across files (Go's rule).
                        self.functions.insert(f.name.clone(), f);
                    }
                }
                Item::State {
                    number,
                    params,
                    stmts,
                    line,
                } => {
                    let mut def = StateDef::from_params(number, params.clone()).map_err(|e| {
                        ZssError::Syntax {
                            line,
                            message: e.to_string(),
                        }
                    })?;
                    // Resolve constant references in the StateDef header and
                    // expose the constants to the evaluator.
                    def.params = params.clone();
                    let mut controllers = Vec::new();
                    // `[StateDef ...; velset: x, y;]` sets velocity on entry.
                    if let Some(vel) = params.get("velset") {
                        let mut ini = IniSection::new();
                        let vals: Vec<&str> = vel.split(',').map(str::trim).collect();
                        if let Some(x) = vals.first() {
                            ini.insert("x", (*x).to_string());
                        }
                        if let Some(y) = vals.get(1) {
                            ini.insert("y", (*y).to_string());
                        }
                        let time_zero = Expr::Binary {
                            op: BinOp::Eq,
                            left: Box::new(Expr::Ident("time".into())),
                            right: Box::new(Expr::Int(0)),
                        };
                        self.emit("velset", time_zero, ini, 1, None, line, &mut controllers);
                    }
                    self.lower_stmts(
                        &stmts,
                        Expr::Int(1),
                        1,
                        None,
                        &mut controllers,
                        0,
                        constants,
                    );
                    out.states.push(StateEntry { def, controllers });
                }
            }
        }
        Ok(out)
    }

    fn parse_expr(&mut self, src: &str, line: usize) -> Expr {
        let trimmed = src.trim();
        if trimmed.is_empty() {
            return Expr::Int(1);
        }
        // `GO const(...)` refers to the gofx pack (animations called from
        // gofx.def); the pack is not loaded yet, strip the prefix so the
        // expression parses and the missing pack stays a load-time gap.
        let go_prefix = trimmed
            .split_once(char::is_whitespace)
            .map(|(head, _)| head)
            .filter(|head| head.eq_ignore_ascii_case("GO"));
        let trimmed = match go_prefix {
            Some(_) => trimmed
                .split_once(char::is_whitespace)
                .map(|(_, rest)| rest)
                .unwrap_or("")
                .trim(),
            None => trimmed,
        };
        if trimmed.is_empty() {
            return Expr::Int(1);
        }
        // ZSS allows assignments inside conditions (`if sysVar(0) := ...`).
        let zss = trimmed.replace(":=", "=");
        let normalized = normalize_expr(&zss);
        match parse_expression(&normalized) {
            Ok(e) => rewrite_locals(&e, &self.scope),
            Err(e) => {
                self.warnings.push(format!(
                    "ZSS line {line}: unsupported expression `{trimmed}`: {e}"
                ));
                Expr::Int(0)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_stmts(
        &mut self,
        stmts: &[Stmt],
        cond: Expr,
        persistent: i32,
        ihp: Option<bool>,
        out: &mut Vec<Controller>,
        depth: usize,
        constants: &BTreeMap<String, f32>,
    ) {
        for stmt in stmts {
            match stmt {
                Stmt::If {
                    branches,
                    else_body,
                    persistent: p,
                    ignore_hit_pause,
                } => {
                    // A nested block inherits its parent's controller flags unless
                    // it explicitly overrides them. The parser stores defaults
                    // (persistent = 1, ignore_hit_pause = None) on each nested
                    // statement, so passing those values through directly would
                    // accidentally clear an outer prefix.
                    let nested_persistent = p.unwrap_or(persistent);
                    let nested_ignore_hit_pause = ihp.or(*ignore_hit_pause);
                    let mut prior_false = Expr::Int(1);
                    for (src, body) in branches {
                        let c = self.parse_expr(src, 0);
                        let active =
                            and_expr(cond.clone(), and_expr(prior_false.clone(), c.clone()));
                        self.lower_stmts(
                            body,
                            active,
                            nested_persistent,
                            nested_ignore_hit_pause,
                            out,
                            depth,
                            constants,
                        );
                        prior_false = and_expr(prior_false, not_expr(c));
                    }
                    let active = and_expr(cond.clone(), prior_false);
                    if !else_body.is_empty() {
                        self.lower_stmts(
                            else_body,
                            active,
                            nested_persistent,
                            nested_ignore_hit_pause,
                            out,
                            depth,
                            constants,
                        );
                    }
                }
                Stmt::Ctrl {
                    name,
                    params,
                    persistent: p,
                    ignore_hit_pause,
                    line,
                } => {
                    let mut ini = IniSection::new();
                    for (key, raw) in params {
                        if !has_top_level_comma(raw) {
                            let _ = self.parse_expr(raw, *line);
                        }
                        ini.insert(key, raw.clone());
                    }
                    out.push(Controller {
                        name: name.clone(),
                        triggers: vec![Trigger {
                            number: 1,
                            expr: cond.clone(),
                            source: format!("zss:{line}"),
                        }],
                        params: ini,
                        persistent: p.unwrap_or(persistent),
                        ignore_hit_pause: ihp.or(*ignore_hit_pause),
                        source: format!("zss:{line} {name}"),
                    });
                }
                Stmt::Assign { lhs, rhs, line } => {
                    let lhs = lhs.trim();
                    let lower: String = lhs
                        .to_ascii_lowercase()
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    let mut ini = IniSection::new();
                    if let Some(rest) = lower
                        .strip_prefix("sysvar(")
                        .and_then(|s| s.strip_suffix(')'))
                    {
                        ini.insert("v", rest.trim().to_string());
                        ini.insert("value", rhs.clone());
                        self.emit(
                            "zsssysvarset",
                            cond.clone(),
                            ini,
                            persistent,
                            ihp,
                            *line,
                            out,
                        );
                    } else if let Some(rest) =
                        lower.strip_prefix("var(").and_then(|s| s.strip_suffix(')'))
                    {
                        ini.insert("v", rest.trim().to_string());
                        ini.insert("value", rhs.clone());
                        self.emit("varset", cond.clone(), ini, persistent, ihp, *line, out);
                    } else if let Some(rest) = lower
                        .strip_prefix("fvar(")
                        .and_then(|s| s.strip_suffix(')'))
                    {
                        ini.insert("v", rest.trim().to_string());
                        ini.insert("value", rhs.clone());
                        self.emit("fvarset", cond.clone(), ini, persistent, ihp, *line, out);
                    } else if let Some(rest) =
                        lower.strip_prefix("map(").and_then(|s| s.strip_suffix(')'))
                    {
                        ini.insert("map", rest.trim().trim_matches('"').to_string());
                        ini.insert("value", rhs.clone());
                        self.emit("mapset", cond.clone(), ini, persistent, ihp, *line, out);
                    } else {
                        let slot = self.slot(lhs);
                        ini.insert("name", slot);
                        ini.insert("value", rhs.clone());
                        self.emit("zsslet", cond.clone(), ini, persistent, ihp, *line, out);
                    }
                }
                Stmt::Let { name, rhs, line } => {
                    if let Some((fname, args)) = parse_call_expr(rhs) {
                        let slot = self.slot(name);
                        self.inline_call(
                            &fname,
                            &args,
                            Some(vec![slot]),
                            &cond,
                            persistent,
                            ihp,
                            *line,
                            out,
                            depth,
                            constants,
                        );
                    } else {
                        let slot = self.slot(name);
                        let mut ini = IniSection::new();
                        ini.insert("name", slot);
                        ini.insert("value", rhs.clone());
                        self.emit("zsslet", cond.clone(), ini, persistent, ihp, *line, out);
                    }
                }
                Stmt::Call {
                    name, args, line, ..
                } => self.inline_call(
                    name, args, None, &cond, persistent, ihp, *line, out, depth, constants,
                ),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        name: &str,
        cond: Expr,
        params: IniSection,
        persistent: i32,
        ihp: Option<bool>,
        line: usize,
        out: &mut Vec<Controller>,
    ) {
        if let Some(value) = params.get("value") {
            let _ = self.parse_expr(value, line);
        }
        out.push(Controller {
            name: name.to_string(),
            triggers: vec![Trigger {
                number: 1,
                expr: cond,
                source: format!("zss:{line}"),
            }],
            params,
            persistent,
            ignore_hit_pause: ihp,
            source: format!("zss:{line} {name}"),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn inline_call(
        &mut self,
        name: &str,
        args: &[String],
        ret_targets: Option<Vec<String>>,
        cond: &Expr,
        persistent: i32,
        ihp: Option<bool>,
        line: usize,
        out: &mut Vec<Controller>,
        depth: usize,
        constants: &BTreeMap<String, f32>,
    ) {
        let Some(f) = self.functions.get(name).cloned() else {
            self.warnings
                .push(format!("ZSS line {line}: unknown function `{name}`"));
            return;
        };
        if depth >= 8 {
            self.warnings
                .push(format!("ZSS line {line}: call depth exceeded for `{name}`"));
            return;
        }
        let caller_scope = self.scope.clone();
        let mut fn_scope = HashMap::new();
        for (i, arg_name) in f.args.iter().enumerate() {
            let slot = self.fresh_slot(arg_name);
            let expr = self.parse_expr(args.get(i).map(String::as_str).unwrap_or("0"), line);
            let mut ini = IniSection::new();
            ini.insert("name", slot.clone());
            ini.insert("value", expr_to_source(&expr));
            self.emit("zsslet", cond.clone(), ini, persistent, ihp, line, out);
            fn_scope.insert(arg_name.clone(), slot);
        }
        for (i, ret_name) in f.rets.iter().enumerate() {
            let target = ret_targets
                .as_ref()
                .and_then(|v| v.get(i).cloned())
                .unwrap_or_else(|| self.fresh_slot(ret_name));
            fn_scope.insert(ret_name.clone(), target);
        }
        self.scope = fn_scope;
        self.lower_stmts(
            &f.stmts,
            cond.clone(),
            persistent,
            ihp,
            out,
            depth + 1,
            constants,
        );
        self.scope = caller_scope;
    }
}

fn rewrite_locals(e: &Expr, scope: &HashMap<String, String>) -> Expr {
    match e {
        Expr::Ident(name) if name.starts_with('$') => {
            let key = name.trim_start_matches('$').to_ascii_lowercase();
            Expr::Ident(
                scope
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| format!("${key}")),
            )
        }
        Expr::Unary { op, expr } => Expr::Unary {
            op: *op,
            expr: Box::new(rewrite_locals(expr, scope)),
        },
        Expr::Binary { op, left, right } => Expr::Binary {
            op: *op,
            left: Box::new(rewrite_locals(left, scope)),
            right: Box::new(rewrite_locals(right, scope)),
        },
        Expr::Call { name, args } => Expr::Call {
            name: name.clone(),
            args: args.iter().map(|a| rewrite_locals(a, scope)).collect(),
        },
        other => other.clone(),
    }
}

fn has_top_level_comma(s: &str) -> bool {
    let mut depth = 0i32;
    let mut in_str = false;
    for c in s.chars() {
        match c {
            '"' => in_str = !in_str,
            '(' | '[' if !in_str => depth += 1,
            ')' | ']' if !in_str => depth -= 1,
            ',' if !in_str && depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn parse_call_expr(src: &str) -> Option<(String, Vec<String>)> {
    let mut p = Parser {
        toks: &lex(src).ok()?,
        pos: 0,
        warnings: Vec::new(),
    };
    if !p.peek()?.is_ident("call") {
        return None;
    }
    p.next();
    let (name, args) = p.parse_call_args().ok()?;
    Some((name.to_ascii_lowercase(), args))
}

/// Convenience entry point for compiling a single ZSS file without shared
/// function definitions.
pub fn compile(text: &str, constants: &BTreeMap<String, f32>) -> Result<CnsFile, ZssError> {
    ZssCompiler::new().compile_file(text, constants)
}

/// Regression tests for inherited ZSS block flags.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_expressions_round_trip_through_zss_emission() {
        for source in [
            "parent, life > 0",
            "root, parent, life > 0",
            "helper(7, 0), stateno = 5",
            "target(77, 0), life > 0",
        ] {
            let parsed = parse_expression(source).expect("redirect expression should parse");
            let emitted = expr_to_source(&parsed);
            let reparsed = parse_expression(&emitted).expect("emitted redirect should parse again");
            assert_eq!(parsed, reparsed, "round-trip for {source}");
        }
    }

    #[test]
    fn nested_if_inherits_persistent_and_ignore_hit_pause() {
        let mut compiler = ZssCompiler::new();
        let file = compiler
            .compile_file(
                "[StateDef 0]\nignoreHitPause persistent(5) if 1 {\n    if 1 {\n        null {}\n    }\n}\n",
                &BTreeMap::new(),
            )
            .expect("nested ZSS should compile");

        let controller = &file.states[0].controllers[0];
        assert_eq!(controller.persistent, 5);
        assert_eq!(controller.ignore_hit_pause, Some(true));
    }

    #[test]
    fn nested_if_can_override_inherited_persistent() {
        let mut compiler = ZssCompiler::new();
        let file = compiler
            .compile_file(
                "[StateDef 0]\npersistent(5) if 1 {\n    persistent(2) if 1 {\n        null {}\n    }\n}\n",
                &BTreeMap::new(),
            )
            .expect("nested ZSS should compile");

        assert_eq!(file.states[0].controllers[0].persistent, 2);
    }

    #[test]
    fn nested_if_can_explicitly_reset_inherited_persistent_to_one() {
        let mut compiler = ZssCompiler::new();
        let file = compiler
            .compile_file(
                r#"[StateDef 0]
persistent(5) if 1 {
    persistent(1) if 1 {
        null {}
    }
}
"#,
                &BTreeMap::new(),
            )
            .expect("nested ZSS should compile");

        assert_eq!(file.states[0].controllers[0].persistent, 1);
    }

    #[test]
    fn unknown_statedef_constant_is_warned_and_skipped() {
        let mut compiler = ZssCompiler::new();
        let file = compiler
            .compile_file("[StateDef const(MISSING)]\nnull {}\n", &BTreeMap::new())
            .expect("invalid blocks are skipped with a warning");
        assert!(file.states.is_empty());
        assert!(compiler
            .warnings
            .iter()
            .any(|warning| warning.contains("unknown StateDef constant")));
    }
}
