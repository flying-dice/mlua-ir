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

Wrong input is refused at run time, as a plain string worded the way Luau and Lute word theirs, after the position
of the script that made the call (`main.luau:3: `):
`invalid argument #2 to 'pad' (whole number from 0 to 4294967295 expected, got -1)`.

The one escape hatch, `Unknown<Reason>`, won't compile without saying why no shape exists.

## Errors

The house error model, in every module by default (neoc decision 034):

- **Wrong usage raises a string.** A wrong argument, a missing one, one too many, a method called with a dot or on
  something else, a `self` that another call is using: `invalid argument #1 to 'read' (string expected, got nil)`,
  `missing argument #2 to 'pad' (whole number from 0 to 4294967295 expected)`, `invalid argument #1 to 'add' (Counter
  expected, got table)`, `invalid argument #1 to 'clear' (Bag is already in use)`. The wording is `luaL_typeerror`'s,
  so a script that catches it with `pcall` gets a `string`. A method counts `self` as argument 1, as Luau does; a
  refusal inside the parentheses keeps mlua-ir's detail (`Names: list expected, got string`, ``unknown field `lable`
  ``). A second read of a stream while one waits is refused the same way (`invalid argument #1 to 'next' (Stream is
  already being read)`), and so is a callback that returns the wrong kind of value (`invalid value returned by
  callback (string expected, got number)`).
- **Bad content returns a typed table.** `Result<T, E>` with `#[derive(LuaError)]` on `E` is `(value, err)`; `err` is
  `{ kind = "not_found", message = "...", op = "std:fs.read", <the variant's fields> }`, its `tostring` a plain
  sentence, its kinds a declared union to branch on.
- **A module that raises its failures** returns `Result<T, Raise<E>>`: it raises that same table (`error(err, 0)`),
  so `pcall` catches the table, and `Caught::of::<E>()` gives it back typed. `Caught::of` trusts only what mlua-ir
  recorded when it made the table (in the registry, where no script reaches): a table a script made is never an `E`,
  and a script that changed a caught table since changes nothing. A `Raised<E>` given to a script is that table made
  again, in whichever Lua state it is given to.
- **What a script's callback raises passes on unchanged.** `Callback::call` calls the script's function through the
  built-in `pcall`, and a function that passes the error on (`Result<T, mlua::Error>`) raises it again as it was: the
  callback's string with the callback's position, the very table it raised. Nothing the script wrote runs on the way
  (a host that prints the error gets a table's type and address, never its `__tostring`). The value waits in the
  registry while Rust holds the error. Once the error is gone, raised again or dropped by the module (however many it
  held), the registry lets go of the value when the mlua-ir function whose call it happened in returns, and the value
  is collected when the script lets go of it too. That is the only place it happens: never when a callback or an
  error is dropped, which the collector can do, and the collector may not call into the state. A call that kept no
  script's error pays one flag read for it; while a module keeps one past its call (in an object, say), every
  function's return lets the registry go of what has been dropped, until none is left. Under `send` this holds when
  threads share a state: a module that calls a callback on a thread of its own while another call returns loses no
  error, and threads installing modules into one fresh state at once share one record of what to let go of.

mlua's own error objects and words (`error converting Lua nil to function`, `bad argument`, `runtime error:`,
`error mutably borrowing userdata`) do not reach a script from any of these. What still does: an error a host or a
hand-written mlua function returns (mlua-ir passes those on as they are), and an error a module returns as
`mlua::Error` that it made itself (`mlua::Error::runtime(...)`).

### How it raises, and what it costs

Every function mlua-ir makes is wrapped in a few lines of Luau that raise what the Rust function reports: mlua turns an
error returned from Rust into an error object, never a string or a table, and safe mlua has no other way to raise one.
The Rust function returns its results as they are; a call that fails returns a mark no script can make (a light
userdata at an address only mlua-ir has), the value, and whether the caller's position goes in front. The wrapper is
one Luau frame, made once for each number of results, so a call returns exactly the values it did without it.

The wrapper raises with `error` and catches callbacks with `pcall`, taken once for each Lua state, when the first
function is made, and kept in the state's registry, where no script reaches (not in its app data, which cannot take a
value while a host holds some of its own). A host whose scripts can change their globals gives the built-ins it kept:
`Host::built_in`. With no host, mlua-ir takes the globals, and only if they are still the built-ins (a C function Luau
names `error`, `pcall`): a script that replaced one first (`error = function() end`) makes the module fail to install,
where it would otherwise make every wrong call succeed silently.

The wrapper is compiled with no debug information, in a chunk named `=[C]`, so it reads like a C function: a
traceback shows `[C]` with no line, `debug.info(f, "s")` is `[C]`, and `error(message, level)` that lands on it adds no
position. It is still a frame, and a callback runs under `pcall`: counted from inside a callback that a native function
called, the script that made the call is two levels further up than with Luau's own built-ins (`[C]` for `pcall`, the
native function and the wrapper), and `debug.info(f, "l")` of a function is a line number, not `-1`. A `self` that is
`nil` with nothing after it is worded `missing argument #1` even when the script passed the `nil`: mlua reads the
two alike.

| call | f54e066 (before M4) | M4 | added per call | ratio |
| --- | ---: | ---: | ---: | ---: |
| `m.add(1, 2)` (a function) | 2,355 | 2,706 | +351 | 1.15 |
| `b:put(1)` (a method, `&mut self`) | 2,374 | 2,724 | +350 | 1.15 |
| `b:peek(1)` (a method, `&self`) | 2,362 | 2,720 | +358 | 1.15 |
| `m.apply(1, f)` (a function that calls a script's `f`, which returns) | 4,356 | 7,331 | +2,975 | 1.68 |

Under mlua's `send`:

| call | f54e066 (before M4) | M4 | added per call | ratio |
| --- | ---: | ---: | ---: | ---: |
| `m.add(1, 2)` | 2,353 | 2,711 | +358 | 1.15 |
| `b:put(1)` | 2,370 | 2,726 | +356 | 1.15 |
| `b:peek(1)` | 2,372 | 2,733 | +361 | 1.15 |
| `m.apply(1, f)` | 4,496 | 7,591 | +3,095 | 1.69 |

Instructions retired per call, as `/usr/bin/time -l` reports them, in a release build (`mlua-ir` as a dependency,
mlua's `luau`): the median of 5 of (a run of a million calls minus a run of none), divided by a million, at the final
M4 revision against f54e066. The runs of a case agree to within 0.5%. Each figure includes the loop that makes the
calls, about 54 instructions an iteration for an empty `for`, which is the same in both columns and so cancels in the
added cost.
Instructions are the figure to trust: the machine was under heavy load (a load average over 70), and the cycles
elapsed varied by 20% or more between runs of the same binary, too much to turn into nanoseconds, so none are quoted.
For orders of magnitude only, the wrapper measured +12 to +22 ns per plain call at b115d63, on a quieter run of minimums.

A plain, method or static call pays the wrapper's frame, a Luau call that forwards its varargs and compares one value,
plus one relaxed flag read when it returns ([`Expiry`](crates/mlua-ir/src/raise.rs)): about 350 instructions, 15%
more than before, and the same with `send`. The added cost of a call that calls back into a script is about 3,000
instructions, more than eight times that. It pays the wrapper too, and the callback now runs under a `pcall` of its
own so that what it raises passes on unchanged, as the same string or table. The failure path is cheaper than before
M4, because no traceback is built.

### Known limitation: the registry may hold a dropped error until a paused sweep finishes (`send`)

Under mlua's `send`, with a host whose `Host::async_function` polls the future outside the engine's lock, a sweep of
the registry (see "What a script's callback raises", above) can be paused between clearing its flag and setting it
again. If an error that a module kept from a callback is dropped in that gap, a call that returns while the flag is
clear sweeps nothing, so the slot can stay queued for the length of the pause. With sweeps overlapping across threads the
order varies (another error kept in the gap sets the flag again and an earlier return may sweep; a later sweep may pause
in turn), so what holds is not tied to the order calls return.

- **The bound:** a slot dropped in a paused sweep's gap is drained by the first sweep that starts after the paused
  sweep re-arms the flag. Any later return either sweeps or finds a sweep that started after the re-arm, and that sweep
  drains. So no chain of re-arms can starve it. It is unbounded only if the host never resumes polling a future: an idle
  state keeps that slot until its next call or until it closes. Nothing builds up.
- **Two tests drive it:** `an_error_dropped_in_the_gap_of_a_sweep_is_let_go_of_by_the_first_sweep_after_it_finishes`
  (several calls returning in the gap, then the first return after the re-arm draining the slot) and
  `an_error_kept_after_a_sweep_counted_and_dropped_in_its_gap_is_let_go_of_by_the_next_return` (an error the paused
  sweep never counted: its own `keep` set the flag, so with no other sweep running the next return sweeps). They are
  examples of the bound, not the only orders: with sweeps overlapping, a sweep that counts the error and pauses in
  turn can defer it. Cleanup is pending again once any sweep that counted the error re-arms after the drop, and the
  first sweep that starts after that re-arm drains the slot; one such re-arm is enough. The first sweep after every
  such sweep has re-armed is a conservative bound.
- **The conditions:** mlua's `send`, and an async host that polls outside the engine's lock. Without `send` one thread
  holds the state, and no sweep is paused in the gap.
- **No effect on results:** only when the registry lets go of a value that nothing in Rust holds any more changes.
  The value is collected once the script lets go of it too, after that sweep.

Both tests are in `raise.rs`, and fail if the delay ever becomes a leak.

Follow-up: model-check the expire/keep/drop protocol with loom, covering N overlapping paused sweeps. That turns "no
build-up" from argued into checked.

## Definitions

`mlua_ir_gen::definitions::files(&ir)` writes one Lute-style `<module>.luau` per module (neoc decision 035): the
module's `export type`s under their short names, its table with a stub for each function
(`error("not implemented")`), `return`. A scoped module is reached through its alias, as Lute's `definitions/` is:
`@demo/greet` is `demo/greet.luau`, and `.luaurc` (`definitions::luaurc(&ir, ".")`) says `"demo": "./demo"`, so
luau-lsp types `require("@demo/greet")` directly and a script writes `greet.GreetError`, `greet.Tally`.

```luau
--!strict
local greet = require("@demo/greet")
local text: string?, err: greet.GreetError? = greet.hello("ada")
```

A userdata is a table type in these files (a module file cannot `declare extern type`), so `typeof(x) == "..."` does
not narrow a union that holds one. A type another module owns is reached through the path between the two files. Two
modules that name each other's types would require each other, which luau-lsp refuses: their types go in one shared
file instead (`_shared/demo_ping__demo_pong.luau`, under their qualified names), which each requires and re-exports
under its short names (`ping.Paddle`); it is required as `shared_types`, or `shared_types_` in a file that also requires
a module by that name (`@shared/types`). No module's file goes in the folder `_shared`, and two modules whose files
would be one (`@demo/fs` and `demo:fs`, or `@demo/Fs` and `@demo/fs` where names ignore case) are an error of `files`,
never one file that hides the other. A dotted name keeps its dot (`@demo/shout.v2` is `demo/shout.v2.luau`); a name
with an empty, `.` or `..` part has no file, and `files` says so. A stub's parameter named `error` is written
`error_`, so it does not hide the `error` its body calls. A module's table is the last part of its name
(`shared_types_` for `@demo/shared_types_`) unless that is a keyword or what the file requires another module or the
shared file as; then it is `module`, with `_` added while that too is taken.

A globals module is not required, so it stays a declarations file, `<name>.d.luau`. It is read on its own
(`--definitions`), so it defines every type it names that another module owns, and every type those name in turn.

The single declarations file (`generated/types.d.luau`, one `declare require` overloaded by name) is still written
for the names no alias can reach (`std:text`), and leaves a scoped module to its definitions file: the overload and
luau-lsp's own require cannot both answer one call, so check a script against one or the other.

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
- `Host::built_in(&self, lua: &Lua, name: &str) -> mlua::Result<Function>` gives the built-in `error` that every
  function's wrapper raises with and the built-in `pcall` a callback is called through (see Errors); the default is
  the global of that name when the first function is made, if it is still the built-in.
- A synchronous method's `self` may be a userdata the host made inside `Lua::scope` (`create_userdata_ref_mut`).
- A function may take `lua: &Lua` (async: `lua: Lua`) first; the script does not pass it and the IR leaves it out.

## The proof

`bash tools/check.sh` runs these checks:

- luau-lsp checks the scripts in `lua/` and every doc example clean, and refuses every file in `lua/negative/`.
- luau-lsp checks every generated definitions file (one per module, and a cycle's shared file) clean, every globals
  definitions file read on its own, and the scripts, doc examples and negative fixtures of a scoped module
  (`lua/scoped/`) against its file, through the alias.
- tsc checks `ts/usage.ts`; every `@ts-expect-error` in `ts/negative.ts` must meet a real error.
- TypeScriptToLua compiles the TypeScript to Luau, and it runs in the same VM as the Luau scripts.
- `cargo test` runs every scenario, every doc example and the bad inputs that must be refused, and what a script is
  told when a call goes wrong (`crates/mlua-ir/tests/errors.rs`).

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
cargo run -p mlua-ir-demo --bin schema   # write generated/: schema.json, definitions/, types.d.luau, types.d.ts
```

## Layout

- `crates/mlua-ir`: the IR, the traits and the runtime
- `crates/mlua-ir-macros`: `#[module]`, `#[object]` and the derives
- `crates/mlua-ir-gen`: the Luau and TypeScript generators and the schema diff
- `demo/`: one working module per scenario, from a single function to a whole Docker client

## License

[MIT](LICENSE)
