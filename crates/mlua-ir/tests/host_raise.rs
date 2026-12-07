//! A host whose scripts can change their globals gives mlua-ir the `error` it kept (`Host::raise_function`), so a
//! script that removed or replaced `error` before a module was installed changes nothing. Its own test binary,
//! because a host is set once per process.

use std::sync::atomic::{AtomicUsize, Ordering};

use mlua::{Function, Lua};
use mlua_ir::Host;

#[mlua_ir::module("@test/hostraise")]
pub mod hostraise {
    /// `n` doubled.
    pub fn double(n: u32) -> u32 {
        n * 2
    }

    /// `n` tripled.
    pub fn triple(n: u32) -> u32 {
        n * 3
    }
}

/// The built-in `error`, as it was before any script ran.
struct BuiltIn(Function);

static ASKED: AtomicUsize = AtomicUsize::new(0);

struct Keeping;

impl Host for Keeping {
    fn raise_function(&self, lua: &Lua) -> mlua::Result<Function> {
        ASKED.fetch_add(1, Ordering::SeqCst);
        lua.app_data_ref::<BuiltIn>()
            .map(|kept| kept.0.clone())
            .ok_or_else(|| mlua::Error::runtime("the state kept no `error`"))
    }
}

#[test]
fn the_host_gives_the_error_function_the_wrappers_raise_with() {
    assert!(mlua_ir::set_host(Keeping));
    let lua = Lua::new();
    let kept: Function = lua.globals().get("error").expect("the built-in");
    lua.set_app_data(BuiltIn(kept));
    // a script ran first and took `error` away
    lua.globals().raw_set("error", mlua::Value::Nil).expect("error is gone");
    mlua_ir::install(&lua).expect("the modules install, with no global `error`");
    let outcome: (bool, String, bool, String) = lua
        .load(
            r#"
            local mod = require("@test/hostraise")
            local a, first = pcall(mod.double, "x")
            local b, second = pcall(mod.triple, nil)
            return a, first, b, second
            "#,
        )
        .eval()
        .expect("the script runs");
    assert_eq!(
        outcome,
        (
            false,
            "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got string)".to_owned(),
            false,
            "invalid argument #1 to 'triple' (whole number from 0 to 4294967295 expected, got nil)".to_owned(),
        )
    );
    assert_eq!(ASKED.load(Ordering::SeqCst), 1, "the wrapper is made once for the state, from the host's function");
}
