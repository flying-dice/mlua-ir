//! Why `Host::async_function` exists: without a host, mlua makes an async function's wrapper with the
//! `coroutine.yield` it finds in the globals at that moment, so a script that shadows `coroutine` before a module is
//! installed, or before a userdata type's first value reaches it, breaks its async functions and methods. This is
//! mlua's behaviour (0.12.2, 0.12.3); if it starts passing, mlua no longer reads the live globals.

use mlua::Lua;

fn shadowed() -> Lua {
    let lua = Lua::new();
    lua.load("coroutine = {}").exec().expect("the script shadows coroutine");
    lua
}

#[test]
fn without_a_host_a_module_installed_after_coroutine_is_shadowed_fails() {
    let err = mlua_ir::install(&shadowed()).expect_err("mlua reads coroutine.yield from the script's globals");
    assert!(err.to_string().contains("error converting Lua nil to function"), "{err}");
}

#[tokio::test]
async fn without_a_host_an_async_method_first_reached_after_coroutine_is_shadowed_fails() {
    let lua = Lua::new();
    mlua_ir::install(&lua).expect("the modules install before the script runs");
    let err = mlua_ir_demo::run(&lua, "shadowed", r#"coroutine = {}; require("std:task").Clock.new()"#)
        .await
        .expect_err("the userdata's metatable, async methods included, is made at its first value");
    assert!(err.to_string().contains("error converting Lua nil to function"), "{err}");
}
