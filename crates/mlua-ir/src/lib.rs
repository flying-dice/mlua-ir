//! mlua-ir: write a Lua API as plain Rust, and get one intermediate representation of it that declaration
//! generators (Luau, TypeScript, anything) read.
//!
//! - The macros ([`module`], [`object`], the derives) gather names, docs and signatures.
//! - The traits ([`Shape`], [`IntoReturn`], [`FromLuaArg`], [`IntoLuaRet`]) work out every type, through
//!   generics and other crates' types, which a macro cannot see.
//! - [`schema`] collects every linked module into an [`ir::Ir`]; [`install`] puts them into a Lua state.

// The macros write paths from `::mlua_ir`, which this lets mlua-ir's own tests and doc examples use too.
extern crate self as mlua_ir;

pub mod ir;

mod bytes;
mod callback;
mod convert;
mod error;
mod foreign;
mod harvest;
mod host;
mod null;
mod object;
mod raise;
mod registry;
mod returns;
mod runtime;
mod shape;
mod stream;
mod unknown;
mod validate;

pub use bytes::{Buffer, Bytes};
pub use callback::{Callback, name_params};
pub use convert::{FromLuaArg, IntoLuaRet, SerdeShape, expected, expected_value, from_serde, to_serde, type_of};
pub use error::{Caught, LuaError, Raise, Raised, common_fields, error_value};
pub use foreign::Foreign;
pub use host::{AsyncFn, AsyncReturn, Body, Call, Erased, Host, set_host};
pub use null::Null;
pub use object::ObjectDef;
pub use registry::{Definition, Registry};
pub use returns::IntoReturn;
pub use runtime::{ModuleEntry, arg, doc, install, modules, no_more_args, param, rest, schema};
pub use shape::{Shape, Variadic};
pub use stream::Stream;
pub use unknown::{Live, Unknown, UnknownReason};
pub use validate::from_checked;

pub use mlua_ir_macros::{LuaError, Object, OneOf, Options, Shape, Text, module, object};

/// `Send` when the `send` feature (mlua's `send`) is on, and nothing otherwise: what a stream, its items and an
/// async function's future must be.
#[cfg(feature = "send")]
pub trait MaybeSend: Send {}
#[cfg(feature = "send")]
impl<T: Send> MaybeSend for T {}

/// `Send` when the `send` feature (mlua's `send`) is on, and nothing otherwise.
#[cfg(not(feature = "send"))]
pub trait MaybeSend {}
#[cfg(not(feature = "send"))]
impl<T> MaybeSend for T {}

#[doc(hidden)]
pub mod __private {
    pub use crate::host::{async_function, call_async, call_sync};
    pub use crate::raise::function;
    pub use crate::runtime::{ThisMut, ThisRef, this, with_this, with_this_mut};
    pub use inventory;
    pub use mlua;
    pub use serde_json;
}
