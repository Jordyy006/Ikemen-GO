//! M.U.G.E.N / Ikemen trigger expression parser.
//!
//! Produces an AST for trigger conditions such as
//! `(p2life <= 0) || (time > 100 && state = 0)`.
//! Operator precedence follows the Go compiler in `src/compiler.go`
//! (logical OR/AND, bitwise, comparisons, add/sub, mul/div/mod, power, unary).

use std::fmt;

/// A parsed expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Int(i32),
    Float(f32),
    Str(String),
    Ident(String),
    /// `const(name)` — reads a constant from the character's CNS
    /// (`[Velocity]`, `[Movement]`, `[Data]`, `[Constants]`, ...).
    Const(String),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    /// A M.U.G.E.N trigger redirection such as "parent, life" or "helper(2), var(0)".
    Redirect {
        kind: RedirectKind,
        args: Vec<Expr>,
        expr: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectKind {
    Parent,
    Root,
    P2,
    StateOwner,
    Helper,
    Target,
    Partner,
    Enemy,
    EnemyNear,
    PlayerId,
    Player,
    PlayerIndex,
    HelperIndex,
}

impl RedirectKind {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "parent" => Self::Parent,
            "root" => Self::Root,
            "p2" => Self::P2,
            "stateowner" => Self::StateOwner,
            "helper" => Self::Helper,
            "target" => Self::Target,
            "partner" => Self::Partner,
            "enemy" => Self::Enemy,
            "enemynear" => Self::EnemyNear,
            "playerid" => Self::PlayerId,
            "player" => Self::Player,
            "playerindex" => Self::PlayerIndex,
            "helperindex" => Self::HelperIndex,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Pow,
    Mul,
    Div,
    Mod,
    Add,
    Sub,
    BitAnd,
    BitXor,
    BitOr,
    LogicalAnd,
    LogicalOr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Expression syntax error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprError {
    Empty,
    UnexpectedChar(char),
    UnexpectedEnd,
    UnexpectedToken(String),
    TrailingInput(String),
    InvalidNumber(String),
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExprError::Empty => write!(f, "empty expression"),
            ExprError::UnexpectedChar(c) => write!(f, "unexpected character: {c}"),
            ExprError::UnexpectedEnd => write!(f, "unexpected end of expression"),
            ExprError::UnexpectedToken(t) => write!(f, "unexpected token: {t}"),
            ExprError::TrailingInput(t) => write!(f, "trailing input: {t}"),
            ExprError::InvalidNumber(n) => write!(f, "invalid number: {n}"),
        }
    }
}

impl std::error::Error for ExprError {}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Int(i32),
    Float(f32),
    Str(String),
    Ident(String),
    Op(&'static str),
}

impl Token {
    fn describe(&self) -> String {
        match self {
            Token::Int(v) => v.to_string(),
            Token::Float(v) => v.to_string(),
            Token::Str(s) => format!("\"{s}\""),
            Token::Ident(s) => s.clone(),
            Token::Op(o) => (*o).to_string(),
        }
    }
}

const TWO_CHAR_OPS: [&str; 6] = ["**", "&&", "||", "<=", ">=", "!="];
const SINGLE_OPS: [(&str, char); 17] = [
    ("[", '['),
    ("]", ']'),
    ("=", '='),
    ("<", '<'),
    (">", '>'),
    ("+", '+'),
    ("-", '-'),
    ("*", '*'),
    ("/", '/'),
    ("%", '%'),
    ("&", '&'),
    ("|", '|'),
    ("^", '^'),
    ("~", '~'),
    ("!", '!'),
    ("(", '('),
    (")", ')'),
];
const COMMA_OP: (&str, char) = (",", ',');

fn tokenize(input: &str) -> Result<Vec<Token>, ExprError> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let starts_dot = c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
        if c.is_ascii_digit() || starts_dot {
            let start = i;
            let mut is_float = false;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            // M.U.G.E.N accepts `.85` and `1.` as floats.
            if i < chars.len() && chars[i] == '.' {
                is_float = true;
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let text: String = chars[start..i].iter().collect();
            if is_float {
                let v: f32 = text
                    .parse()
                    .map_err(|_| ExprError::InvalidNumber(text.clone()))?;
                out.push(Token::Float(v));
            } else {
                let v: i64 = text
                    .parse()
                    .map_err(|_| ExprError::InvalidNumber(text.clone()))?;
                out.push(Token::Int(
                    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                ));
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            // Dotted names are single tokens: `const(velocity.walk.fwd.x)`.
            // `$name` is a ZSS local variable.
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '.'
                    || chars[i] == '$')
            {
                i += 1;
            }
            out.push(Token::Ident(chars[start..i].iter().collect()));
            continue;
        }
        if c == '"' {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != '"' {
                s.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(ExprError::UnexpectedEnd);
            }
            i += 1; // closing quote
            out.push(Token::Str(s));
            continue;
        }
        if i + 1 < chars.len() {
            let two: String = chars[i..i + 2].iter().collect();
            if let Some(op) = TWO_CHAR_OPS.iter().find(|&&o| o == two) {
                out.push(Token::Op(op));
                i += 2;
                continue;
            }
        }
        if let Some(op) = SINGLE_OPS
            .iter()
            .find(|(_, ch)| *ch == c)
            .map(|(op, _)| *op)
            .or_else(|| (COMMA_OP.1 == c).then_some(COMMA_OP.0))
        {
            out.push(Token::Op(op));
            i += 1;
            continue;
        }
        return Err(ExprError::UnexpectedChar(c));
    }
    Ok(out)
}

fn infix_binding_power(op: &str) -> Option<(u8, u8)> {
    Some(match op {
        "||" => (1, 2),
        "&&" => (3, 4),
        "|" => (5, 6),
        "^" => (7, 8),
        "&" => (9, 10),
        "=" | "!=" | "<" | "<=" | ">" | ">=" => (11, 12),
        "+" | "-" => (13, 14),
        "*" | "/" | "%" => (15, 16),
        "**" => (18, 17), // right-associative
        _ => return None,
    })
}

fn binop_of(op: &str) -> Option<BinOp> {
    Some(match op {
        "**" => BinOp::Pow,
        "*" => BinOp::Mul,
        "/" => BinOp::Div,
        "%" => BinOp::Mod,
        "+" => BinOp::Add,
        "-" => BinOp::Sub,
        "&" => BinOp::BitAnd,
        "^" => BinOp::BitXor,
        "|" => BinOp::BitOr,
        "&&" => BinOp::LogicalAnd,
        "||" => BinOp::LogicalOr,
        "=" => BinOp::Eq,
        "!=" => BinOp::Ne,
        "<" => BinOp::Lt,
        "<=" => BinOp::Le,
        ">" => BinOp::Gt,
        ">=" => BinOp::Ge,
        _ => return None,
    })
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_op(&self) -> Option<&'static str> {
        match self.peek() {
            Some(Token::Op(op)) => Some(op),
            _ => None,
        }
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if self.peek_op() == Some(op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_bp(&mut self, min_bp: u8) -> Result<Expr, ExprError> {
        let mut lhs = self.parse_prefix()?;
        while let Some(op) = self.peek_op() {
            let Some((lbp, rbp)) = infix_binding_power(op) else {
                break;
            };
            if lbp < min_bp {
                break;
            }
            self.pos += 1;
            if matches!(op, "=" | "!=") && self.eat_op("[") {
                lhs = self.parse_range(lhs, op == "!=")?;
                continue;
            }
            let rhs = self.parse_bp(rbp)?;
            let Some(kind) = binop_of(op) else { break };
            lhs = Expr::Binary {
                op: kind,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    /// `x = [lo, hi]` / `x = [lo, hi)`, rewritten as two comparisons. Ranges
    /// opening with `(` are not supported.
    fn parse_range(&mut self, value: Expr, negated: bool) -> Result<Expr, ExprError> {
        let low = self.parse_bp(0)?;
        if !self.eat_op(",") {
            return Err(ExprError::UnexpectedToken("expected ,".to_string()));
        }
        let high = self.parse_bp(0)?;
        let upper = if self.eat_op("]") {
            BinOp::Le
        } else if self.eat_op(")") {
            BinOp::Lt
        } else {
            return Err(ExprError::UnexpectedToken("expected ] or )".to_string()));
        };
        let binary = |op, left, right| Expr::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
        };
        let inside = binary(
            BinOp::LogicalAnd,
            binary(BinOp::Ge, value.clone(), low),
            binary(upper, value, high),
        );
        Ok(if negated {
            Expr::Unary {
                op: UnaryOp::Not,
                expr: Box::new(inside),
            }
        } else {
            inside
        })
    }

    fn parse_prefix(&mut self) -> Result<Expr, ExprError> {
        let Some(tok) = self.peek().cloned() else {
            return Err(ExprError::UnexpectedEnd);
        };
        match tok {
            Token::Int(v) => {
                self.pos += 1;
                Ok(Expr::Int(v))
            }
            Token::Float(v) => {
                self.pos += 1;
                Ok(Expr::Float(v))
            }
            Token::Str(s) => {
                self.pos += 1;
                Ok(Expr::Str(s))
            }
            Token::Ident(name) => {
                self.pos += 1;
                if self.peek_op() == Some("(") {
                    self.pos += 1;
                    if name.eq_ignore_ascii_case("const") {
                        let Some(Token::Ident(path)) = self.peek().cloned() else {
                            return Err(ExprError::UnexpectedToken(
                                "expected constant name".to_string(),
                            ));
                        };
                        self.pos += 1;
                        if !self.eat_op(")") {
                            return Err(ExprError::UnexpectedToken("expected )".to_string()));
                        }
                        return Ok(Expr::Const(path.to_ascii_lowercase()));
                    }
                    let mut args = Vec::new();
                    if self.peek_op() != Some(")") {
                        loop {
                            args.push(self.parse_bp(0)?);
                            if self.eat_op(",") {
                                continue;
                            }
                            break;
                        }
                    }
                    if !self.eat_op(")") {
                        return Err(ExprError::UnexpectedEnd);
                    }
                    if let Some(kind) = RedirectKind::from_name(&name) {
                        if self.eat_op(",") {
                            let expr = self.parse_bp(0)?;
                            return Ok(Expr::Redirect {
                                kind,
                                args,
                                expr: Box::new(expr),
                            });
                        }
                    }
                    Ok(Expr::Call { name, args })
                } else if let Some(kind) = RedirectKind::from_name(&name) {
                    if self.eat_op(",") {
                        let expr = self.parse_bp(0)?;
                        Ok(Expr::Redirect {
                            kind,
                            args: Vec::new(),
                            expr: Box::new(expr),
                        })
                    } else if matches!(
                        kind,
                        RedirectKind::Parent
                            | RedirectKind::Root
                            | RedirectKind::P2
                            | RedirectKind::StateOwner
                    ) {
                        Err(ExprError::UnexpectedToken(format!(
                            "missing ',' after {name}"
                        )))
                    } else {
                        Ok(Expr::Ident(name))
                    }
                } else {
                    Ok(Expr::Ident(name))
                }
            }
            Token::Op("(") => {
                self.pos += 1;
                let e = self.parse_bp(0)?;
                if !self.eat_op(")") {
                    return Err(ExprError::UnexpectedToken("expected )".to_string()));
                }
                Ok(e)
            }
            Token::Op(op) => {
                let unary = match op {
                    "-" => Some(UnaryOp::Neg),
                    "+" => Some(UnaryOp::Pos),
                    "!" => Some(UnaryOp::Not),
                    "~" => Some(UnaryOp::BitNot),
                    _ => None,
                };
                match unary {
                    Some(kind) => {
                        self.pos += 1;
                        let expr = self.parse_bp(17)?;
                        Ok(Expr::Unary {
                            op: kind,
                            expr: Box::new(expr),
                        })
                    }
                    None => Err(ExprError::UnexpectedToken(op.to_string())),
                }
            }
        }
    }
}

/// Parses a complete M.U.G.E.N expression string.
pub fn parse_expression(input: &str) -> Result<Expr, ExprError> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Err(ExprError::Empty);
    }
    let mut parser = Parser { tokens, pos: 0 };
    let expr = parser.parse_bp(0)?;
    if let Some(tok) = parser.peek() {
        return Err(ExprError::TrailingInput(tok.describe()));
    }
    Ok(expr)
}
