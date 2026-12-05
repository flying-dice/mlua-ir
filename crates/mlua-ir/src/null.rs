//! [`Null`]: the null of formats that have one (JSON `null`, YAML `~`), as a constant a module exports.

use mlua::{Lua, Value};

use crate::convert::IntoLuaRet;
use crate::ir::Ty;
use crate::registry::Registry;
use crate::shape::Shape;

/// The null light userdata (`mlua::Value::NULL`): a value equal only to itself that, unlike `nil`, can sit in a table
/// (an array keeps its length, an object its key). A module that decodes such a format exports it, so a script can
/// compare with it and pass it back:
///
/// ```ignore
/// #[mlua_ir::module("simd_json")]
/// pub mod api {
///     /// JSON null, as `decode` returns it and `encode` accepts it.
///     #[allow(non_upper_case_globals)]
///     pub const null: mlua_ir::Null = mlua_ir::Null;
/// }
/// ```
///
/// Declared `unknown`, with the reason [`Null::REASON`]: Luau has no type for one light userdata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Null;

impl Null {
    /// Why the constant is declared `unknown`.
    pub const REASON: &'static str = "null: a light userdata that stands for a null value and equals only itself";
}

impl Shape for Null {
    fn shape(_: &mut Registry) -> Ty {
        Ty::Unknown { reason: Self::REASON.to_owned() }
    }
}

impl IntoLuaRet for Null {
    fn into_lua_ret(self, _: &Lua, _: &'static str) -> mlua::Result<Value> {
        Ok(Value::NULL)
    }
}
