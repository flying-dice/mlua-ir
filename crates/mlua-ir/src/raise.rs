//! How a call raises: wrong usage as a plain string, an error a module raises as a table.
//!
//! mlua turns an error a Rust function returns into an error *object* (a userdata): a script's `pcall` would catch
//! that, never a string and never the table [`Raise`](crate::Raise) promises. A Lua function can raise either
//! (`error(value, level)`), so every function mlua-ir makes is wrapped in a small Luau function that does it. The
//! Rust function reports its outcome as its first value: `true` and then its results, or `false` and the value to
//! raise.
//!
//! - **Wrong usage** (an argument that is not what the declarations say, one too many) is a [`Refusal`]: raised as a
//!   string worded the way Luau and Lute word theirs, `invalid argument #1 to 'read' (string expected, got nil)`,
//!   after the position of the script that made the call (`main.luau:3: `), as `luaL_error` adds it.
//! - **A raised error** (`Result<T, Raise<E>>`) is raised as the table a returned `E` is: `{ kind, message, op,
//!   .. }` whose `tostring` is a plain sentence.
//!
//! Anything else (an error from Lua itself, from the engine) passes through as it always did.

use std::fmt;

use mlua::{Function, Lua, MultiValue, Value};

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

/// Luau that wraps a native function: calls it and either returns its results or raises what it reports. It takes
/// the function that raises (`error`) as an argument, so it reads no global. `error(message, 3)` puts the position
/// of the code that called the wrapper in front of a string: `finish` is level 1, the wrapper 2, its caller 3
/// (nothing is added when the caller is not Luau code, as in `pcall(f)`, and a table is raised as it is).
const SOURCE: &str = r"
return function(error)
    local function finish(ok, ...)
        if ok then
            return ...
        end
        error((...), 3)
    end
    return function(native)
        return function(...)
            return finish(native(...))
        end
    end
end
";

/// The wrapper factory of an engine, made once from the engine's own `error`.
struct Wrapper(Function);

fn wrapper(lua: &Lua) -> mlua::Result<Function> {
    if let Some(wrapper) = lua.app_data_ref::<Wrapper>() {
        return Ok(wrapper.0.clone());
    }
    let error = crate::host::raise_function(lua)?;
    let make: Function = lua.load(SOURCE).set_name("=mlua-ir").set_environment(lua.create_table()?).eval()?;
    let wrapper: Function = make.call(error)?;
    // Kept for the next function, unless the engine's app data is borrowed now: then it is made again next time.
    let _ = lua.try_set_app_data(Wrapper(wrapper.clone()));
    Ok(wrapper)
}

/// Wraps a native function (one that reports its outcome with [`finish`]) so that it raises what it reports.
pub(crate) fn raising(lua: &Lua, native: Function) -> mlua::Result<Function> {
    wrapper(lua)?.call(native)
}

/// The outcome of a call, as the wrapper reads it: `true` and the results, or `false` and what to raise.
pub(crate) fn finish(lua: &Lua, result: mlua::Result<MultiValue>) -> mlua::Result<MultiValue> {
    let error = match result {
        Ok(mut values) => {
            values.push_front(Value::Boolean(true));
            return Ok(values);
        }
        Err(error) => error,
    };
    let raised = if let Some(Refusal(message)) = error.downcast_ref::<Refusal>() {
        Value::String(lua.create_string(message)?)
    } else if let Some(raised) = error.downcast_ref::<RaisedError>() {
        raised.table(lua)?
    } else {
        return Err(error);
    };
    Ok(MultiValue::from_iter([Value::Boolean(false), raised]))
}

/// A Lua function for `f`, the way mlua-ir makes every function a script calls: `f` reads the arguments and returns
/// the results, or fails with what [`finish`] reports.
#[doc(hidden)]
pub fn function<F>(lua: &Lua, f: F) -> mlua::Result<Function>
where
    F: Fn(&Lua, MultiValue) -> mlua::Result<MultiValue> + mlua::MaybeSend + 'static,
{
    let native = lua.create_function(move |lua, args: MultiValue| finish(lua, f(lua, args)))?;
    raising(lua, native)
}
