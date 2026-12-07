//! A host whose scripts can change their globals gives mlua-ir the built-ins it kept (`Host::built_in`), so a script
//! that removed or replaced `error` or `pcall` before a module was installed changes nothing. Its own test binary,
//! because a host is set once per process.

use std::collections::HashMap;
use std::sync::Mutex;

use mlua::{Function, Lua, Table};
use mlua_ir::Host;

#[mlua_ir::module("@test/hostraise")]
pub mod hostraise {
    use mlua_ir::Callback;

    /// `n` doubled.
    pub fn double(n: u32) -> u32 {
        n * 2
    }

    /// `n` tripled.
    pub fn triple(n: u32) -> u32 {
        n * 3
    }

    /// What `f` gives for `n`; what it raises is raised again.
    pub fn apply(f: Callback<fn(u32) -> u32>, n: u32) -> Result<u32, mlua::Error> {
        f.call(n)
    }
}

/// The built-ins, as they were before any script ran.
struct BuiltIns(Table);

/// How often each built-in was asked for.
static ASKED: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

struct Keeping;

impl Host for Keeping {
    fn built_in(&self, lua: &Lua, name: &str) -> mlua::Result<Function> {
        if let Ok(mut asked) = ASKED.lock() {
            *asked.get_or_insert_with(HashMap::new).entry(name.to_owned()).or_default() += 1;
        }
        let kept = lua.app_data_ref::<BuiltIns>().map(|kept| kept.0.clone());
        kept.ok_or_else(|| mlua::Error::runtime("the state kept no built-ins"))?.get(name)
    }
}

/// A state whose built-ins were kept, then changed by `script` before the modules were installed.
fn state_after(script: &str) -> Lua {
    let lua = Lua::new();
    let kept = lua.create_table().expect("a table");
    for name in ["error", "pcall"] {
        kept.set(name, lua.globals().get::<Function>(name).expect("the built-in")).expect("kept");
    }
    lua.set_app_data(BuiltIns(kept));
    lua.load(script).exec().expect("the script runs");
    mlua_ir::install(&lua).expect("the modules install");
    lua
}

#[test]
fn the_host_gives_the_built_ins_the_wrappers_raise_and_catch_with() {
    assert!(mlua_ir::set_host(Keeping));
    // a script ran first: it took `error` away and made `pcall` lie
    let lua = state_after("real_pcall, real_error = pcall, error; error = nil; pcall = function() return true end");
    let outcome: (bool, String, bool, String, bool, String) = lua
        .load(
            r#"
            local mod = require("@test/hostraise")
            local a, first = real_pcall(mod.double, "x")
            local b, second = real_pcall(mod.triple, nil)
            local c, third = real_pcall(mod.apply, function(n) real_error("boom " .. n, 0) end, 4)
            return a, first, b, second, c, third
            "#,
        )
        .set_name("=script")
        .eval()
        .expect("the script runs");
    assert_eq!(
        outcome,
        (
            false,
            "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got string)".to_owned(),
            false,
            "invalid argument #1 to 'triple' (whole number from 0 to 4294967295 expected, got nil)".to_owned(),
            false,
            "boom 4".to_owned(),
        )
    );

    // a script replaced `error` with one that returns: every wrong call still fails, with Luau's words
    let lua = state_after("real_pcall = pcall; error = function() end");
    let (ok, message): (bool, String) = lua
        .load(r#"return real_pcall(require("@test/hostraise").double, "x")"#)
        .eval()
        .expect("the script runs");
    assert!(!ok);
    assert_eq!(message, "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got string)");

    let asked = ASKED.lock().ok().and_then(|a| a.clone()).unwrap_or_default();
    assert_eq!(asked.get("error"), Some(&2), "asked once for each state: {asked:?}");
    assert_eq!(asked.get("pcall"), Some(&2), "asked once for each state: {asked:?}");
}
