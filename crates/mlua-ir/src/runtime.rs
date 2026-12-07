//! The modules a binary links, collected: installed into a Lua state, or read as one [`Ir`].

use std::collections::HashMap;

use mlua::{AnyUserData, Either, Lua, Table, Value};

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
    // raises a name it does not know as a string, as every function mlua-ir makes raises what it refuses
    let require = crate::raise::function(lua, 1, move |lua, args: mlua::MultiValue| {
        let name: String = arg(lua, args.into_iter().next(), "require", 1)?;
        let module = required.get(name.as_str()).cloned();
        let module = module.ok_or_else(|| crate::raise::refuse(format!("no module named \"{name}\"")))?;
        Ok(mlua::MultiValue::from_vec(vec![Value::Table(module)]))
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
/// expected, got nil)`) when it is missing or not a `T`, and when another call is using it (`invalid argument #1 to
/// 'add' (Counter is already in use)`). For an async method, which holds `self` while it waits.
#[doc(hidden)]
pub fn this<T: 'static>(
    _lua: &Lua, // the generated call passes the state; the borrow needs none
    value: Option<Value>,
    function: &str,
    type_name: &str,
) -> mlua::Result<mlua::UserDataRef<T>> {
    match value {
        // The exact type first (`is` refuses a wrapper such as mlua's `Arc<T>` under `userdata-wrappers`, which a
        // borrow would unwrap), then one borrow with no clone. With mlua's `send` and a host that polls outside the
        // engine lock another thread can take the receiver between the two; that borrow error is worded by
        // `not_this` as a receiver that is no longer a `T`, not as one in use.
        Some(Value::UserData(userdata)) if userdata.is::<T>() => {
            #[cfg(test)]
            tests::between_the_check_and_the_borrow(&userdata);
            userdata.borrow::<T>().map_err(|e| not_this(e, &userdata, function, type_name))
        }
        Some(other) => Err(not_userdata(&other, false, function, type_name)),
        None => Err(refused(function, 1, &format!("{type_name} expected, got nil"), true)),
    }
}

/// The `self` of a synchronous method as mlua reads it: borrowed straight from the stack when it is a `T` that no
/// other call holds (the common case, and what mlua's own methods do), and as the value it is otherwise.
#[doc(hidden)]
pub type ThisRef<T> = Either<mlua::UserDataRef<T>, Value>;

/// [`ThisRef`] for a method that takes `&mut self`.
#[doc(hidden)]
pub type ThisMut<T> = Either<mlua::UserDataRefMut<T>, Value>;

/// Runs a synchronous method's body with `self` borrowed. A `self` mlua could not borrow straight away is borrowed
/// in place (a userdata a host made inside `Lua::scope`), or refused as Luau words a refused argument: missing
/// (`missing argument #1 to 'add' (Counter expected)`; a `nil` with nothing after it reads the same, as mlua
/// cannot tell the two apart), of another type (`invalid argument #1 to 'add' (Counter expected, got Bag)`), or in
/// use by another call (`invalid argument #1 to 'add' (Counter is already in use)`). `nothing_follows` says no
/// argument came after it.
#[doc(hidden)]
pub fn with_this<T: 'static, R>(
    this: ThisRef<T>,
    nothing_follows: bool,
    function: &str,
    type_name: &str,
    body: impl FnOnce(&T) -> mlua::Result<R>,
) -> mlua::Result<R> {
    match this {
        Either::Left(this) => body(&this),
        Either::Right(Value::UserData(this)) => {
            this.borrow_scoped::<T, _>(body).map_err(|e| not_this(e, &this, function, type_name))?
        }
        Either::Right(other) => Err(not_userdata(&other, nothing_follows, function, type_name)),
    }
}

/// [`with_this`] for a method that takes `&mut self`.
#[doc(hidden)]
pub fn with_this_mut<T: 'static, R>(
    this: ThisMut<T>,
    nothing_follows: bool,
    function: &str,
    type_name: &str,
    body: impl FnOnce(&mut T) -> mlua::Result<R>,
) -> mlua::Result<R> {
    match this {
        Either::Left(mut this) => body(&mut this),
        Either::Right(Value::UserData(this)) => {
            this.borrow_mut_scoped::<T, _>(body).map_err(|e| not_this(e, &this, function, type_name))?
        }
        Either::Right(other) => Err(not_userdata(&other, nothing_follows, function, type_name)),
    }
}

/// A `self` that is not a userdata at all.
fn not_userdata(value: &Value, nothing_follows: bool, function: &str, type_name: &str) -> mlua::Error {
    if value.is_nil() && nothing_follows {
        refused(function, 1, &format!("{type_name} expected, got nil"), true)
    } else {
        refused(function, 1, &crate::convert::expected(type_name, value), false)
    }
}

/// Why a userdata could not be borrowed as `self`, as Luau words a refused argument: it is another type (or one a
/// scope has ended), or another call is using it.
fn not_this(error: mlua::Error, this: &AnyUserData, function: &str, type_name: &str) -> mlua::Error {
    match error {
        mlua::Error::UserDataTypeMismatch | mlua::Error::UserDataDestructed => {
            refused(function, 1, &crate::convert::expected(type_name, &Value::UserData(this.clone())), false)
        }
        other => in_use(other, function, type_name),
    }
}

/// A `self` that could not be borrowed because another call is using it, as Luau words a refused argument.
///
/// Only a borrow conflict is worded so. Any other error (one neither a type nor a destruction, which [`not_this`]
/// words first) is passed on as it was, not worded as "in use".
fn in_use(error: mlua::Error, function: &str, type_name: &str) -> mlua::Error {
    match error {
        mlua::Error::UserDataBorrowError | mlua::Error::UserDataBorrowMutError => {
            refused(function, 1, &format!("{type_name} is already in use"), false)
        }
        other => other,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_borrow_conflict_is_worded_as_in_use() {
        let worded = in_use(mlua::Error::UserDataBorrowMutError, "add", "Counter").to_string();
        assert!(worded.contains("invalid argument #1 to 'add' (Counter is already in use)"), "{worded}");
        let worded = in_use(mlua::Error::UserDataBorrowError, "add", "Counter").to_string();
        assert!(worded.contains("Counter is already in use"), "{worded}");
        // A receiver another thread took between the type check and the borrow is passed on, not called in use.
        assert!(matches!(in_use(mlua::Error::UserDataDestructed, "add", "Counter"), mlua::Error::UserDataDestructed));
    }

    struct Counter;

    fn this_of(lua: &Lua, userdata: &AnyUserData) -> String {
        match this::<Counter>(lua, Some(Value::UserData(userdata.clone())), "add", "Counter") {
            Ok(_) => "borrowed".to_string(),
            Err(error) => error.to_string(),
        }
    }

    thread_local! {
        static BETWEEN: std::cell::Cell<Option<fn(&AnyUserData)>> = const { std::cell::Cell::new(None) };
    }

    /// What a test does to the receiver after `this()` has checked its type and before it borrows it: where another
    /// thread could take it under mlua's `send`.
    pub(super) fn between_the_check_and_the_borrow(userdata: &AnyUserData) {
        if let Some(act) = BETWEEN.with(|between| between.take()) {
            act(userdata);
        }
    }

    #[test]
    fn a_receiver_taken_between_the_check_and_the_borrow_is_refused_as_not_a_t() {
        let lua = Lua::new();
        let counter = lua.create_any_userdata(Counter).unwrap();
        BETWEEN.with(|between| between.set(Some(|userdata| {
            let _: Counter = userdata.take().unwrap();
        })));
        let worded = this_of(&lua, &counter);
        assert!(worded.contains("invalid argument #1 to 'add' (Counter expected"), "{worded}");
        assert!(!worded.contains("in use"), "{worded}");
    }

    #[test]
    fn a_receiver_is_borrowed_or_refused() {
        let lua = Lua::new();
        let counter = lua.create_any_userdata(Counter).unwrap();
        assert_eq!(this_of(&lua, &counter), "borrowed");

        // Held by another call.
        let held = counter.borrow_mut::<Counter>().unwrap();
        assert!(this_of(&lua, &counter).contains("invalid argument #1 to 'add' (Counter is already in use)"));
        drop(held);

        // Another type.
        let other = lua.create_any_userdata(1_u8).unwrap();
        let worded = this_of(&lua, &other);
        assert!(worded.contains("invalid argument #1 to 'add' (Counter expected"), "{worded}");

        // Taken (as by another thread between a check and a borrow): refused as no longer a `Counter`, not as in use.
        counter.take::<Counter>().unwrap();
        let worded = this_of(&lua, &counter);
        assert!(worded.contains("invalid argument #1 to 'add' (Counter expected"), "{worded}");
    }
}
