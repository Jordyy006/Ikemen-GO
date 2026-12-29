//! Simulation core: CNS controllers executed against a `CharState`.
//!
//! In Go the 158 `Run` controllers in `src/bytecode.go` take `*Char` directly,
//! so the VM and `char.go` are one unit. This crate starts that unit:
//!
//! - `eval` / `exec`: direct AST evaluation (reference path),
//! - `vm`: stack-machine runtime for `ikemen-vm::bytecode`,
//! - `machine`: compiled state table and the tick-driven `Sim` loop.

pub mod eval;
pub mod exec;
pub mod machine;
pub mod vm;

pub use eval::{eval, EvalError, Value};
pub use exec::{execute, triggers_pass, ExecError, ExecResult};
