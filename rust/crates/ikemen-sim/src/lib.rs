//! Simulation core: CNS controllers executed against a `CharState`.
//!
//! In Go the 158 `Run` controllers in `src/bytecode.go` take `*Char` directly,
//! so the VM and `char.go` are one unit. This crate starts that unit with the
//! trigger evaluator and the first controllers; `ikemen-state` holds the
//! rollback-friendly data they operate on.

pub mod eval;
pub mod exec;

pub use eval::{eval, EvalError, Value};
pub use exec::{execute, triggers_pass, ExecError, ExecResult};
