# mlua-ir

[![CI](https://github.com/flying-dice/mlua-ir/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/flying-dice/mlua-ir/actions/workflows/ci.yml)

**Write a Lua API once, in plain Rust. Get the Luau and TypeScript types for free.**

mlua-ir reads an mlua API straight from its Rust signatures and turns it into one intermediate representation: a
JSON description of every module, function, table, userdata, error and stream a script can reach. Generators turn
that into `.d.luau` for luau-lsp and `.d.ts` for TypeScriptToLua. The declarations can't drift from the code,
because the code is the only place the API is written down.

## The problem

With plain mlua, an API is written three times: the Rust, the `.d.luau`, the `.d.ts`. The two declaration files are
kept up by hand, and they fall behind. Shapes end up described in doc comments, return types turn into `any`, and
errors become strings that scripts have to parse.

## The fix

```rust
#[mlua_ir::module("std:fs")]
pub mod fs {
    /// Why a file operation failed.
    #[derive(Debug, Serialize, thiserror::Error, LuaError)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum FsError {
        #[error("no such file: {path}")]
        NotFound { path: String },
    }

    /// The text of a file.
    pub fn read(path: String) -> Result<String, FsError> { ... }
}
```

That is the whole module. Nothing is registered by hand, and no type is written twice. A script gets this:

```luau
read: (path: string) -> (string?, std_fs_FsError?)
```

The error kinds are a declared union, so `err.kind == "not_found"` narrows in both Luau and TypeScript.

Type names come from the module's name. A module named the way Luau's require-by-string names one,
`#[mlua_ir::module("@neoc/fs")]`, is still `require("@neoc/fs")` in a script, and its types drop the `@`:
`neoc_fs_FsError` (`mlua_ir::ir::module_prefix` makes every name an identifier). A TypeScriptToLua project lists the
scope in `noResolvePaths` (`"@neoc/*"`), as it does `std:*`.

## How it works

The macros only gather names, docs and signatures. Traits do the typing (`Shape`, `IntoReturn`, `FromLuaArg`), so
types resolve through generics and through other crates. bollard's Docker models come out as about 47 fully typed
records, with every enum variant, traced from their serde implementation.

Wrong input is refused at run time with the reason and its location:
`std:text.pad: argument #2 'width': expected a whole number from 0 to 4294967295, got -1`.

The one escape hatch, `Unknown<Reason>`, won't compile without saying why no shape exists.

## What it covers

Functions, globals and constants, typed tables, options tables with defaults, string and tagged unions, lists and
maps, multiple returns, `nil` for absence, returned and raised errors, userdata with fields, methods and
constructors, `tostring`, async functions, streams, callbacks, validated strings, raw bytes, Luau buffers, other
crates' types, and a diff between two schemas that flags breaking changes.

Binary data goes Lute's way: a `mlua_ir::Bytes` parameter takes a `string` or a `buffer` (declared
`string | buffer`), and a function returns `mlua_ir::Buffer` for a Luau `buffer` (declared `buffer`; in TypeScript
the opaque `mlua_Buffer`). A returned `Bytes` is still a `string`.

## Embedding

A host program (one with its own `require`, scheduler and tracing) takes part without the modules knowing:

- `mlua_ir::modules()` lists every linked module (name, kind, `install`), so the host puts them into its own `require`.
- `mlua_ir::set_host(host)` is told of every call: `Host::enter` opens a span around a sync call, `Host::wrap` runs
  an async body under the host's rules. `#[host("hint")]` on a function or method passes the host an opaque word.
- The host also makes the Lua function of every async function, static and method, a `Stream`'s `next` and its
  `items` iterators included:
  `Host::async_function(&self, lua: &Lua, call: &Call, f: AsyncFn) -> mlua::Result<Function>`, called when a module
  is installed, when a userdata type's first value reaches a script, and for each `items` iterator a script asks
  for. mlua-ir makes no async function any other way. The default is mlua's
  `lua.create_async_function(f)`. mlua makes that wrapper with the `coroutine.yield` it finds in the globals at
  that moment, so a script that ran `coroutine = {}` first breaks the function ("error converting Lua nil to
  function"). A host whose scripts can change their globals keeps a copy of the built-ins from before any script ran
  and makes the function with that copy as the globals (`demo/tests/async_host.rs` does). Reading the live globals
  is mlua's behaviour (0.12.2 and 0.12.3), worth reporting upstream.
- A function may take `lua: &Lua` (async: `lua: Lua`) first; the script does not pass it and the IR leaves it out.

## The proof

`bash tools/check.sh` runs these checks:

- luau-lsp checks the scripts in `lua/` and every doc example clean, and refuses every file in `lua/negative/`.
- tsc checks `ts/usage.ts`; every `@ts-expect-error` in `ts/negative.ts` must meet a real error.
- TypeScriptToLua compiles the TypeScript to Luau, and it runs in the same VM as the Luau scripts.
- `cargo test` runs every scenario, every doc example and 20 bad inputs that must be refused.

## Use it

```toml
[dependencies]
mlua-ir = { git = "https://github.com/flying-dice/mlua-ir.git" }
```

Turn on `features = ["send"]` when your mlua has `send`. Luau only, for now.

The macros write their paths from `::mlua_ir` (mlua as `::mlua_ir::__private::mlua`). A crate may instead reach
mlua-ir through a crate that re-exports it, so that one dependency pins both: a neoc native module depends only on
`neoc-module`, which re-exports `mlua_ir` and `mlua`, and writes `use neoc_module::{mlua, mlua_ir};`. The macros read
the using crate's Cargo.toml: a direct `mlua-ir` dependency (under any name) wins; otherwise they use
`neoc_module::mlua_ir`. `crates/mlua-ir/tests/reexport` builds every macro that way.

`mlua_ir::Null` is the null of formats that have one (JSON `null`, YAML `~`): `pub const null: mlua_ir::Null =
mlua_ir::Null;` exports the null light userdata (`mlua::Value::NULL`), declared `unknown` with its reason.

```sh
cargo run -p mlua-ir-demo --bin schema   # write generated/: schema.json, types.d.luau, types.d.ts
```

## Layout

- `crates/mlua-ir`: the IR, the traits and the runtime
- `crates/mlua-ir-macros`: `#[module]`, `#[object]` and the derives
- `crates/mlua-ir-gen`: the Luau and TypeScript generators and the schema diff
- `demo/`: one working module per scenario, from a single function to a whole Docker client

## License

[MIT](LICENSE)
