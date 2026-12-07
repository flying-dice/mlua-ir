//! What a script is told when a call goes wrong.
//!
//! - Wrong usage is raised as a plain string, worded the way Luau and Lute word theirs.
//! - A failure a module chooses to raise (`Raise<E>`) is raised as the table a returned error is.
//! - What a script's own callback raised passes on unchanged: the same string, the same table.
//! - mlua's own error objects and words (`error converting Lua nil to function`, `bad argument`, `runtime error`,
//!   `error mutably borrowing userdata`) never reach a script.
//! - The wrapper that raises reads like a C function to a script.

#[mlua_ir::module("@test/errors")]
pub mod errors {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use std::collections::HashMap;

    use mlua_ir::{Callback, Caught, LuaError, Object, Raise, Raised, Shape, Stream, Variadic};
    use serde::{Deserialize, Serialize};

    /// Why a call failed.
    #[derive(Debug, Serialize, LuaError)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum Bad {
        /// The number is negative.
        Negative { n: i64 },
    }

    impl std::fmt::Display for Bad {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Negative { n } => write!(f, "{n} is negative"),
            }
        }
    }

    /// `n` doubled.
    pub fn double(n: u32) -> u32 {
        n * 2
    }

    /// How long `name` is.
    pub fn name_len(name: String) -> u32 {
        u32::try_from(name.len()).unwrap_or(u32::MAX)
    }

    /// The texts joined by `sep`.
    pub fn join(sep: String, rest: Variadic<String>) -> String {
        rest.0.join(&sep)
    }

    /// `n`, or the error, returned.
    pub fn returning(n: i64) -> Result<i64, Bad> {
        if n < 0 { Err(Bad::Negative { n }) } else { Ok(n) }
    }

    /// `n`, or the error, raised.
    pub fn raising(n: i64) -> Result<i64, Raise<Bad>> {
        if n < 0 { Err(Bad::Negative { n }.into()) } else { Ok(n) }
    }

    /// The `Bad` a call of this module raised, read back from what `pcall` caught.
    pub fn error_of(caught: Caught) -> Option<Raised<Bad>> {
        caught.of()
    }

    /// `n` doubled, after yielding once.
    pub async fn later(n: u32) -> u32 {
        tokio::task::yield_now().await;
        n * 2
    }

    /// Ticks that stop with an error after `after` of them.
    pub fn failing(after: i64) -> Stream<i64, Bad> {
        Stream::new(futures::stream::iter((0..=after).map(move |n| if n < after { Ok(n) } else { Err(Bad::Negative { n: -1 }) })))
    }

    /// A stream that never gives an item: its read waits until it is dropped.
    pub fn waiting() -> Stream<i64, Bad> {
        Stream::new(futures::stream::pending())
    }

    /// What `f` gives for `n`; what it raises is raised again, unchanged.
    pub fn apply(f: Callback<fn(i64) -> i64>, n: i64) -> Result<i64, mlua::Error> {
        f.call(n)
    }

    /// Whether `f` raised; what it raised is dropped.
    pub fn ignoring(f: Callback<fn() -> ()>) -> bool {
        f.call().is_err()
    }

    /// How many of `f(1)` to `f(times)` raised: every error is held until the last call, then all are dropped.
    pub fn ignoring_each(f: Callback<fn(i64) -> ()>, times: i64) -> i64 {
        let held: Vec<mlua::Result<()>> = (1..=times).map(|i| f.call(i)).collect();
        held.iter().filter(|outcome| outcome.is_err()).count().try_into().unwrap_or(i64::MAX)
    }

    /// Whether `f` raised, told after a wait; what it raised is held over the wait, then dropped.
    pub async fn ignoring_later(f: Callback<fn() -> ()>) -> bool {
        let outcome = f.call();
        tokio::task::yield_now().await;
        outcome.is_err()
    }

    /// A tally of named counts.
    #[derive(Debug, Deserialize, Shape)]
    pub struct Tally {
        /// Counts by name.
        pub counts: HashMap<String, u32>,
        /// How many names at most.
        pub size: u8,
    }

    /// `flag`, as given.
    pub fn flag(flag: bool) -> bool {
        flag
    }

    /// How many numbers there are.
    pub fn count(numbers: Vec<u32>) -> u32 {
        u32::try_from(numbers.len()).unwrap_or(u32::MAX)
    }

    /// How many names there are.
    pub fn keys(names: HashMap<String, u32>) -> u32 {
        u32::try_from(names.len()).unwrap_or(u32::MAX)
    }

    /// How many names the tally has.
    pub fn names(tally: Tally) -> u32 {
        u32::try_from(tally.counts.len()).unwrap_or(u32::MAX).min(u32::from(tally.size))
    }

    /// A bag that counts what is put in it.
    #[derive(Clone, Default, Object)]
    pub struct Bag {
        total: Arc<AtomicU32>,
    }

    #[mlua_ir::object]
    impl Bag {
        /// An empty bag.
        pub fn new() -> Bag {
            Bag::default()
        }

        /// What is in the bag.
        #[get]
        pub fn total(&self) -> u32 {
            self.total.load(Ordering::SeqCst)
        }

        /// Put `n` in; the new total.
        pub fn put(&self, n: u32) -> u32 {
            self.total.fetch_add(n, Ordering::SeqCst) + n
        }

        /// Empty the bag, after taking `then` into account.
        pub fn clear(&mut self, then: Option<u32>) -> u32 {
            self.total.store(then.unwrap_or(0), Ordering::SeqCst);
            self.total.load(Ordering::SeqCst)
        }

        /// Put `n` in after yielding once.
        pub async fn put_later(&self, n: u32) -> u32 {
            tokio::task::yield_now().await;
            self.put(n)
        }

        /// Runs `f` while the bag is held to be changed.
        pub fn changing(&mut self, f: Callback<fn() -> ()>) -> Result<(), mlua::Error> {
            f.call()
        }

        /// Runs `f` while the bag is held to be read.
        pub fn reading(&self, f: Callback<fn() -> ()>) -> Result<(), mlua::Error> {
            f.call()
        }
    }

    /// A callback, kept.
    #[derive(Clone, Object)]
    pub struct Keeper {
        f: Arc<Callback<fn() -> ()>>,
    }

    #[mlua_ir::object]
    impl Keeper {
        /// A keeper of `f`.
        #[allow(clippy::arc_with_non_send_sync, reason = "an object is `Send` under mlua's `send`, which an `Rc` is not")]
        pub fn new(f: Callback<fn() -> ()>) -> Keeper {
            Keeper { f: Arc::new(f) }
        }

        /// Whether the kept callback raised; what it raised is dropped.
        pub fn failed(&self) -> bool {
            self.f.call().is_err()
        }
    }
}

fn run(code: &str) {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    runtime.block_on(async {
        let lua = mlua::Lua::new();
        mlua_ir::install(&lua).expect("the modules install");
        let outcome = lua.load(code).set_name("=script").exec_async().await;
        if let Err(e) = outcome {
            panic!("the script failed: {e}");
        }
    });
}

#[test]
fn a_wrong_argument_is_a_plain_string_worded_as_luau_words_it() {
    run(r##"
        local errors = require("@test/errors")
        local function refused(f, ...)
            local ok, err = pcall(f, ...)
            assert(not ok and type(err) == "string", "a refusal is a string, got " .. typeof(err))
            return err
        end
        -- called by `pcall` itself, there is no script position to put in front
        assert(refused(errors.double, "x") == "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got string)")
        assert(refused(errors.double, -1) == "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got -1)")
        assert(refused(errors.double, 1.5) == "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got 1.5)")
        assert(refused(errors.name_len, nil) == "invalid argument #1 to 'name_len' (string expected, got nil)")
        assert(refused(errors.name_len, 7) == "invalid argument #1 to 'name_len' (string expected, got number)")
        assert(refused(errors.name_len, {}) == "invalid argument #1 to 'name_len' (string expected, got table)")
        assert(refused(errors.name_len, errors.Bag.new()) == "invalid argument #1 to 'name_len' (string expected, got test_errors_Bag)")
        -- nothing passed at all
        assert(refused(errors.double) == "missing argument #1 to 'double' (whole number from 0 to 4294967295 expected)")
        -- one too many
        assert(refused(errors.double, 1, 2) == "invalid argument #2 to 'double' (too many arguments: it takes 1)")
        -- a variadic parameter
        assert(refused(errors.join, ",", "a", 2) == "invalid argument #3 to 'join' (string expected, got number)")
        -- a boolean, a list and a map
        assert(refused(errors.flag, 1) == "invalid argument #1 to 'flag' (boolean expected, got number)")
        assert(refused(errors.count, "1, 2") == "invalid argument #1 to 'count' (list expected, got string)")
        assert(refused(errors.keys, true) == "invalid argument #1 to 'keys' (map expected, got boolean)")
        assert(errors.flag(true) and errors.count({ 1, 2 }) == 2 and errors.keys({ a = 1 }) == 1)
        -- a method called on another userdata
        assert(refused(errors.Bag.new().put, errors.failing(1), 1) == "invalid argument #1 to 'put' (Bag expected, got " .. typeof(errors.failing(1)) .. ")")
        assert(errors.join(",", "a", "b") == "a,b")
    "##);
}

#[test]
fn a_refusal_carries_the_position_of_the_script_that_made_the_call() {
    run(r##"
        local errors = require("@test/errors")
        local ok, err = pcall(function()
            errors.double("x")
        end)
        assert(not ok)
        assert(err == "script:4: invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got string)", err)
        local ok2, err2 = pcall(function()
            local bag = errors.Bag.new()
            bag:put("x")
        end)
        assert(err2 == "script:10: invalid argument #2 to 'put' (whole number from 0 to 4294967295 expected, got string)", err2)
    "##);
}

#[test]
fn a_method_counts_self_as_argument_one_and_names_its_own_type() {
    run(r##"
        local errors = require("@test/errors")
        local bag = errors.Bag.new()
        local function refused(f, ...)
            local ok, err = pcall(f, ...)
            assert(not ok and type(err) == "string")
            return err
        end
        assert(bag:put(2) == 2 and bag:clear(5) == 5 and bag.total == 5)
        assert(refused(bag.put, bag, "x") == "invalid argument #2 to 'put' (whole number from 0 to 4294967295 expected, got string)")
        assert(refused(bag.put, bag, 1, 2) == "invalid argument #3 to 'put' (too many arguments: it takes 1)")
        -- the method called with a dot, or on something else
        assert(refused(bag.put) == "missing argument #1 to 'put' (Bag expected)")
        assert(refused(bag.put, 3) == "invalid argument #1 to 'put' (Bag expected, got number)")
        assert(refused(bag.put, {}) == "invalid argument #1 to 'put' (Bag expected, got table)")
        -- a method that takes `&mut self`, too
        assert(refused(bag.clear) == "missing argument #1 to 'clear' (Bag expected)")
        assert(refused(bag.clear, "bag") == "invalid argument #1 to 'clear' (Bag expected, got string)")
        assert(refused(bag.clear, bag, "x") == "invalid argument #2 to 'clear' (whole number from 0 to 4294967295 expected, got string)")
        -- a static
        assert(refused(errors.Bag.new, 1) == "invalid argument #1 to 'new' (too many arguments: it takes 0)")
    "##);
}

#[test]
fn async_calls_refuse_the_same_way() {
    run(r##"
        local errors = require("@test/errors")
        local bag = errors.Bag.new()
        local function refused(f, ...)
            local ok, err = pcall(f, ...)
            assert(not ok and type(err) == "string", "a refusal is a string, got " .. typeof(err))
            return err
        end
        assert(errors.later(2) == 4 and bag:put_later(3) == 3)
        assert(refused(errors.later, "x") == "invalid argument #1 to 'later' (whole number from 0 to 4294967295 expected, got string)")
        assert(refused(errors.later) == "missing argument #1 to 'later' (whole number from 0 to 4294967295 expected)")
        assert(refused(bag.put_later, bag, nil) == "invalid argument #2 to 'put_later' (whole number from 0 to 4294967295 expected, got nil)")
        assert(refused(bag.put_later, 1) == "invalid argument #1 to 'put_later' (Bag expected, got number)")
        local ok, err = pcall(function()
            errors.later("x")
        end)
        assert(err == "script:15: invalid argument #1 to 'later' (whole number from 0 to 4294967295 expected, got string)", err)
    "##);
}

#[test]
fn mlua_s_own_wording_never_reaches_a_script() {
    run(r##"
        local errors = require("@test/errors")
        local bag = errors.Bag.new()
        local calls = {
            function() errors.double() end,
            function() errors.double("x") end,
            function() errors.double(1, 2) end,
            function() errors.later() end,
            function() errors.later({}) end,
            function() bag.put() end,
            function() bag.put({}) end,
            function() bag.clear() end,
            function() bag.put_later() end,
            function() bag:put({}) end,
            function() bag:put_later(function() end) end,
            function() errors.failing("x") end,
            function() errors.failing(1).close(3) end,
            function() errors.failing(1).next() end,
            function() errors.failing(1).items() end,
        }
        for i, call in calls do
            local ok, err = pcall(call)
            assert(not ok, i)
            assert(type(err) == "string", i .. ": " .. typeof(err))
            for _, mlua in { "error converting", "bad argument", "Lua nil", "Lua table", "runtime error", "callback error" } do
                assert(not string.find(err, mlua, 1, true), i .. ": " .. err)
            end
        end
    "##);
}

#[test]
fn a_script_that_shadows_error_cannot_change_how_a_call_refuses() {
    run(r##"
        local errors = require("@test/errors")
        local real_pcall = pcall
        error = nil
        local ok, err = real_pcall(errors.double, "x")
        assert(not ok and err == "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got string)")
        error = function() return "hijacked" end
        local ok2, err2 = real_pcall(errors.double, "x")
        assert(not ok2 and err2 == err)
    "##);
}

#[test]
fn a_raised_error_is_the_table_a_returned_error_is() {
    run(r##"
        local errors = require("@test/errors")
        assert(errors.raising(3) == 3)

        local returned_value, returned = errors.returning(-1)
        assert(returned_value == nil and typeof(returned) == "table")

        local ok, raised = pcall(errors.raising, -1)
        assert(not ok and typeof(raised) == "table", "a raised error is a table, got " .. typeof(raised))
        assert(raised.kind == "negative" and raised.n == -1)
        assert(raised.message == "-1 is negative" and raised.op == "@test/errors.raising")
        assert(tostring(raised) == "@test/errors.raising: negative: -1 is negative")

        -- the same shape as the returned one, and a script that raises it again passes the table on
        assert(returned.kind == raised.kind and returned.message == raised.message)
        local ok2, again = pcall(function() error(raised, 0) end)
        assert(not ok2 and again == raised)

        -- typed back by the module, from what `pcall` caught; not for anything else
        local typed = errors.error_of(raised)
        assert(typed ~= nil and typed.kind == "negative" and typed.n == -1 and tostring(typed) == tostring(raised))
        assert(errors.error_of(returned) ~= nil)
        assert(errors.error_of("plain") == nil and errors.error_of({ kind = "negative" }) == nil and errors.error_of(nil) == nil)

        -- what comes back is what the table was made from: a script that changed it since changes nothing
        raised.kind = "positive"
        raised.n = nil
        local again_typed = errors.error_of(raised)
        assert(again_typed.kind == "negative" and again_typed.n == -1 and again_typed.message == "-1 is negative")
        -- and a table a script made is never one, even with the real one's metatable and fields
        local forged = setmetatable({ kind = "negative", n = -1, message = "-1 is negative", op = "@test/errors.raising" }, getmetatable(returned))
        assert(errors.error_of(forged) == nil)
    "##);
}

#[test]
fn a_stream_raises_its_error_as_a_table_through_items() {
    run(r##"
        local errors = require("@test/errors")
        local seen = {}
        local ok, raised = pcall(function()
            for n in errors.failing(2):items() do
                table.insert(seen, n)
            end
        end)
        assert(#seen == 2 and not ok and typeof(raised) == "table" and raised.kind == "negative")
        local item, err = errors.failing(0):next()
        assert(item == nil and err ~= nil and err.kind == "negative")
    "##);
}

#[test]
fn a_function_is_still_a_function_with_the_values_it_gave_before() {
    run(r##"
        local errors = require("@test/errors")
        assert(select("#", errors.Bag.new():clear()) == 1)
        assert(select("#", errors.returning(1)) == 2)
        local bag = errors.Bag.new()
        assert(bag:put(1) == 1 and bag:put(2) == 3 and bag.total == 3)
        assert(typeof(bag) == "test_errors_Bag")
    "##);
}

#[test]
fn what_a_callback_raises_passes_on_unchanged() {
    run(r##"
        local errors = require("@test/errors")
        -- a string, with the position the callback's own `error` gave it
        local ok, err = pcall(errors.apply, function() error("boom") end, 1)
        assert(not ok and err == "script:4: boom", err)
        -- a string raised with no position stays so
        local ok2, err2 = pcall(errors.apply, function(n) error("boom " .. n, 0) end, 2)
        assert(not ok2 and err2 == "boom 2", err2)
        -- the very table, not a copy and not its text
        local raised = { code = 7 }
        local ok3, err3 = pcall(errors.apply, function() error(raised) end, 1)
        assert(not ok3 and err3 == raised)
        -- a refusal of a call the callback made is that refusal, positioned at the callback's call
        local ok4, err4 = pcall(errors.apply, function(n)
            return errors.name_len(n)
        end, 1)
        assert(not ok4 and err4 == "script:15: invalid argument #1 to 'name_len' (string expected, got number)", err4)
        -- a raised error of a call the callback made is that table
        local ok5, err5 = pcall(errors.apply, function(n) return errors.raising(-n) end, 3)
        assert(not ok5 and typeof(err5) == "table" and err5.kind == "negative" and err5.n == -3)
        -- a value of the wrong kind returned, as Luau words a refused value
        local ok6, err6 = pcall(errors.apply, function() return "x" end, 1)
        assert(not ok6 and err6 == "invalid value returned by callback (whole number from -9223372036854775808 to 9223372036854775807 expected, got string)", err6)
        -- something that is not a function at all
        local ok7, err7 = pcall(errors.apply, 5, 1)
        assert(not ok7 and err7 == "invalid argument #1 to 'apply' (function expected, got number)", err7)
        -- and a callback that works gives its value
        assert(errors.apply(function(n) return n * 3 end, 2) == 6)
    "##);
}

#[test]
fn a_self_another_call_is_using_is_refused_as_luau_words_it() {
    run(r##"
        local errors = require("@test/errors")
        local bag = errors.Bag.new()
        local function refused(f)
            local ok, err = pcall(f)
            assert(not ok and type(err) == "string", "a refusal is a string, got " .. typeof(err))
            return err
        end
        assert(refused(function() bag:changing(function() bag:clear() end) end) == "script:9: invalid argument #1 to 'clear' (Bag is already in use)")
        assert(refused(function() bag:changing(function() bag:put(1) end) end) == "script:10: invalid argument #1 to 'put' (Bag is already in use)")
        assert(refused(function() bag:reading(function() bag:clear() end) end) == "script:11: invalid argument #1 to 'clear' (Bag is already in use)")
        assert(refused(function() bag:changing(function() bag:put_later(1) end) end) == "script:12: invalid argument #1 to 'put_later' (Bag is already in use)")
        -- reading while reading is fine, and the bag is free again afterwards
        bag:reading(function() assert(bag:put(1) == 1) end)
        assert(bag:clear() == 0)
    "##);
}

#[test]
fn a_stream_read_while_another_waits_is_refused_as_luau_words_it() {
    run(r##"
        local errors = require("@test/errors")
        local stream = errors.waiting()
        -- a read that waits, in a coroutine of the script's own
        local reader = coroutine.create(function() return stream:next() end)
        coroutine.resume(reader)
        local ok, err = pcall(stream.next, stream)
        assert(not ok and err == "invalid argument #1 to 'next' (Stream is already being read)", err)
        local ok2, err2 = pcall(stream:items())
        assert(not ok2 and err2 == "Stream is already being read", err2)
        local ok3, err3 = pcall(function() stream:next() end)
        assert(not ok3 and err3 == "script:11: invalid argument #1 to 'next' (Stream is already being read)", err3)
    "##);
}

#[test]
fn a_table_is_named_table_whatever_its_metatable_says() {
    run(r##"
        local errors = require("@test/errors")
        local named = setmetatable({}, { __type = "Foo" })
        local ok, err = pcall(errors.name_len, named)
        assert(not ok and err == "invalid argument #1 to 'name_len' (string expected, got table)", err)
        -- as Luau's own built-ins say
        local ok2, err2 = pcall(string.rep, named, 1)
        assert(not ok2 and err2 == "invalid argument #1 to 'rep' (string expected, got table)", err2)
    "##);
}

#[test]
fn a_table_field_is_refused_with_its_path() {
    run(r##"
        local errors = require("@test/errors")
        local function refused(...)
            local ok, err = pcall(errors.names, ...)
            assert(not ok and type(err) == "string")
            return err
        end
        assert(errors.names({ counts = { a = 1, b = 2 }, size = 5 }) == 2)
        assert(refused({ counts = 3, size = 5 }) == "invalid argument #1 to 'names' (counts: map expected, got number)")
        assert(refused({ counts = {}, size = "big" }) == "invalid argument #1 to 'names' (size: whole number from 0 to 255 expected, got string)")
        assert(refused({ counts = {}, size = 300 }) == "invalid argument #1 to 'names' (size: whole number from 0 to 255 expected, got 300)")
    "##);
}

#[test]
fn the_wrapper_reads_like_a_c_function() {
    run(r##"
        local errors = require("@test/errors")
        -- what `debug.info` says of a function: a C function's source
        assert(debug.info(errors.double, "s") == "[C]")
        assert(debug.info(errors.Bag.new().put, "s") == "[C]")
        -- a level that lands on the wrapper adds no position, and names no chunk of mlua-ir's
        local ok, err = pcall(function()
            errors.apply(function() error("blame the caller", 4) end, 1)
        end)
        assert(not ok and err == "blame the caller", err)
        -- a traceback taken inside a callback names no chunk of mlua-ir's
        local trace
        errors.apply(function(n)
            trace = debug.traceback()
            return n
        end, 1)
        assert(not string.find(trace, "mlua-ir", 1, true), trace)
        for level = 1, 6 do
            local source = debug.info(level, "s")
            assert(source == nil or source == "script" or source == "[C]", tostring(source))
        end
    "##);
}

#[test]
fn a_script_that_replaced_a_built_in_before_the_first_function_makes_install_fail() {
    // With no host, mlua-ir raises and catches with the globals as they are when the first function is made. A
    // script that ran first and replaced one would make every wrong call succeed silently: install fails instead.
    for script in [
        "error = function() end",
        "error = print",
        "error = nil",
        "pcall = function(f, ...) return true end",
        "pcall = print",
    ] {
        let lua = mlua::Lua::new();
        lua.load(script).exec().expect("the script runs");
        let name = if script.starts_with("error") { "error" } else { "pcall" };
        match mlua_ir::install(&lua) {
            Err(mlua::Error::RuntimeError(message)) => assert_eq!(
                message,
                format!(
                    "mlua-ir needs the built-in `{name}`, and the global `{name}` is not it: a host gives the one it kept (`Host::built_in`)"
                ),
                "{script}"
            ),
            other => panic!("{script}: install must fail, got {:?}", other.err()),
        }
    }
}

#[test]
fn a_scoped_userdata_is_a_self_too() {
    let lua = mlua::Lua::new();
    mlua_ir::install(&lua).expect("the modules install");
    let mut bag = errors::Bag::default();
    lua.scope(|scope| {
        let scoped = scope.create_userdata_ref_mut(&mut bag)?;
        lua.globals().set("scoped", scoped)?;
        lua.load(
            r#"
            put = scoped.put
            assert(scoped:put(2) == 2 and scoped:put(3) == 5)
            assert(scoped:clear(1) == 1 and scoped.total == 1)
            local ok, err = pcall(scoped.put, scoped, "x")
            assert(not ok and err == "invalid argument #2 to 'put' (whole number from 0 to 4294967295 expected, got string)")
            "#,
        )
        .set_name("=script")
        .exec()
    })
    .expect("the scoped bag's methods work");
    assert_eq!(bag.total(), 1);
    // once the scope has ended, the userdata is not a bag any more
    let (ok, err): (bool, String) = lua.load("return pcall(put, scoped, 1)").eval().expect("the script runs");
    assert!(!ok);
    assert_eq!(err, "invalid argument #1 to 'put' (Bag expected, got userdata)");
}

#[test]
fn a_raised_error_given_to_another_state_is_made_again_there() {
    use mlua_ir::{Caught, FromLuaArg, IntoLuaRet};
    let first = mlua::Lua::new();
    mlua_ir::install(&first).expect("the modules install");
    let caught: mlua::Value = first
        .load(r#"local ok, err = pcall(require("@test/errors").raising, -4) return err"#)
        .eval()
        .expect("the script runs");
    let raised = Caught::from_lua_arg(caught, &first).expect("anything is caught").of::<errors::Bad>().expect("a Bad");
    let second = mlua::Lua::new();
    let value = raised.into_lua_ret(&second, "unused").expect("made again in the second state");
    second.globals().set("err", value).expect("set");
    let (kind, n, text): (String, i64, String) =
        second.load("return err.kind, err.n, tostring(err)").eval().expect("the second state reads it");
    assert_eq!((kind.as_str(), n, text.as_str()), ("negative", -4, "@test/errors.raising: negative: -4 is negative"));
}

#[test]
fn a_nameless_c_function_standing_in_for_pcall_that_answers_no_status_is_an_error() {
    // mlua's own `pcall` has no name, so a nameless C function passes for the built-in; one that answers no status
    // makes a callback's call fail, never succeed
    let lua = mlua::Lua::new();
    let stand_in = lua.create_function(|_, _: mlua::MultiValue| Ok(5)).expect("a function");
    lua.globals().set("real_pcall", lua.globals().get::<mlua::Function>("pcall").expect("pcall")).expect("set");
    lua.globals().set("pcall", stand_in).expect("set");
    mlua_ir::install(&lua).expect("the modules install");
    let (ok, err): (bool, String) = lua
        .load(r#"local ok, err = real_pcall(require("@test/errors").apply, function(n) return n end, 1) return ok, tostring(err)"#)
        .eval()
        .expect("the script runs");
    assert!(!ok);
    assert!(err.contains("`pcall` answered no status"), "{err}");
}

#[test]
fn a_callback_s_error_is_raised_again_without_running_its_tostring() {
    // the value is kept as it was raised: nothing the script wrote runs on its way through Rust
    run(r##"
        local errors = require("@test/errors")
        local calls = 0
        local raised = setmetatable({ n = 1 }, {
            __tostring = function(t)
                calls += 1
                t.n = 99
                return "changed"
            end,
        })
        local ok, err = pcall(errors.apply, function() error(raised) end, 1)
        assert(not ok and err == raised and raised.n == 1 and calls == 0, `{raised.n} {calls}`)
        local proxy = newproxy(true)
        getmetatable(proxy).__tostring = function()
            calls += 1
            error("tostring ran")
        end
        local ok2, err2 = pcall(errors.apply, function() error(proxy) end, 1)
        assert(not ok2 and err2 == proxy and calls == 0, tostring(calls))
        assert(errors.ignoring(function() error(raised) end) and calls == 0 and raised.n == 1)
    "##);
}

/// Whether `value`, raised by a callback the way `call` raises it and then as `then` says, is collected.
fn collected_after(call: &str, then: &str) -> bool {
    let lua = mlua::Lua::new();
    mlua_ir::install(&lua).expect("the modules install");
    lua.load(format!(
        r#"
        errors = require("@test/errors")
        weak = setmetatable({{}}, {{ __mode = "v" }})
        local value = {{}}
        weak.value = value
        {call}
        {then}
        "#
    ))
    .set_name("=script")
    .exec()
    .expect("the script runs");
    lua.gc_collect().expect("a collection");
    lua.load("return weak.value == nil").eval().expect("the script runs")
}

#[test]
fn a_callback_s_error_raised_again_is_collected_once_the_script_lets_go_of_it() {
    // in a state of its own: no later error takes the slot it left
    assert!(collected_after("assert(not pcall(errors.apply, function() error(value) end, 1))", ""));
}

#[test]
fn a_callback_s_error_the_module_drops_is_collected_once_the_call_returns() {
    // nothing takes its slot afterwards, and the call returns without raising
    assert!(collected_after("assert(errors.ignoring(function() error(value) end))", ""));
}

/// Whether every value a callback raised in `call` (`values[1]` to `values[3]`) is collected after it.
fn all_collected_after(call: &str) -> bool {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    let lua = mlua::Lua::new();
    mlua_ir::install(&lua).expect("the modules install");
    runtime.block_on(
        lua.load(format!(
            r#"
            errors = require("@test/errors")
            weak = setmetatable({{}}, {{ __mode = "v" }})
            local values = {{ {{}}, {{}}, {{}} }}
            for i, value in values do weak[i] = value end
            {call}
            "#
        ))
        .set_name("=script")
        .exec_async(),
    )
    .expect("the script runs");
    lua.gc_collect().expect("a collection");
    lua.load("return next(weak) == nil").eval().expect("the script runs")
}

#[test]
fn several_callback_errors_a_module_holds_and_drops_are_collected_once_the_call_returns() {
    // three slots queued at once: the next values would take only the newest, and the call raises nothing
    assert!(all_collected_after("assert(errors.ignoring_each(function(i) error(values[i]) end, 3) == 3)"));
    // and the next calls that each drop one error do not keep the older ones
    assert!(all_collected_after(
        r#"
        assert(errors.ignoring_each(function(i) error(values[i]) end, 3) == 3)
        for _ = 1, 3 do assert(errors.ignoring(function() error({}) end)) end
        "#
    ));
}

#[test]
fn callback_errors_held_over_another_function_s_call_are_collected_once_the_holding_call_returns() {
    // the fourth call runs a function that returns while the first three errors are still held
    assert!(all_collected_after(
        r#"
        local raised = errors.ignoring_each(function(i)
            if i <= 3 then error(values[i]) end
            assert(errors.double(i) == 2 * i)
        end, 4)
        assert(raised == 3, tostring(raised))
        "#
    ));
}

#[test]
fn a_callback_error_an_async_function_holds_over_a_wait_is_collected_once_it_returns() {
    assert!(all_collected_after(
        r#"
        for i = 1, 3 do assert(errors.ignoring_later(function() error(values[i]) end)) end
        "#
    ));
}

/// Runs the test named `name` alone, in a process of its own with `CHILD` set: an abort ends that process, and the
/// test fails instead of the whole binary.
fn in_a_child(name: &str) {
    let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("the child runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "the child failed ({}):\n{stdout}\n{stderr}", output.status);
    assert!(stdout.contains("1 passed"), "the child ran the test:\n{stdout}");
}

const CHILD: &str = "MLUA_IR_TEST_CHILD";

#[test]
fn a_kept_callback_that_raised_is_collected_with_its_object_without_aborting() {
    // the collector drops the object, and the callback in it, while nothing may call into the state
    if std::env::var_os(CHILD).is_none() {
        return in_a_child("a_kept_callback_that_raised_is_collected_with_its_object_without_aborting");
    }
    let lua = mlua::Lua::new();
    mlua_ir::install(&lua).expect("the modules install");
    lua.load(
        r#"
        local errors = require("@test/errors")
        weak = setmetatable({}, { __mode = "v" })
        local keeper = errors.Keeper.new(function() error({}) end)
        assert(keeper:failed() and keeper:failed())
        weak.keeper = keeper
        keeper = nil
        "#,
    )
    .set_name("=script")
    .exec()
    .expect("the script runs");
    lua.gc_collect().expect("a collection");
    let collected: bool = lua.load("return weak.keeper == nil").eval().expect("the script runs");
    assert!(collected, "the object is collected");
}

#[test]
fn the_built_ins_are_kept_when_the_host_holds_its_app_data_while_installing() {
    // a host that holds its own app data while the modules install: the built-ins taken then are still the ones a
    // callback is called through after a script replaced the globals
    struct HostState;
    let lua = mlua::Lua::new();
    lua.set_app_data(HostState);
    {
        let _held = lua.app_data_ref::<HostState>().expect("the host's state");
        mlua_ir::install(&lua).expect("the modules install");
        // still held: every call reads the built-ins where install kept them
        let doubled: (i64, i64) = lua
            .load(
                r#"
                local errors = require("@test/errors")
                local real_pcall = pcall
                pcall = nil
                local first, second = errors.apply(function(n) return n * 2 end, 1), errors.apply(function(n) return n * 2 end, 2)
                pcall = real_pcall
                return first, second
                "#,
            )
            .eval()
            .expect("the script runs");
        assert_eq!(doubled, (2, 4));
    }
    let (ok, value, refused): (bool, i64, String) = lua
        .load(
            r#"
            local errors = require("@test/errors")
            local real_pcall = pcall
            pcall = nil
            local ok, value = real_pcall(errors.apply, function(n) return n * 2 end, 4)
            local _, refused = real_pcall(errors.double, "x")
            return ok, value, refused
            "#,
        )
        .eval()
        .expect("the script runs");
    assert!(ok, "the callback is still called: {value}");
    assert_eq!(value, 8);
    assert_eq!(refused, "invalid argument #1 to 'double' (whole number from 0 to 4294967295 expected, got string)");
}
