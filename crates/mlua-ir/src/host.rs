//! [`Host`]: how an embedding program takes part in every call a script makes into a module.
//!
//! Without a host a call is a plain mlua call. A host, set once with [`set_host`], is asked about each call
//! ([`Call`]): to open a tracing span around a synchronous one ([`Host::enter`]) and to run the body of an async
//! one under its own rules ([`Host::wrap`]: a scheduler's turn, a timeout, a span). It sees functions, statics and
//! userdata methods alike. It also builds the Lua function of every async function, static and method, a
//! [`Stream`](crate::Stream)'s `next` and its `items` iterators included ([`Host::async_function`]), because how that
//! function is made depends on the host's Lua state. mlua-ir makes no async function any other way.
//!
//! A function or method can hand the host an opaque hint with `#[host("...")]`; mlua-ir never reads it.
//!
//! # Why the host builds async functions
//!
//! mlua (0.12.2 and 0.12.3) makes an async function's Lua wrapper by reading `coroutine.yield` from the globals at
//! the moment it is made (`RawLua::create_async_callback`: `lua.globals().get("coroutine").get("yield")`), and keeps
//! that function. A module's async functions are made when it is installed; a userdata type's async methods when
//! its first value reaches a script. So a script that shadows `coroutine` first (`coroutine = {}`, or a `yield` of
//! its own) breaks them ("error converting Lua nil to function") or takes them over. A host whose scripts can touch
//! their globals keeps a copy of the built-ins as they were before any script ran, and makes the function with that
//! copy as the globals, putting the script's back afterwards (see [`Host::async_function`]). That mlua reads the
//! live globals is mlua's behaviour, worth reporting upstream: it could keep `coroutine.yield` from when the state
//! was made.

use std::any::Any;
use std::future::Future;
use std::sync::{Arc, OnceLock};

use mlua::{Function, Lua, MultiValue};

use crate::MaybeSend;

/// What a host is told of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    /// The module (`std:time`); `None` for a global.
    pub module: Option<&'static str>,
    /// The function (`sleep`); for a static or a method, the type first (`Duration.from_secs`).
    pub name: &'static str,
    /// The call as errors name it: `std:time.sleep`, `std:time.Duration:plus`.
    pub op: &'static str,
    /// What `#[host("...")]` said, uninterpreted.
    pub hint: Option<&'static str>,
}

/// A value a call's body produced, type-erased on its way through the host.
#[cfg(feature = "send")]
pub type Erased = Box<dyn Any + Send>;
#[cfg(not(feature = "send"))]
pub type Erased = Box<dyn Any>;

/// An async call's body.
#[cfg(feature = "send")]
pub type Body = futures::future::BoxFuture<'static, mlua::Result<Erased>>;
#[cfg(not(feature = "send"))]
pub type Body = futures::future::LocalBoxFuture<'static, mlua::Result<Erased>>;

/// What an async function gives mlua for each call: the future of its results.
#[cfg(feature = "send")]
pub type AsyncReturn = futures::future::BoxFuture<'static, mlua::Result<MultiValue>>;
#[cfg(not(feature = "send"))]
pub type AsyncReturn = futures::future::LocalBoxFuture<'static, mlua::Result<MultiValue>>;

/// An async function, static or method as mlua-ir wrote it, before it is a Lua function: given the state and the
/// script's arguments (a method's `self` first), it reads them, runs the body through [`Host::wrap`] and returns
/// the results. Callable as an mlua async function: `lua.create_async_function(f)`.
#[cfg(feature = "send")]
pub type AsyncFn = Box<dyn Fn(Lua, MultiValue) -> AsyncReturn + Send + 'static>;
#[cfg(not(feature = "send"))]
pub type AsyncFn = Box<dyn Fn(Lua, MultiValue) -> AsyncReturn + 'static>;

/// The embedding program's say in every call. Every method defaults to what mlua alone would do.
pub trait Host: Send + Sync + 'static {
    /// A synchronous call begins. What is returned is dropped when the call ends: hold a span's guard in it.
    fn enter(&self, _call: &Call) -> Option<Box<dyn Any>> {
        None
    }

    /// An async call's body (its arguments are already read, its result is not yet given to the script). Return
    /// the body, run however the host's rules say.
    fn wrap(&self, _call: &Call, body: Body) -> Body {
        body
    }

    /// Makes the Lua function of an async function, static or method (`call` says which: a method's `name` is
    /// `Type.method` and it is called with its `self` first). Called when a module is installed, for its functions
    /// and statics, and when a userdata type's first value reaches a script, for its async methods.
    ///
    /// The default is `lua.create_async_function(f)`. mlua (0.12.2, 0.12.3) makes that wrapper with the
    /// `coroutine.yield` it reads from the globals as they are then, and keeps it: a script that shadowed
    /// `coroutine` first (`coroutine = {}`) breaks the function ("error converting Lua nil to function") or takes
    /// it over. A host whose scripts can change their globals makes it against the built-ins as they were before
    /// any script ran:
    ///
    /// ```ignore
    /// fn async_function(&self, lua: &Lua, _call: &Call, f: AsyncFn) -> mlua::Result<Function> {
    ///     let built_ins = lua.app_data_ref::<BuiltIns>().map(|b| b.0.clone()); // a copy kept at start-up
    ///     let Some(built_ins) = built_ins else { return lua.create_async_function(f) };
    ///     let script = lua.globals();
    ///     lua.set_globals(built_ins)?;
    ///     let made = lua.create_async_function(f);
    ///     lua.set_globals(script)?;
    ///     made
    /// }
    /// ```
    ///
    /// It may also wrap `f` (a leaf rule, a scheduler's own yield) before it makes the function. What `f` returns
    /// is the results, or a mark and the value to raise that the wrapper reads: pass the values on as they are.
    /// mlua-ir wraps the function this returns itself.
    fn async_function(&self, lua: &Lua, _call: &Call, f: AsyncFn) -> mlua::Result<Function> {
        lua.create_async_function(f)
    }

    /// A built-in Lua function as it was before any script ran: `error`, which mlua-ir raises with, and `pcall`,
    /// which it calls a script's callback through. mlua-ir wraps every function a script calls in a few lines of
    /// Luau that raise what the function reports (a wrong argument as a string worded as Luau words it, a module's
    /// raised error as a table: an error mlua returns from Rust would reach the script as an error object), and
    /// catches what a callback raises so that it passes on unchanged. It asks for each once per Lua state, when the
    /// first function is made.
    ///
    /// The default is the global of that name as it is then, if it is still the built-in: a C function of that name
    /// (or, for `pcall`, with no name, as mlua's own is). A script that replaced it first (`error = function() end`)
    /// makes the module fail to install instead of making every wrong call succeed. A host whose scripts can change
    /// their globals returns the built-ins it kept from before any script ran.
    fn built_in(&self, lua: &Lua, name: &str) -> mlua::Result<Function> {
        global_built_in(lua, name)
    }
}

/// The global `name`, if it is still the built-in: a C function that Luau names `name` (Luau's base library names
/// each of its functions). mlua's own `pcall` (an option of mlua's) has no name, so a nameless C function passes
/// for `pcall`. A Luau function, or a C function of another name, does not: a script made it, or put it there.
fn global_built_in(lua: &Lua, name: &str) -> mlua::Result<Function> {
    let not_built_in = || {
        mlua::Error::runtime(format!(
            "mlua-ir needs the built-in `{name}`, and the global `{name}` is not it: a host gives the one it kept \
             (`Host::built_in`)"
        ))
    };
    let Ok(Some(function)) = lua.globals().raw_get::<Option<Function>>(name) else { return Err(not_built_in()) };
    let info = function.info();
    let named = info.name.as_deref() == Some(name) || (name == "pcall" && info.name.is_none());
    if info.what == "C" && named { Ok(function) } else { Err(not_built_in()) }
}

/// A built-in mlua-ir raises or catches with: the host's ([`Host::built_in`]), else the global, if it is still the
/// built-in.
pub(crate) fn built_in(lua: &Lua, name: &str) -> mlua::Result<Function> {
    match HOST.get() {
        Some(host) => host.built_in(lua, name),
        None => global_built_in(lua, name),
    }
}

static HOST: OnceLock<Box<dyn Host>> = OnceLock::new();

/// Sets the host, once for the process. `false` when one was already set.
pub fn set_host(host: impl Host) -> bool {
    HOST.set(Box::new(host)).is_ok()
}

/// Makes an async function's Lua function: by the host when there is one ([`Host::async_function`]), by mlua
/// otherwise, and wrapped as every function is (see [`Host::built_in`]); it returns `results` results.
///
/// What the host is given returns the results, or, when the call fails with what the wrapper raises, a mark the
/// wrapper knows and the value to raise. A host passes the values on as they are; the wrapper is made here.
#[doc(hidden)]
pub fn async_function(lua: &Lua, call: &Call, results: usize, f: AsyncFn) -> mlua::Result<Function> {
    let f = reporting(f, crate::raise::expiry(lua)?);
    let made = match HOST.get() {
        Some(host) => host.async_function(lua, call, f),
        None => lua.create_async_function(f),
    }?;
    crate::raise::raising(lua, made, results)
}

/// `f`, its outcome reported for the wrapper that raises ([`crate::raise::finish`]).
fn reporting(f: AsyncFn, expiry: Arc<crate::raise::Expiry>) -> AsyncFn {
    Box::new(move |lua: Lua, args: MultiValue| -> AsyncReturn {
        // not held across the wait: a pending call must not keep a dropped engine alive
        let weak = lua.weak();
        let done = f(lua, args);
        let expiry = Arc::clone(&expiry);
        Box::pin(async move {
            let outcome = done.await;
            let lua = weak.upgrade();
            crate::raise::finish(&lua, &expiry, outcome)
        })
    })
}

#[doc(hidden)]
pub fn call_sync<R>(call: &Call, f: impl FnOnce() -> R) -> R {
    let _guard = HOST.get().and_then(|host| host.enter(call));
    f()
}

#[doc(hidden)]
pub async fn call_async<R: MaybeSend + 'static>(
    call: &Call,
    body: impl Future<Output = R> + MaybeSend + 'static,
) -> mlua::Result<R> {
    let Some(host) = HOST.get() else { return Ok(body.await) };
    let body: Body = Box::pin(async move { Ok(Box::new(body.await) as Erased) });
    let erased = host.wrap(call, body).await?;
    Ok(*erased.downcast::<R>().expect("a host returns the body it was given"))
}
