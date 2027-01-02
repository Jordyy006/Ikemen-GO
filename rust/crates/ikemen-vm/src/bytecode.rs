//! Compilation of trigger expressions into a stack-machine bytecode.
//!
//! Mirrors the intent of `BytecodeExp` in `src/bytecode.go` (replay-v100):
//! triggers are compiled once when states load, then executed against the
//! character each tick. The instruction set here is our own Rust layout; the
//! semantics (`&&`/`||` short-circuit, comparison/logic results as 0/1) match
//! the direct AST evaluator in `ikemen-sim`.

use crate::expr::{BinOp, Expr, RedirectKind, UnaryOp};

/// One bytecode instruction.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    PushInt(i32),
    PushFloat(f32),
    PushStr(String),
    /// Reads a trigger identifier (e.g. `time`, `stateno`) from the char.
    LoadIdent(String),
    /// Reads a character constant (`const(velocity.walk.fwd.x)`).
    LoadConst(String),
    /// Calls a builtin with `argc` values already pushed on the stack.
    Call {
        name: String,
        argc: u8,
    },
    Unary(UnaryOp),
    Binary(BinOp),
    /// Unconditional jump to an instruction index.
    Jump(usize),
    /// Pops a value and jumps if it is not truthy.
    JumpIfFalse(usize),
    /// Pops a value and jumps if it is truthy.
    JumpIfTrue(usize),
    /// Evaluates an expression against a redirected character context.
    Redirect {
        kind: RedirectKind,
        args: Vec<Vec<Op>>,
        expr: Vec<Op>,
    },
}

/// Compiles an expression to bytecode (postfix order except for jumps).
pub fn compile(expr: &Expr) -> Vec<Op> {
    let mut out = Vec::new();
    emit(expr, &mut out);
    out
}

fn emit(expr: &Expr, out: &mut Vec<Op>) {
    match expr {
        Expr::Int(v) => out.push(Op::PushInt(*v)),
        Expr::Float(v) => out.push(Op::PushFloat(*v)),
        Expr::Str(s) => out.push(Op::PushStr(s.clone())),
        Expr::Ident(name) => out.push(Op::LoadIdent(name.clone())),
        Expr::Const(name) => out.push(Op::LoadConst(name.clone())),
        Expr::Unary { op, expr } => {
            emit(expr, out);
            out.push(Op::Unary(*op));
        }
        Expr::Call { name, args } => {
            for a in args {
                emit(a, out);
            }
            out.push(Op::Call {
                name: name.clone(),
                argc: args.len().min(255) as u8,
            });
        }
        Expr::Redirect { kind, args, expr } => {
            let args = args.iter().map(compile).collect();
            out.push(Op::Redirect {
                kind: *kind,
                args,
                expr: compile(expr),
            });
        }
        Expr::Binary {
            op: BinOp::LogicalAnd,
            left,
            right,
        } => {
            emit(left, out);
            let j1 = out.len();
            out.push(Op::JumpIfFalse(0));
            emit(right, out);
            let j2 = out.len();
            out.push(Op::JumpIfFalse(0));
            out.push(Op::PushInt(1));
            let end = out.len();
            out.push(Op::Jump(0));
            let l0 = out.len();
            out.push(Op::PushInt(0));
            let lend = out.len();
            patch_jump(out, j1, l0);
            patch_jump(out, j2, l0);
            patch_jump(out, end, lend);
        }
        Expr::Binary {
            op: BinOp::LogicalOr,
            left,
            right,
        } => {
            emit(left, out);
            let j1 = out.len();
            out.push(Op::JumpIfTrue(0));
            emit(right, out);
            let j2 = out.len();
            out.push(Op::JumpIfTrue(0));
            out.push(Op::PushInt(0));
            let end = out.len();
            out.push(Op::Jump(0));
            let l1 = out.len();
            out.push(Op::PushInt(1));
            let lend = out.len();
            patch_jump(out, j1, l1);
            patch_jump(out, j2, l1);
            patch_jump(out, end, lend);
        }
        Expr::Binary { op, left, right } => {
            emit(left, out);
            emit(right, out);
            out.push(Op::Binary(*op));
        }
    }
}

fn patch_jump(out: &mut [Op], at: usize, target: usize) {
    out[at] = match out[at] {
        Op::Jump(_) => Op::Jump(target),
        Op::JumpIfFalse(_) => Op::JumpIfFalse(target),
        Op::JumpIfTrue(_) => Op::JumpIfTrue(target),
        ref other => other.clone(),
    };
}
