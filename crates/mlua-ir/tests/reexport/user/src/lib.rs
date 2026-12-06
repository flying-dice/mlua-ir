//! Every macro of mlua-ir, with no mlua-ir or mlua dependency: both come from `neoc_module`.
use neoc_module::{mlua, mlua_ir};

#[mlua_ir::module("test:user")]
pub mod api {
    use super::{mlua, mlua_ir};
    use mlua_ir::{LuaError, Object, OneOf, Options, Shape, Text};
    use serde::{Deserialize, Serialize};

    mlua_ir::unknown_reason!(
        /// Why `echo` takes anything.
        Anything = "any value, returned as it is"
    );

    /// A point.
    #[derive(Debug, Serialize, Deserialize, Shape)]
    pub struct Point {
        /// Across.
        pub x: f64,
        /// Down.
        pub y: f64,
    }

    /// How to greet.
    #[derive(Debug, Default, Serialize, Deserialize, Options)]
    pub struct GreetOptions {
        /// Shout it.
        pub loud: bool,
    }

    /// A name that is not empty.
    #[derive(Debug, Text)]
    #[text(validate = "not_empty")]
    pub struct Name(pub String);

    fn not_empty(text: &str) -> Result<(), String> {
        if text.is_empty() { Err("a name is not empty".into()) } else { Ok(()) }
    }

    /// A number or a word.
    #[derive(Debug, OneOf)]
    pub enum NumberOrWord {
        /// A number.
        Number(f64),
        /// A word.
        Word(String),
    }

    /// Why a call failed.
    #[derive(Debug, Serialize, LuaError)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum UserError {
        /// It was asked to.
        Asked {
            /// What was asked.
            what: String,
        },
    }

    impl std::fmt::Display for UserError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Asked { what } => write!(f, "asked to fail: {what}"),
            }
        }
    }

    /// A counter.
    #[derive(Debug, Clone, Default, Object)]
    pub struct Counter {
        n: i64,
    }

    #[mlua_ir::object]
    impl Counter {
        /// A counter at zero.
        pub fn new() -> Counter {
            Counter::default()
        }

        /// The count.
        #[get]
        pub fn n(&self) -> i64 {
            self.n
        }

        /// Counts one.
        pub fn bump(&mut self) -> i64 {
            self.n += 1;
            self.n
        }

        /// The count, from an async method (made by the host, through the re-export).
        pub async fn n_later(&self) -> i64 {
            self.n
        }
    }

    /// The null value.
    #[allow(non_upper_case_globals)]
    pub const null: mlua_ir::Null = mlua_ir::Null;

    /// `p` moved by one.
    pub fn nudge(p: Point) -> Point {
        Point { x: p.x + 1.0, y: p.y + 1.0 }
    }

    /// A greeting.
    pub fn greet(name: Name, options: GreetOptions) -> String {
        if options.loud { format!("HELLO {}", name.0) } else { format!("hello {}", name.0) }
    }

    /// What kind it is.
    pub fn kind(value: NumberOrWord) -> String {
        match value {
            NumberOrWord::Number(_) => "number".into(),
            NumberOrWord::Word(_) => "word".into(),
        }
    }

    /// Fails with what it is given.
    pub fn fail(what: String) -> Result<(), UserError> {
        Err(UserError::Asked { what })
    }

    /// `n` plus one, from an async function (made by the host, through the re-export).
    pub async fn plus_one(n: i64) -> i64 {
        n + 1
    }

    /// The value it is given.
    pub fn echo(lua: &mlua::Lua, value: mlua_ir::Live<Anything>) -> mlua::Result<mlua_ir::Live<Anything>> {
        let _ = lua;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_module_works_through_the_reexport() {
        let lua = super::mlua::Lua::new();
        super::mlua_ir::install(&lua).unwrap();
        lua.load(
            r#"
            local user = require("test:user")
            local p = user.nudge({ x = 1, y = 2 })
            assert(p.x == 2 and p.y == 3)
            assert(user.greet("ada", { loud = true }) == "HELLO ada")
            assert(not pcall(user.greet, ""))
            assert(user.kind(1) == "number" and user.kind("a") == "word")
            local _, err = user.fail("now")
            assert(err.kind == "asked" and err.what == "now")
            local c = user.Counter.new()
            assert(c:bump() == 1 and c.n == 1)
            assert(user.plus_one(1) == 2 and c:n_later() == 1)
            assert(user.echo(user.null) == user.null)
            "#,
        )
        .exec()
        .unwrap();
        let ir = super::mlua_ir::schema("test");
        let module = ir.modules.iter().find(|m| m.name == "test:user").unwrap();
        assert_eq!(module.functions.len(), 6);
        assert_eq!(module.constants.len(), 1);
        assert_eq!(module.objects.len(), 1);
    }
}
