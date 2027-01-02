//! CNS/ZSS state file parsing for the native Rust port of Ikemen GO.
//!
//! Phase 2 foundation: parses `[Statedef N]` blocks, `[State N, label]`
//! controllers, trigger lists and trigger expressions into an AST. Bytecode
//! compilation and execution (`compiler.go` / `bytecode.go`) build on this.

pub mod bytecode;
pub mod cns;
pub mod expr;
pub mod zss;

pub use cns::{
    normalize_expr, parse_constants, parse_trigger_number, CnsError, CnsFile, Controller, MoveType,
    Physics, StateDef, StateEntry, StateType, Trigger,
};
pub use expr::{parse_expression, BinOp, Expr, ExprError, RedirectKind, UnaryOp};
