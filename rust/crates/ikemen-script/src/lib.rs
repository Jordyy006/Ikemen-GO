//! Lua scripting runtime for the Rust port (M6), reduced port of `script.go`.
//!
//! Screens and modes are scripted in Lua in Ikemen GO. This crate embeds Lua
//! 5.4 through `mlua` and exposes a `log` function that collects messages —
//! the first hook of the script API (`script.go` registers its functions in
//! alphabetical order; only `log` is wired so far).

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Lua, Result as LuaResult};

/// Runs `source` and returns the strings passed to `log(...)` in order.
pub fn run_script(source: &str) -> Result<Vec<String>, String> {
    let lua = Lua::new();
    let logs: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = logs.clone();
    let log = lua
        .create_function(move |_, msg: String| -> LuaResult<()> {
            sink.borrow_mut().push(msg);
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    lua.globals().set("log", log).map_err(|e| e.to_string())?;
    lua.load(source).exec().map_err(|e| e.to_string())?;
    let out = logs.borrow().clone();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_lua_and_collects_logs() {
        let out = run_script("log('hello')\nlog(tostring(2 + 3))").unwrap();
        assert_eq!(out, vec!["hello", "5"]);
    }

    #[test]
    fn reports_lua_syntax_errors() {
        assert!(run_script("this is not lua").is_err());
    }
}
