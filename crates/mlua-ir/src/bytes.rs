//! Binary data. [`Bytes`] takes a Lua `string` or a Luau `buffer` and is returned as a string; [`Buffer`] is a Luau
//! `buffer`, both ways (Lute's way: `crypto.digest(...)` takes `string | buffer` and returns a `buffer`). A `String`
//! argument refuses non-UTF-8; these take any byte.

use std::ops::Deref;

use mlua::{Lua, Value};

use crate::convert::{FromLuaArg, IntoLuaRet, expected};
use crate::ir::Ty;
use crate::registry::Registry;
use crate::shape::Shape;

/// Binary data: base64 in, a file's content. A parameter takes a `string` or a `buffer` (declared
/// `string | buffer`, the buffer's bytes copied); returned, it is a `string` (declared `string`). Return a
/// [`Buffer`] for a `buffer`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bytes(pub Vec<u8>);

impl Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for Bytes {
    fn from(bytes: Vec<u8>) -> Self {
        Bytes(bytes)
    }
}

impl Shape for Bytes {
    fn shape(_: &mut Registry) -> Ty {
        Ty::String
    }

    fn input_shape(_: &mut Registry) -> Ty {
        Ty::Union { members: vec![Ty::String, Ty::Buffer] }
    }
}

impl FromLuaArg for Bytes {
    fn from_lua_arg(value: Value, _: &Lua) -> Result<Self, String> {
        match value {
            Value::String(s) => Ok(Bytes(s.as_bytes().to_vec())),
            Value::Buffer(b) => Ok(Bytes(b.to_vec())),
            other => Err(expected("a string or a buffer", &other)),
        }
    }
}

impl IntoLuaRet for Bytes {
    fn into_lua_ret(self, lua: &Lua, _: &'static str) -> mlua::Result<Value> {
        lua.create_string(&self.0).map(Value::String)
    }
}

/// A Luau `buffer`, both ways (declared `buffer`): returned, a new buffer holding the bytes; a parameter takes a
/// buffer only (its bytes copied). Take [`Bytes`] to accept a string as well.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Buffer(pub Vec<u8>);

impl Deref for Buffer {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for Buffer {
    fn from(bytes: Vec<u8>) -> Self {
        Buffer(bytes)
    }
}

impl From<Bytes> for Buffer {
    fn from(bytes: Bytes) -> Self {
        Buffer(bytes.0)
    }
}

impl Shape for Buffer {
    fn shape(_: &mut Registry) -> Ty {
        Ty::Buffer
    }
}

impl FromLuaArg for Buffer {
    fn from_lua_arg(value: Value, _: &Lua) -> Result<Self, String> {
        match value {
            Value::Buffer(b) => Ok(Buffer(b.to_vec())),
            other => Err(expected("a buffer", &other)),
        }
    }
}

impl IntoLuaRet for Buffer {
    fn into_lua_ret(self, lua: &Lua, _: &'static str) -> mlua::Result<Value> {
        lua.create_buffer(&self.0).map(Value::Buffer)
    }
}
