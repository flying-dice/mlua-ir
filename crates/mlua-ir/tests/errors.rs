//! What a script is told when a call goes wrong.
//!
//! - Wrong usage is raised as a plain string, worded the way Luau and Lute word theirs.
//! - A failure a module chooses to raise (`Raise<E>`) is raised as the table a returned error is.
//! - mlua's own words (`error converting Lua nil to function`, `bad argument`) never reach a script.

#[mlua_ir::module("@test/errors")]
pub mod errors {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use mlua_ir::{Caught, LuaError, Object, Raise, Raised, Stream, Variadic};
    use serde::Serialize;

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
        assert(typed ~= nil and typed.kind == "negative" and typed == raised)
        assert(errors.error_of(returned) ~= nil)
        assert(errors.error_of("plain") == nil and errors.error_of({ kind = "negative" }) == nil and errors.error_of(nil) == nil)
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
