//! [`Callback`]: a Lua function the Rust side calls, typed by a Rust function-pointer type.
//!
//! `Callback<fn(left: String, right: String) -> bool>` declares `(left: string, right: string) -> boolean`: the
//! parameter names are read from the signature by the module macro, the types through [`Shape`].

use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};

use mlua::{Function, Lua, Value, WeakLua};

use crate::convert::{FromLuaArg, IntoLuaRet, expected};
use crate::ir::{Param, Returns, Ty};
use crate::registry::Registry;
use crate::shape::Shape;

pub struct Callback<F> {
    func: Function,
    release: Release,
    _signature: PhantomData<F>,
}

/// The callback's state, and whether the callback has raised: what it raised is kept in the registry on its way
/// through Rust (see [`crate::raise`]), and a value a module drops stays there until the registry is told to let go.
/// The callback tells it when it is dropped: when the call it was given to ends, unless the module keeps it.
struct Release {
    lua: WeakLua,
    raised: AtomicBool,
}

impl Drop for Release {
    fn drop(&mut self) {
        if *self.raised.get_mut()
            && let Some(lua) = self.lua.try_upgrade()
        {
            lua.expire_registry_values();
        }
    }
}

impl<F> Callback<F> {
    /// The script's function, for a host that runs it itself (as a coroutine, on a scheduler).
    pub fn function(&self) -> &Function {
        &self.func
    }

    pub fn into_function(self) -> Function {
        self.func
    }
}

fn returns_of<R: Shape>(reg: &mut Registry) -> Returns {
    match R::shape(reg) {
        Ty::Nil => Returns::None,
        ty => Returns::One { ty },
    }
}

/// Renames the parameters of the first function type in `ty` (the macro passes the names it read).
pub fn name_params(ty: &mut Ty, names: &[&str]) {
    match ty {
        Ty::Function { params, .. } => {
            for (param, name) in params.iter_mut().zip(names) {
                param.name = (*name).to_owned();
            }
        }
        Ty::Optional { inner } => name_params(inner, names),
        _ => {}
    }
}

macro_rules! callback_arity {
    ($($a:ident),*) => {
        impl<$($a: Shape,)* R: Shape> Shape for Callback<fn($($a),*) -> R> {
            fn shape(reg: &mut Registry) -> Ty {
                #[allow(unused_mut)]
                let mut index = 0;
                let params = vec![$({
                    index += 1;
                    Param { name: format!("arg{index}"), ty: $a::shape(reg), optional: $a::OPTIONAL_PARAM, variadic: $a::VARIADIC }
                }),*];
                let _ = index;
                Ty::Function { params, returns: Box::new(returns_of::<R>(reg)) }
            }
        }

        impl<$($a,)* R> FromLuaArg for Callback<fn($($a),*) -> R> {
            fn from_lua_arg(value: Value, lua: &Lua) -> Result<Self, String> {
                match value {
                    Value::Function(func) => Ok(Callback {
                        func,
                        release: Release { lua: lua.weak(), raised: AtomicBool::new(false) },
                        _signature: PhantomData,
                    }),
                    other => Err(expected("function", &other)),
                }
            }
        }

        impl<$($a: IntoLuaRet,)* R: FromLuaArg> Callback<fn($($a),*) -> R> {
            /// Calls the script's function. What it raises comes back as the error, and an mlua-ir function that
            /// passes the error on (`Result<T, mlua::Error>`) raises it again unchanged: the script's string, the
            /// script's table. A value of the wrong kind returned is refused, as Luau words a refused value
            /// (`invalid value returned by callback (string expected, got number)`).
            #[allow(non_snake_case, clippy::too_many_arguments)]
            pub fn call(&self, $($a: $a),*) -> mlua::Result<R> {
                let lua = self.release.lua.upgrade();
                let args = vec![$($a.into_lua_ret(&lua, "callback")?),*];
                let value = crate::raise::call_script(&lua, &self.func, args)
                    .inspect_err(|_| self.release.raised.store(true, Ordering::Relaxed))?;
                R::from_lua_arg(value, &lua)
                    .map_err(|e| crate::raise::refuse(format!("invalid value returned by callback ({e})")))
            }
        }
    };
}
callback_arity!();
callback_arity!(A);
callback_arity!(A, B);
callback_arity!(A, B, C);
