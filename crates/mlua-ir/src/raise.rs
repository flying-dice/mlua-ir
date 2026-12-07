//! How a call raises: wrong usage as a plain string, an error a module raises as a table, and what a script's own
//! function raised as it was.
//!
//! mlua turns an error a Rust function returns into an error *object* (a userdata): a script's `pcall` would catch
//! that, never a string and never the table [`Raise`](crate::Raise) promises. A Lua function can raise either
//! (`error(value, level)`), so every function mlua-ir makes is wrapped in a few lines of Luau that do it. The Rust
//! function returns its results as they are; a call that fails returns a mark only mlua-ir makes ([`failed`]), the
//! value to raise, and whether the caller's position goes in front of it.
//!
//! - **Wrong usage** (an argument that is not what the declarations say, one too many, a `self` that another call is
//!   using) is a [`Refusal`]: raised as a string worded the way Luau and Lute word theirs, `invalid argument #1 to
//!   'read' (string expected, got nil)`, after the position of the script that made the call (`main.luau:3: `), as
//!   `luaL_error` adds it.
//! - **A raised error** (`Result<T, Raise<E>>`) is raised as the table a returned `E` is: `{ kind, message, op,
//!   .. }` whose `tostring` is a plain sentence.
//! - **What a script's function raised** while Rust called it ([`Callback::call`](crate::Callback::call)) is raised
//!   again unchanged: the same string, the same table. Nothing the script wrote runs on the way (its `__tostring`
//!   is not read), and the registry lets go of the value once it is raised again: it is collected when the script
//!   lets go of it too. A value the module drops instead waits in the registry until the next registry value takes
//!   its slot, or until a callback's error is raised again.
//!
//! Anything else (an error from the engine, from a host) passes through as it always did: as mlua's error object.
//!
//! # What a script can see of the wrapper
//!
//! The wrapper is compiled with no debug information, in a chunk named `=[C]`, so it reads like a C function: a
//! traceback shows `[C]` with no line, `debug.info(f, "s")` is `[C]`, and `error(message, level)` that lands on it
//! adds no position. It is still a frame: a level counted from inside a callback that a native function called is
//! one higher than it would be in Luau's own built-ins, and `debug.info(f, "l")` is a line number, not `-1`.

use std::ffi::c_void;
use std::fmt;

use mlua::chunk::Compiler;
use mlua::{FromLuaMulti, Function, LightUserData, Lua, MultiValue, RegistryKey, Table, Value};

use crate::error::RaisedError;

/// A script's wrong usage: raised as a string by the wrapper of the function that found it.
#[derive(Debug)]
pub(crate) struct Refusal(pub String);

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refusal {}

/// The error that raises `message` as a string, with the position of the call.
pub(crate) fn refuse(message: String) -> mlua::Error {
    mlua::Error::external(Refusal(message))
}

/// What a script's own function raised, on its way through Rust: kept in the registry, raised again unchanged. Its
/// text is for a host that prints the error ([`describe`]).
///
/// A dropped [`RegistryKey`] only queues its slot: the value stays in the registry until the slot is taken again or
/// the registry is told to let go (`expire_registry_values`). [`failure`] lets go once it has the value, inside the
/// call: nothing lets go when a [`Callback`](crate::Callback) is dropped, which the collector can do, and the
/// collector may not call into the state.
#[derive(Debug)]
pub(crate) struct ScriptRaised {
    value: RegistryKey,
    text: String,
}

impl fmt::Display for ScriptRaised {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for ScriptRaised {}

/// The error a script's function raised `value` with, to raise again unchanged. An mlua error object (a Rust
/// function the script called failed) stays that error.
fn script_raised(lua: &Lua, value: Value) -> mlua::Error {
    if let Value::Error(error) = value {
        return *error;
    }
    let text = describe(&value);
    match lua.create_registry_value(value) {
        Ok(value) => mlua::Error::external(ScriptRaised { value, text }),
        // Unreachable short of the state running out of memory: a registry slot is all this takes.
        Err(error) => error,
    }
}

/// What a host is told of a value a script raised: a string's text, a number's, `nil`'s or a boolean's, else the
/// value's type and address, as `tostring` writes a value with no `__tostring`. Never the value's own `__tostring`:
/// that is the script's code, which could change the value before it is raised again, or raise.
fn describe(value: &Value) -> String {
    match value {
        Value::String(s) => s.to_string_lossy(),
        Value::Table(_) | Value::Function(_) | Value::Thread(_) | Value::UserData(_) | Value::Buffer(_) | Value::Other(_) => {
            format!("{}: {:p}", value.type_name(), value.to_pointer())
        }
        // nil, a boolean, a number, a vector, a light userdata: written by mlua, no metamethod is read
        plain => plain.to_string().unwrap_or_default(),
    }
}

/// The mark a failed call returns first: a light userdata at an address only mlua-ir has, so no value a function
/// returns can be mistaken for it, and no script can make it.
static FAILED: u8 = 0;

fn failed() -> Value {
    Value::LightUserData(LightUserData(std::ptr::addr_of!(FAILED).cast_mut().cast::<c_void>()))
}

/// The Luau that wraps a native function with `results` results. It is given `error` and the mark when it is
/// loaded, so it reads no global, and makes one frame: `error(value, 2)` puts the position of the code that called
/// the wrapper in front of a string (nothing is added when the caller is not Luau code, as in `pcall(f)`), and
/// `error(value, 0)` raises a value as it is. The number of results is fixed, so a call returns exactly as many
/// values as it did without the wrapper.
fn source(results: usize) -> String {
    let names: Vec<String> = (1..=results.max(3)).map(|i| format!("r{i}")).collect();
    format!(
        "local error, failed = ...
return function(native)
    return function(...)
        local {all} = native(...)
        if r1 == failed then
            error(r2, if r3 then 2 else 0)
        end
        return {returned}
    end
end
",
        all = names.join(", "),
        returned = names[..results].join(", "),
    )
}

/// Where an engine keeps what it raises with, in its registry: a table of the built-in `error` and `pcall` and of a
/// wrapper factory for each number of results. In the registry, which no script reaches, and not in the app data,
/// which cannot take a value while a host holds some of its own (an `AppDataRef`).
const RAISING: &str = "mlua-ir raising";

/// The engine's [`RAISING`] table, made the first time from the built-ins the host gives
/// ([`Host::built_in`](crate::Host::built_in)) and kept for as long as the engine lives.
fn raising_state(lua: &Lua) -> mlua::Result<Table> {
    if let Some(state) = lua.named_registry_value::<Option<Table>>(RAISING)? {
        return Ok(state);
    }
    let state = lua.create_table()?;
    state.raw_set("error", crate::host::built_in(lua, "error")?)?;
    state.raw_set("pcall", crate::host::built_in(lua, "pcall")?)?;
    lua.set_named_registry_value(RAISING, &state)?;
    Ok(state)
}

/// The built-in `pcall` of [`RAISING`], also kept in the app data, which is faster to read, once the app data can
/// take it.
struct Pcall(Function);

fn kept_pcall(lua: &Lua) -> mlua::Result<Function> {
    if let Some(kept) = lua.app_data_ref::<Pcall>() {
        return Ok(kept.0.clone());
    }
    let pcall: Function = raising_state(lua)?.raw_get("pcall")?;
    // only a copy: while a host holds some of the app data, the next call reads the registry again
    let _ = lua.try_set_app_data(Pcall(pcall.clone()));
    Ok(pcall)
}

/// Wraps a native function with `results` results (one that reports a failure with [`finish`]) so that it raises
/// what it reports.
pub(crate) fn raising(lua: &Lua, native: Function, results: usize) -> mlua::Result<Function> {
    let state = raising_state(lua)?;
    let factory = match state.raw_get::<Option<Function>>(results)? {
        Some(factory) => factory,
        None => {
            let factory: Function = lua
                .load(source(results))
                .set_name("=[C]")
                .set_compiler(Compiler::new().set_debug_level(0))
                .set_environment(lua.create_table()?)
                .call((state.raw_get::<Function>("error")?, failed()))?;
            state.raw_set(results, &factory)?;
            factory
        }
    };
    factory.call(native)
}

/// The values a native function gives its wrapper: the results as they are, or, when the call failed with what the
/// wrapper raises, the mark, the value and whether the caller's position goes in front.
#[inline]
pub(crate) fn finish(lua: &Lua, result: mlua::Result<MultiValue>) -> mlua::Result<MultiValue> {
    match result {
        Ok(values) => Ok(values),
        Err(error) => failure(lua, error),
    }
}

fn failure(lua: &Lua, error: mlua::Error) -> mlua::Result<MultiValue> {
    let (raised, positioned) = if let Some(Refusal(message)) = error.downcast_ref::<Refusal>() {
        (Value::String(lua.create_string(message)?), true)
    } else if let Some(raised) = error.downcast_ref::<RaisedError>() {
        (raised.table(lua)?, false)
    } else if let Some(ScriptRaised { value, .. }) = error.downcast_ref::<ScriptRaised>() {
        let value = lua.registry_value::<Value>(value)?;
        // the slot is let go of now, not when another value takes it: the value lives as long as the script keeps it
        drop(error);
        lua.expire_registry_values();
        (value, false)
    } else {
        return Err(error);
    };
    Ok(MultiValue::from_vec(vec![failed(), raised, Value::Boolean(positioned)]))
}

/// A Lua function for `f`, the way mlua-ir makes every function a script calls: `f` reads the arguments (as mlua
/// reads an `A`: the values, or a method's `self` and then the values) and returns `results` results, or fails with
/// what [`finish`] reports.
#[doc(hidden)]
pub fn function<A, F>(lua: &Lua, results: usize, f: F) -> mlua::Result<Function>
where
    A: FromLuaMulti,
    F: Fn(&Lua, A) -> mlua::Result<MultiValue> + mlua::MaybeSend + 'static,
{
    let native = lua.create_function(move |lua, args: A| finish(lua, f(lua, args)))?;
    raising(lua, native, results)
}

/// Calls a script's function with `args` through the built-in `pcall`, and returns its first result. What it raises
/// comes back as the error that raises it again unchanged (a string stays that string, a table that table).
pub(crate) fn call_script(lua: &Lua, function: &Function, args: Vec<Value>) -> mlua::Result<Value> {
    let pcall = kept_pcall(lua)?;
    let mut call = Vec::with_capacity(args.len() + 1);
    call.push(Value::Function(function.clone()));
    call.extend(args);
    let mut outcome: MultiValue = pcall.call(MultiValue::from_vec(call))?;
    match outcome.pop_front() {
        Some(Value::Boolean(true)) => Ok(outcome.pop_front().unwrap_or(Value::Nil)),
        Some(Value::Boolean(false)) => Err(script_raised(lua, outcome.pop_front().unwrap_or(Value::Nil))),
        // Never with the built-in `pcall`, which always answers its status first: only a C function with no name
        // that a host put in its place (see `host::global_built_in`).
        _ => Err(mlua::Error::runtime("`pcall` answered no status")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wrapper_returns_exactly_the_results_it_was_made_for() {
        assert!(source(0).contains("local r1, r2, r3 = native(...)") && source(0).contains("return \n"));
        assert!(source(1).contains("return r1\n"));
        assert!(source(4).contains("local r1, r2, r3, r4 = native(...)") && source(4).contains("return r1, r2, r3, r4\n"));
    }

    #[test]
    fn a_refusal_and_a_raised_value_read_as_their_text() {
        let refusal = Refusal("invalid argument #1 to 'f' (string expected, got nil)".into());
        assert_eq!(refusal.to_string(), "invalid argument #1 to 'f' (string expected, got nil)");
        let lua = Lua::new();
        let table = lua.create_table().expect("a table");
        let error = script_raised(&lua, Value::Table(table));
        assert!(error.to_string().starts_with("table: "), "{error}");
        assert_eq!(script_raised(&lua, Value::Boolean(false)).to_string(), "false");
        let kept = script_raised(&lua, Value::Error(Box::new(mlua::Error::runtime("from Rust"))));
        assert!(matches!(kept, mlua::Error::RuntimeError(ref m) if m == "from Rust"), "{kept}");
    }

    #[test]
    fn a_raised_value_is_described_without_running_the_script_s_code() {
        let lua = Lua::new();
        let values: (Value, Value, Value, Value, Value) = lua
            .load(
                r#"
                local loud = { __tostring = function() error("tostring ran") end }
                local proxy = newproxy(true)
                getmetatable(proxy).__tostring = loud.__tostring
                return setmetatable({}, loud), function() end, coroutine.create(function() end), proxy, buffer.create(1)
                "#,
            )
            .eval()
            .expect("the values");
        let (table, function, thread, userdata, buffer) = values;
        for (value, kind) in [(table, "table"), (function, "function"), (thread, "thread"), (userdata, "userdata"), (buffer, "buffer")] {
            let text = describe(&value);
            assert_eq!(text, format!("{kind}: {:p}", value.to_pointer()));
        }
        assert_eq!(describe(&Value::String(lua.create_string(b"bo\xffom").expect("a string"))), "bo\u{fffd}om");
        assert_eq!(describe(&Value::Integer(3)), "3");
        assert_eq!(describe(&Value::Number(1.5)), "1.5");
        assert_eq!(describe(&Value::Nil), "nil");
        assert_eq!(describe(&Value::Boolean(true)), "true");
    }
}
