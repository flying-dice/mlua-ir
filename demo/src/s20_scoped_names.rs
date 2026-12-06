//! 20: A scoped name, as Luau's require-by-string writes one: `require("@demo/greet")`. Its types are named from it
//! without the `@` (`demo_greet_GreetError`), so every name in the declarations is a valid identifier.

#[mlua_ir::module("@demo/greet")]
pub mod greet {
    use std::cell::Cell;
    use std::rc::Rc;

    use mlua_ir::{LuaError, Object};
    use serde::Serialize;

    /// Why there is no greeting.
    #[derive(Debug, Serialize, thiserror::Error, LuaError)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum GreetError {
        /// The name is empty.
        #[error("nobody to greet")]
        Nobody,
    }

    /// A greeting for `name`.
    ///
    /// ```luau
    /// assert(greet.hello("ada") == "hello, ada")
    /// local _, err = greet.hello("")
    /// assert(err ~= nil and err.kind == "nobody")
    /// ```
    pub fn hello(name: String) -> Result<String, GreetError> {
        if name.is_empty() {
            return Err(GreetError::Nobody);
        }
        Ok(format!("hello, {name}"))
    }

    /// How many greetings were given. Clones share one count.
    #[derive(Clone, Default, Object)]
    pub struct Tally {
        count: Rc<Cell<u32>>,
    }

    #[mlua_ir::object]
    impl Tally {
        /// A tally at 0.
        ///
        /// ```luau
        /// local tally = greet.Tally.new()
        /// assert(tally:add() == 1 and typeof(tally) == "demo_greet_Tally")
        /// ```
        pub fn new() -> Tally {
            Tally::default()
        }

        /// The count so far.
        #[get]
        pub fn count(&self) -> u32 {
            self.count.get()
        }

        /// Count one more; the new count.
        pub fn add(&self) -> u32 {
            self.count.set(self.count.get() + 1);
            self.count.get()
        }
    }
}
