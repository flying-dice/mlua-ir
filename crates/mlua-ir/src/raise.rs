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
//!   is not read). The value is kept in the registry while Rust holds the error; once the error is gone (raised
//!   again, or dropped by the module), the registry lets go of it when the mlua-ir function whose call it happened
//!   in returns ([`Expiry`]), and the value is collected when the script lets go of it too.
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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use mlua::chunk::Compiler;
use mlua::{AnyUserData, FromLuaMulti, Function, LightUserData, Lua, MultiValue, RegistryKey, Table, Value};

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
/// the registry is told to let go (`expire_registry_values`), which the [`Expiry`] of its state does. Its fields drop
/// in order: the slot is queued before the error stops counting as alive.
#[derive(Debug)]
pub(crate) struct ScriptRaised {
    value: RegistryKey,
    #[expect(dead_code, reason = "held for its count: the error is alive while it is")]
    alive: Alive,
    text: String,
}

/// One count of [`Expiry::live`], taken back when the error that holds it is dropped.
#[derive(Debug)]
struct Alive(Arc<Expiry>);

impl Drop for Alive {
    fn drop(&mut self) {
        // after the slot was queued (the field before it): a sweep that reads this count finds the slot
        self.0.live.fetch_sub(1, Ordering::SeqCst);
    }
}

/// When an engine's registry lets go of the values of script errors that are gone: when an mlua-ir function returns
/// ([`finish`]), a normal call that holds the state, and only after a script's error was kept. Never from a
/// destructor: a [`Callback`](crate::Callback) or an error a module keeps in an object is dropped by the collector,
/// which may not call into the state.
///
/// A call that keeps no script's error pays one flag read when it returns. While a module keeps one past its call,
/// every function's return lets the registry go of what has been dropped, until no script's error is left.
///
/// # Threads (mlua's `send`)
///
/// A thread can keep an error (a module calling a [`Callback`](crate::Callback) from a thread of its own) while
/// another returns from a call and sweeps, and nothing holds the engine between their steps. The flag must never be
/// left clear while an error kept is not yet let go of. Every access to `pending` and `live` but the hot read in
/// [`settle`](Expiry::settle) is `SeqCst`, so they all fall in one order, and:
///
/// - **keep** counts the error (`live` up), *then* sets the flag;
/// - **drop** queues the slot, *then* takes the count back (`live` down);
/// - **sweep** clears the flag, *then* reads the count, lets the registry go, and sets the flag again if the count
///   it read was not zero.
///
/// A sweep's clear can only erase the flag a keep set if the clear comes after that keep's set; its read comes after
/// its clear, so after the keep's count. Then either the read still counts the error, and the sweep sets the flag
/// again, or the error was dropped before the read, so its slot was queued before the registry let go (the read
/// acquires the drop's count), and the sweep let go of it. Each sweep does one or the other, however many run at
/// once, so the flag is set again until the slot is let go of. A sweep that clears the flag before a keep sets it
/// erases nothing. The hot read may see the flag a moment late on another thread; the next return sees it.
///
/// # A bound, not a guarantee of the next return
///
/// A sweep paused between its clear and its re-arm leaves a gap in which the flag is clear while the registry still
/// holds a value. Mlua's `send` lets that happen when a [`Host::async_function`](crate::Host::async_function) polls
/// its future outside the engine's lock. If the error the sweep counted is dropped in the gap, its slot is queued
/// after the sweep let the registry go. A call that returns while the sweep is paused and finds the flag clear sweeps
/// nothing, however many there are: the delay is not a number of calls.
///
/// **The bound:** a slot dropped in a paused sweep's gap is drained by the first sweep that starts after the paused
/// sweep re-arms the flag. Any later return either sweeps or finds a sweep that started after the re-arm, and that
/// sweep drains. So no chain of re-arms can starve it. It is unbounded only if the host never resumes polling a
/// future: an idle state keeps that slot until its next call or until it closes. It changes no result, only when the
/// registry lets go of a value that was already unreachable from Rust.
///
/// An error kept after a sweep read the count, and dropped in that sweep's gap, is not one that sweep re-arms for; its
/// own `keep` set the flag after the sweep's clear. When no other sweep runs, as in the test below, the next return
/// sweeps and drains it. With sweeps overlapping, another sweep can clear that flag while the error is alive, count
/// it and pause in turn; then cleanup is pending again once any sweep that counted the error re-arms after the drop,
/// and the first sweep that starts after that re-arm drains the slot. One such re-arm is enough; waiting for every
/// sweep that counted it is a conservative bound, not a requirement.
///
/// Two tests drive these interleavings, with several calls returning in the gap, and fail if the delay ever becomes a
/// leak: `an_error_dropped_in_the_gap_of_a_sweep_is_let_go_of_by_the_first_sweep_after_it_finishes` and
/// `an_error_kept_after_a_sweep_counted_and_dropped_in_its_gap_is_let_go_of_by_the_next_return`.
#[derive(Debug, Default)]
pub(crate) struct Expiry {
    /// Set when a script's error is kept; cleared by a sweep, and set again by it while a script's error is left.
    pending: AtomicBool,
    /// How many script errors are alive.
    live: AtomicUsize,
}

impl Expiry {
    /// Lets the registry go of the values of script errors that are gone, if one was kept since it last did.
    #[inline]
    pub(crate) fn settle(&self, lua: &Lua) {
        if self.pending.load(Ordering::Relaxed) {
            self.expire(lua);
        }
    }

    /// The sweep: see [`Expiry`] for why the steps are in this order.
    #[cold]
    fn expire(&self, lua: &Lua) {
        self.pending.store(false, Ordering::SeqCst);
        #[cfg(test)]
        tests::interleave(tests::Point::SweepCleared);
        let alive = self.live.load(Ordering::SeqCst);
        #[cfg(test)]
        tests::interleave(tests::Point::SweepCounted);
        lua.expire_registry_values();
        #[cfg(test)]
        tests::interleave(tests::Point::SweepExpired);
        if alive != 0 {
            self.pending.store(true, Ordering::SeqCst);
        }
    }

    /// Keeps `value`, a script's error, in the registry, until the error is gone and a function returns. Counted
    /// before the flag is set: see [`Expiry`].
    fn keep(lua: &Lua, value: Value, text: String) -> mlua::Result<ScriptRaised> {
        let expiry = expiry(lua)?;
        let value = lua.create_registry_value(value)?;
        #[cfg(test)]
        tests::interleave(tests::Point::KeepRegistered);
        expiry.live.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        tests::interleave(tests::Point::KeepCounted);
        expiry.pending.store(true, Ordering::SeqCst);
        Ok(ScriptRaised { value, alive: Alive(expiry), text })
    }
}

/// The engine's [`Expiry`], made with its [`RAISING`] table: the same one for every caller, on every thread.
pub(crate) fn expiry(lua: &Lua) -> mlua::Result<Arc<Expiry>> {
    let kept = raising_state(lua)?.raw_get::<AnyUserData>("expiry")?;
    Ok(Arc::clone(&*kept.borrow::<Arc<Expiry>>()?))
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
    match Expiry::keep(lua, value, text) {
        Ok(raised) => mlua::Error::external(raised),
        // `keep` fails when the tracker is missing or the state cannot make a registry slot (a memory limit makes it
        // return `MemoryError`, a stack that cannot grow `StackError`). The error is forwarded as it is, as any engine
        // error is, and nothing was kept or counted: see `a_registry_that_cannot_grow_forwards_its_error_and_counts_nothing`.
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

/// Where an engine keeps what it raises with, in its registry: a table of the built-in `error` and `pcall`, of its
/// [`Expiry`] and of a wrapper factory for each number of results. In the registry, which no script reaches, and not in the app data,
/// which cannot take a value while a host holds some of its own (an `AppDataRef`).
const RAISING: &str = "mlua-ir raising";

/// The engine's [`RAISING`] table, made the first time from the built-ins the host gives
/// ([`Host::built_in`](crate::Host::built_in)) and kept for as long as the engine lives.
///
/// There is one for each engine, so one [`Expiry`]: every function captures the one an error marks. Two threads
/// sharing an engine (mlua's `send`) can both find none and each make one; only the first published is kept. The
/// registry is read again and written in one call into the engine, which holds the engine's lock until it returns,
/// so no other thread reads or writes the registry between the two: whoever comes second finds the first's table
/// and takes it, and its own is dropped. Nothing else writes [`RAISING`], and nothing writes it again.
fn raising_state(lua: &Lua) -> mlua::Result<Table> {
    if let Some(state) = lua.named_registry_value::<Option<Table>>(RAISING)? {
        return Ok(state);
    }
    let made = lua.create_table()?;
    made.raw_set("error", crate::host::built_in(lua, "error")?)?;
    made.raw_set("pcall", crate::host::built_in(lua, "pcall")?)?;
    made.raw_set("expiry", lua.create_any_userdata(Arc::new(Expiry::default()))?)?;
    #[cfg(test)]
    tests::interleave(tests::Point::RaisingMade);
    let publish = lua.create_function(|lua, made: Table| match lua.named_registry_value::<Option<Table>>(RAISING)? {
        Some(first) => Ok(first),
        None => {
            lua.set_named_registry_value(RAISING, &made)?;
            Ok(made)
        }
    })?;
    publish.call(made)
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
/// wrapper raises, the mark, the value and whether the caller's position goes in front. The call is over: the
/// registry lets go of the script errors it dropped ([`Expiry::settle`]).
#[inline]
pub(crate) fn finish(lua: &Lua, expiry: &Expiry, result: mlua::Result<MultiValue>) -> mlua::Result<MultiValue> {
    match result {
        Ok(values) => {
            expiry.settle(lua);
            Ok(values)
        }
        Err(error) => {
            let failed = failure(lua, error);
            expiry.settle(lua);
            failed
        }
    }
}

#[cold]
fn failure(lua: &Lua, error: mlua::Error) -> mlua::Result<MultiValue> {
    let (raised, positioned) = if let Some(Refusal(message)) = error.downcast_ref::<Refusal>() {
        (Value::String(lua.create_string(message)?), true)
    } else if let Some(raised) = error.downcast_ref::<RaisedError>() {
        (raised.table(lua)?, false)
    } else if let Some(ScriptRaised { value, .. }) = error.downcast_ref::<ScriptRaised>() {
        // the error drops here, and the registry lets go of the value when the call is over (`finish`)
        (lua.registry_value::<Value>(value)?, false)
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
    let expiry = expiry(lua)?;
    let native = lua.create_function(move |lua, args: A| finish(lua, &expiry, f(lua, args)))?;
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
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// A point in [`raising_state`], [`Expiry::keep`] or [`Expiry::expire`] where nothing holds the engine, so
    /// another thread sharing it (mlua's `send`) could run anything.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Point {
        RaisingMade,
        KeepRegistered,
        KeepCounted,
        SweepCleared,
        SweepCounted,
        SweepExpired,
    }

    /// What "another thread" does at a point, once: run there, on this thread, so the interleaving is the same
    /// every run.
    type Step = (Point, Box<dyn FnOnce()>);

    thread_local! {
        static AT: RefCell<Option<Step>> = const { RefCell::new(None) };
    }

    /// Runs what [`between`] put at `point`, if this is it. Taken out first: what it runs reaches no point again.
    pub(super) fn interleave(point: Point) {
        let step = AT.with(|at| {
            let mut at = at.borrow_mut();
            if at.as_ref().is_some_and(|(p, _)| *p == point) { at.take() } else { None }
        });
        if let Some((_, step)) = step {
            step();
        }
    }

    /// Runs `step` when this thread next reaches `point`, then `then`; fails if the point was never reached.
    fn between<R>(point: Point, step: impl FnOnce() + 'static, then: impl FnOnce() -> R) -> R {
        AT.with(|at| *at.borrow_mut() = Some((point, Box::new(step))));
        let result = then();
        let left = AT.with(|at| at.borrow_mut().take());
        assert!(left.is_none(), "{point:?} was never reached");
        result
    }

    /// A table that only a weak table holds, and that weak table.
    fn weakly_held(lua: &Lua) -> (Value, Table) {
        let (weak, value): (Table, Value) = lua
            .load("local weak = setmetatable({}, { __mode = 'v' }); weak[1] = {}; return weak, weak[1]")
            .eval()
            .expect("a weakly held table");
        (value, weak)
    }

    fn collected(lua: &Lua, weak: &Table) -> bool {
        lua.gc_collect().expect("a collection");
        lua.gc_collect().expect("a collection");
        weak.raw_get::<Value>(1).expect("the weak table").is_nil()
    }

    #[test]
    fn an_installer_that_finds_another_s_tracker_published_first_takes_it() {
        let lua = Lua::new();
        let other = Rc::new(RefCell::new(None));
        let (theirs, engine) = (Rc::clone(&other), lua.clone());
        // the other installer makes its table and publishes it after this one made its own, before it publishes
        let mine = between(
            Point::RaisingMade,
            move || *theirs.borrow_mut() = Some(expiry(&engine).expect("the other installer's tracker")),
            || expiry(&lua).expect("this installer's tracker"),
        );
        let other = other.borrow_mut().take().expect("the other installer ran");
        assert!(Arc::ptr_eq(&mine, &other), "two trackers for one engine");
        assert!(Arc::ptr_eq(&mine, &expiry(&lua).expect("the tracker")), "the published tracker is another");
    }

    /// Keeps a script's error with `step` run at `point`, drops it, returns from a call, and answers whether the
    /// registry let go of it.
    fn let_go_of_with(point: Point, step: impl FnOnce(&Lua, &Arc<Expiry>) + 'static) -> bool {
        let lua = Lua::new();
        let tracker = expiry(&lua).expect("the tracker");
        let (value, weak) = weakly_held(&lua);
        let (engine, theirs) = (lua.clone(), Arc::clone(&tracker));
        let raised = between(point, move || step(&engine, &theirs), || Expiry::keep(&lua, value, "kept".into()));
        drop(raised.expect("the error is kept"));
        tracker.settle(&lua);
        collected(&lua, &weak)
    }

    #[test]
    fn a_sweep_at_any_step_of_keeping_an_error_leaves_it_to_be_let_go_of() {
        for point in [Point::KeepRegistered, Point::KeepCounted] {
            assert!(let_go_of_with(point, |lua, tracker| tracker.expire(lua)), "a sweep at {point:?} lost the error");
        }
    }

    /// Sweeps with a script's error kept at `point` (and dropped there too when `dropped`), then drops it, returns
    /// from a call, and answers whether the registry let go of it.
    fn let_go_of_when_kept_at(point: Point, dropped: bool) -> bool {
        let lua = Lua::new();
        let tracker = expiry(&lua).expect("the tracker");
        let (value, weak) = weakly_held(&lua);
        let kept = Rc::new(RefCell::new(None));
        let (engine, ours) = (lua.clone(), Rc::clone(&kept));
        between(
            point,
            move || {
                let raised = Expiry::keep(&engine, value, "kept".into()).expect("the error is kept");
                if !dropped {
                    *ours.borrow_mut() = Some(raised);
                }
            },
            || tracker.expire(&lua),
        );
        drop(kept.borrow_mut().take());
        tracker.settle(&lua);
        collected(&lua, &weak)
    }

    #[test]
    fn an_error_kept_at_any_step_of_a_sweep_is_let_go_of_once_dropped() {
        for point in [Point::SweepCleared, Point::SweepCounted, Point::SweepExpired] {
            for dropped in [false, true] {
                let kept = let_go_of_when_kept_at(point, dropped);
                assert!(kept, "a keep at {point:?} (dropped there: {dropped}) was lost");
            }
        }
    }

    /// The known limit of the sweep under `send` (see [`Expiry`], "A bound"): a sweep that is paused between its
    /// clear and its re-arm (a host that polls an async function's future outside the engine's lock) leaves a gap
    /// in which every call that returns finds the flag clear and sweeps nothing, however many there are. The error
    /// dropped in the gap stays rooted until the paused sweep has finished and set the flag again; the first call
    /// that returns after that lets go of it. A change that turns that delay into a leak (a re-arm that is lost, a
    /// flag left clear) fails here: the error would stay rooted for good.
    #[test]
    fn an_error_dropped_in_the_gap_of_a_sweep_is_let_go_of_by_the_first_sweep_after_it_finishes() {
        const IN_THE_GAP: usize = 5;
        let lua = Lua::new();
        let tracker = expiry(&lua).expect("the tracker");
        // a call as mlua-ir makes it: it returns through `finish`, which settles
        let returns = function(&lua, 0, |_, (): ()| Ok(MultiValue::new())).expect("a function mlua-ir made");
        lua.globals().set("returns", returns).expect("a global");
        let call = || lua.load("returns()").exec().expect("a call that returns");

        let (value, weak) = weakly_held(&lua);
        let raised = Expiry::keep(&lua, value, "kept".into()).expect("the error is kept");
        assert!(tracker.pending.load(Ordering::SeqCst), "the error was kept and the flag is set");

        let (engine, theirs, weakly) = (lua.clone(), Arc::clone(&tracker), weak.clone());
        // the first call's sweep is paused after it cleared the flag and let the registry go, before it sets the flag
        // again; in the gap the module drops the error, and several calls return
        between(
            Point::SweepExpired,
            move || {
                drop(raised);
                for returned in 1..=IN_THE_GAP {
                    assert!(!theirs.pending.load(Ordering::SeqCst), "the gap: the flag is clear, so call {returned} skips its sweep");
                    engine.load("returns()").exec().expect("a call in the gap returns");
                    assert!(!collected(&engine, &weakly), "call {returned} returned in the gap and let go of the error");
                }
            },
            call,
        );
        // the paused sweep finished and set the flag again: it counted the error before it was dropped
        assert!(tracker.pending.load(Ordering::SeqCst), "the paused sweep set the flag again");
        assert!(!collected(&lua, &weak), "nothing has swept since the gap: the error is still rooted");
        call(); // the first call to return after the paused sweep finished: its sweep lets go of the slot
        assert!(collected(&lua, &weak), "the error is still rooted after the next sweep: the delay is a leak");
        assert!(!tracker.pending.load(Ordering::SeqCst), "no error is left, so the flag stays clear");
    }

    /// An error kept after a sweep read `live` and dropped inside that sweep's gap is not one the sweep counted, so the
    /// sweep does not set the flag again for it. Its own `keep` set the flag, after the sweep's clear, and that is what
    /// makes the next return sweep and let go of the slot. A `keep` that stops setting the flag fails here: the error
    /// would stay rooted for good.
    #[test]
    fn an_error_kept_after_a_sweep_counted_and_dropped_in_its_gap_is_let_go_of_by_the_next_return() {
        let lua = Lua::new();
        let tracker = expiry(&lua).expect("the tracker");
        let returns = function(&lua, 0, |_, (): ()| Ok(MultiValue::new())).expect("a function mlua-ir made");
        lua.globals().set("returns", returns).expect("a global");
        let call = || lua.load("returns()").exec().expect("a call that returns");

        // an earlier error, already dropped: the flag is set and nothing is alive, so a sweep reads no error alive and
        // will not set the flag again. (Set directly, so a `keep` that sets nothing fails below, at the error kept in
        // the gap, and not here.)
        tracker.pending.store(true, Ordering::SeqCst);

        let (value, weak) = weakly_held(&lua);
        let (engine, theirs) = (lua.clone(), Arc::clone(&tracker));
        // after the sweep read `live` (none alive): this error is kept, which sets the flag; later, still in the gap
        // (the registry already let go), the module drops it
        between(
            Point::SweepCounted,
            move || {
                let raised = Expiry::keep(&engine, value, "kept".into()).expect("the error is kept in the gap");
                assert!(theirs.pending.load(Ordering::SeqCst), "keeping the error set the flag after the sweep's clear");
                AT.with(|at| *at.borrow_mut() = Some((Point::SweepExpired, Box::new(move || drop(raised)))));
            },
            call,
        );
        let left = AT.with(|at| at.borrow_mut().take());
        assert!(left.is_none(), "the drop in the gap never ran");
        // the sweep counted nothing alive, so it set nothing: only the keep's flag stands
        assert!(tracker.pending.load(Ordering::SeqCst), "the keep's flag was erased: the next return would skip its sweep");
        assert!(!collected(&lua, &weak), "nothing has swept since the drop: the error is still rooted");
        call(); // the next return: its sweep lets go of the slot
        assert!(collected(&lua, &weak), "the error is still rooted after the next sweep: it was never let go of");
        assert!(!tracker.pending.load(Ordering::SeqCst), "no error is left, so the flag stays clear");
    }

    /// Threads installing into one fresh engine at once all capture the one tracker.
    #[cfg(feature = "send")]
    #[test]
    fn threads_installing_into_one_engine_at_once_capture_one_tracker() {
        const THREADS: usize = 8;
        for _ in 0..200 {
            let lua = Lua::new();
            let start = Arc::new(std::sync::Barrier::new(THREADS));
            let trackers: Vec<Arc<Expiry>> = std::thread::scope(|scope| {
                let installers: Vec<_> = (0..THREADS)
                    .map(|_| {
                        let (lua, start) = (lua.clone(), Arc::clone(&start));
                        scope.spawn(move || {
                            start.wait();
                            expiry(&lua).expect("a tracker")
                        })
                    })
                    .collect();
                installers.into_iter().map(|t| t.join().expect("an installer")).collect()
            });
            let published = expiry(&lua).expect("the tracker");
            assert!(trackers.iter().all(|t| Arc::ptr_eq(t, &published)), "more than one tracker for one engine");
        }
    }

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

    /// The arm of [`script_raised`] that forwards an error of the tracker or the registry: `keep` fails when the
    /// state cannot make a registry slot, which a memory limit makes it do once the registry has to grow.
    #[test]
    fn a_registry_that_cannot_grow_forwards_its_error_and_counts_nothing() {
        let lua = Lua::new();
        let tracker = expiry(&lua).expect("the tracker");
        let table = lua.create_table().expect("a table");
        lua.gc_collect().expect("a collection");
        lua.set_memory_limit(lua.used_memory()).expect("a memory limit");
        // fill the registry until it has to grow: the slot that cannot be made is the one the error would take
        let mut held = Vec::new();
        let full = (0..10_000).find_map(|_| match lua.create_registry_value(true) {
            Ok(slot) => {
                held.push(slot);
                None
            }
            Err(error) => Some(error),
        });
        assert!(matches!(full, Some(mlua::Error::MemoryError(_))), "the registry never ran out of memory: {full:?}");
        let error = script_raised(&lua, Value::Table(table));
        assert!(matches!(error, mlua::Error::MemoryError(_)), "an engine error is forwarded as it is: {error:?}");
        assert!(error.downcast_ref::<ScriptRaised>().is_none(), "a script's error was made without a registry slot");
        assert_eq!(tracker.live.load(Ordering::SeqCst), 0, "an error that was not kept is not counted");
        assert!(!tracker.pending.load(Ordering::SeqCst), "an error that was not kept sets no flag");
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
