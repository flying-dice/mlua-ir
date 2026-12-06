//! A host makes every async function and method (`Host::async_function`). Here it makes them against a copy of the
//! built-ins kept before any script ran, so a script that shadows `coroutine` first breaks neither. Its own test
//! binary, because a host is set once per process; `async_without_host.rs` shows what happens without one.

use std::sync::Mutex;

use mlua::{Function, Lua, Table, Value};
use mlua_ir::{AsyncFn, Call, Host};

static MADE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The built-ins as the state was made: a read-only copy, each library copied too.
struct BuiltIns(Table);

fn keep_built_ins(lua: &Lua) -> mlua::Result<()> {
    let copy = lua.create_table()?;
    for pair in lua.globals().pairs::<Value, Value>() {
        let (name, value) = pair?;
        let value = match value {
            Value::Table(library) => {
                let own = lua.create_table()?;
                for entry in library.pairs::<Value, Value>() {
                    let (key, value) = entry?;
                    own.raw_set(key, value)?;
                }
                own.set_readonly(true);
                Value::Table(own)
            }
            other => other,
        };
        copy.raw_set(name, value)?;
    }
    copy.set_readonly(true);
    lua.set_app_data(BuiltIns(copy));
    Ok(())
}

struct OnBuiltIns;

impl Host for OnBuiltIns {
    fn async_function(&self, lua: &Lua, call: &Call, f: AsyncFn) -> mlua::Result<Function> {
        MADE.lock().expect("made").push(call.op.to_owned());
        let Some(built_ins) = lua.app_data_ref::<BuiltIns>().map(|b| b.0.clone()) else {
            return lua.create_async_function(f);
        };
        let script = lua.globals();
        lua.set_globals(built_ins)?;
        let made = lua.create_async_function(f);
        lua.set_globals(script)?;
        made
    }
}

#[tokio::test]
async fn a_host_makes_async_functions_and_methods_on_the_built_ins_a_script_cannot_shadow() {
    assert!(mlua_ir::set_host(OnBuiltIns));
    let lua = Lua::new();
    keep_built_ins(&lua).expect("a copy of the built-ins");
    // the script shadows `coroutine` before any module is installed and before any userdata reaches it
    lua.load("coroutine = {}").exec().expect("the script shadows coroutine");
    mlua_ir::install(&lua).expect("the modules install: their async functions are made by the host");
    mlua_ir_demo::run(
        &lua,
        "shadowed",
        r#"
        assert(next(coroutine) == nil, "the script's own coroutine table")
        local task = require("std:task")
        assert(task.sleep(1) == 1)
        local clock = task.Clock.new()
        assert(clock:wait(1) == 1)
        local blob = require("std:blob")
        assert(blob.global_type_later("print") == "function")
        assert(blob.Label.new("x"):text_later() == "x")
        local events = require("std:events")
        local tick, err = events.count_to(2):next()
        assert(err == nil and tick.n == 1)
        local seen = 0
        for tick in events.count_to(3):items() do seen += tick.n end
        assert(seen == 6)
        "#,
    )
    .await
    .expect("async functions and methods run with coroutine shadowed");
    let made = MADE.lock().expect("made").clone();
    for expected in [
        "std:task.sleep",
        "std:task.Clock:wait",
        "std:blob.global_type_later",
        "std:blob.Label:text_later",
        // a stream's reads too: `next` when the stream type's first value reaches the script, an `items` iterator
        // each time the script asks for one
        "Stream:next",
        "Stream:items",
    ] {
        assert!(made.iter().any(|m| m == expected), "the host made {expected}: {made:?}");
    }
}
