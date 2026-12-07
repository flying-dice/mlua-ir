//! The modules a binary links, collected: installed into a Lua state, or read as one [`Ir`].

use std::collections::HashMap;

use mlua::{Lua, Table, Value};

use crate::convert::FromLuaArg;
use crate::ir::{Ir, Module, ModuleKind, Param};
use crate::registry::Registry;
use crate::shape::Shape;

/// What `#[module]` submits for each module.
pub struct ModuleEntry {
    pub name: &'static str,
    pub kind: ModuleKind,
    pub describe: fn(&mut Registry) -> Module,
    pub install: fn(&Lua) -> mlua::Result<Table>,
}

inventory::collect!(ModuleEntry);

/// Every module this binary links, by name: for a host that puts them into its own `require`. Call a module's
/// `install` for its table; a [`ModuleKind::Globals`] module's table holds the globals to set.
pub fn modules() -> Vec<&'static ModuleEntry> {
    let mut entries: Vec<&ModuleEntry> = inventory::iter::<ModuleEntry>.into_iter().collect();
    entries.sort_by_key(|e| e.name);
    entries
}

/// The whole surface as IR: every module this binary links, and every type they reach.
pub fn schema(version: &str) -> Ir {
    let mut reg = Registry::new();
    let modules = modules().into_iter().map(|e| (e.describe)(&mut reg)).collect();
    let mut types = reg.into_types();
    types.sort_by(|a, b| a.name.cmp(&b.name));
    Ir { version: version.to_owned(), modules, types }
}

/// Installs every module: globals into the globals, the rest behind `require("<name>")`.
pub fn install(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    let mut required: HashMap<&'static str, Table> = HashMap::new();
    for entry in modules() {
        let table = (entry.install)(lua)?;
        match entry.kind {
            ModuleKind::Globals => {
                for pair in table.pairs::<Value, Value>() {
                    let (key, value) = pair?;
                    globals.raw_set(key, value)?;
                }
            }
            ModuleKind::Require => {
                required.insert(entry.name, table);
            }
        }
    }
    let require = lua.create_function(move |_, name: String| {
        required
            .get(name.as_str())
            .cloned()
            .ok_or_else(|| mlua::Error::runtime(format!("no module named \"{name}\"")))
    })?;
    globals.raw_set("require", require)?;
    Ok(())
}

/// The refusal of argument `index` of the function `function`, worded as Luau words it (`luaL_typeerror`): `invalid
/// argument #2 to 'pad' (whole number from 0 to 4294967295 expected, got -1)`, or, when the script passed nothing,
/// `missing argument #2 to 'pad' (whole number from 0 to 4294967295 expected)`.
fn refused(function: &str, index: usize, reason: &str, absent: bool) -> mlua::Error {
    // what a script that passed nothing is told: every way it could have been right was "expected, got nil"
    let wanted: Option<Vec<&str>> = absent.then(|| reason.split("; or ").map(|r| r.strip_suffix(", got nil")).collect()).flatten();
    match wanted {
        Some(what) => crate::raise::refuse(format!("missing argument #{index} to '{function}' ({})", what.join("; or "))),
        None => crate::raise::refuse(format!("invalid argument #{index} to '{function}' ({reason})")),
    }
}

/// Reads argument `index` of the function `function` (its name without the module: `pad`); a value the declarations
/// would refuse is refused as Luau words it, and raised as a string.
pub fn arg<T: FromLuaArg>(lua: &Lua, value: Option<Value>, function: &str, index: usize) -> mlua::Result<T> {
    let absent = value.is_none();
    T::from_lua_arg(value.unwrap_or(Value::Nil), lua).map_err(|reason| refused(function, index, &reason, absent))
}

/// The `self` of a method, the first argument: refused as Luau words it (`invalid argument #1 to 'add' (Counter
/// expected, got nil)`) when it is missing or not a `T`. A `T` that is borrowed elsewhere is mlua's error.
#[doc(hidden)]
pub fn this<T: 'static>(
    lua: &Lua,
    value: Option<Value>,
    function: &str,
    type_name: &str,
) -> mlua::Result<mlua::UserDataRef<T>> {
    self_arg(&value, function, type_name, |ud| ud.is::<T>())?;
    mlua::FromLua::from_lua(value.unwrap_or(Value::Nil), lua)
}

/// [`this`] for a method that takes `&mut self`.
#[doc(hidden)]
pub fn this_mut<T: 'static>(
    lua: &Lua,
    value: Option<Value>,
    function: &str,
    type_name: &str,
) -> mlua::Result<mlua::UserDataRefMut<T>> {
    self_arg(&value, function, type_name, |ud| ud.is::<T>())?;
    mlua::FromLua::from_lua(value.unwrap_or(Value::Nil), lua)
}

fn self_arg(
    value: &Option<Value>,
    function: &str,
    type_name: &str,
    is_it: impl Fn(&mlua::AnyUserData) -> bool,
) -> mlua::Result<()> {
    match value {
        Some(Value::UserData(ud)) if is_it(ud) => Ok(()),
        Some(other) => Err(refused(function, 1, &crate::convert::expected(type_name, other), false)),
        None => Err(refused(function, 1, &format!("{type_name} expected, got nil"), true)),
    }
}

/// Refuses arguments past the last parameter (Lua would drop them silently). The function takes `taken`
/// parameters, the first of them argument `first` (2 for a method: `self` is 1).
pub fn no_more_args(rest: impl Iterator<Item = Value>, function: &str, taken: usize, first: usize) -> mlua::Result<()> {
    let extra = rest.count();
    if extra == 0 {
        return Ok(());
    }
    Err(crate::raise::refuse(format!(
        "invalid argument #{} to '{function}' (too many arguments: it takes {taken})",
        taken + first
    )))
}

/// A parameter's IR; `callback_names` are the names a `Callback<fn(name: T) -> R>` parameter's signature gives.
pub fn param<T: Shape>(reg: &mut Registry, name: &str, callback_names: &[&str]) -> Param {
    let mut ty = T::input_shape(reg);
    crate::callback::name_params(&mut ty, callback_names);
    Param { name: name.to_owned(), ty, optional: T::OPTIONAL_PARAM, variadic: T::VARIADIC }
}

/// Reads every remaining argument as the variadic last parameter of `function`, starting at `index`. `nil`s are
/// kept: `f(1, nil)` passes two, which a list cannot carry.
pub fn rest<T: FromLuaArg>(
    lua: &Lua,
    rest: impl Iterator<Item = Value>,
    function: &str,
    index: usize,
) -> mlua::Result<crate::Variadic<T>> {
    rest.enumerate()
        .map(|(i, value)| {
            T::from_lua_arg(value, lua).map_err(|reason| refused(function, index + i, &reason, false))
        })
        .collect::<mlua::Result<Vec<T>>>()
        .map(crate::Variadic)
}

/// Collapses a `///` doc into the IR's text: `None` when there is none.
pub fn doc(lines: &[&str]) -> Option<String> {
    let text = lines.iter().map(|l| l.strip_prefix(' ').unwrap_or(l)).collect::<Vec<_>>().join("\n");
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
