//! Every scenario runs for real: the scripts in `lua/`, the doc examples, the values the declarations would refuse,
//! and the generated files against the schema they come from.

use std::path::{Path, PathBuf};

use mlua_ir::ir::{Ir, Param, Returns, Ty};
use mlua_ir_gen::{Level, diff, examples};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the workspace").to_path_buf()
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime").block_on(f)
}

/// Runs a script in a fresh state with every module installed.
fn run(name: &str, code: &str) -> mlua::Result<()> {
    block_on(async {
        let lua = mlua_ir_demo::lua()?;
        mlua_ir_demo::run(&lua, name, code).await
    })
}

fn luau_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "luau"))
        .collect();
    files.sort();
    files
}

/// Runs every `(name, code)`, printing a line each (`cargo test -- --nocapture` shows them: `tools/check.sh` does),
/// and fails once all have run, with every failure.
fn run_all(what: &str, scripts: impl IntoIterator<Item = (String, String)>) {
    let mut failures = Vec::new();
    for (name, code) in scripts {
        match run(&name, &code) {
            Ok(()) => println!("PASS  {what} {name}"),
            Err(e) => {
                println!("FAIL  {what} {name}");
                failures.push(format!("{name} failed:
{code}
{e}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("

"));
}

#[test]
fn every_scenario_script_runs() {
    // 01..19 in `lua/`, and 20 and 21, whose modules are typed by their definitions files, in `lua/scoped/`
    let mut files = luau_files(&root().join("lua"));
    files.extend(luau_files(&root().join("lua/scoped")));
    assert_eq!(files.len(), 21, "one script per scenario 01..21");
    run_all(
        "scenario",
        files.iter().map(|file| {
            let code = std::fs::read_to_string(file).expect("the script reads");
            (file.file_name().expect("a name").to_string_lossy().into_owned(), code)
        }),
    );
}

#[test]
fn every_doc_example_runs() {
    let ir = mlua_ir_demo::schema();
    let examples = examples(&ir);
    assert!(examples.len() >= 20, "the docs carry their examples");
    run_all("example ", examples.into_iter().map(|e| (e.source, e.code)));
}

/// What a script that is not type-checked (or that lies to the checker) is told at run time.
#[test]
fn what_the_declarations_refuse_is_refused_at_run_time() {
    let cases: &[(&str, &str)] = &[
        (r#"require("std:text").pad("x", -1)"#, "invalid argument #2 to 'pad' (whole number from 0 to 4294967295 expected, got -1)"),
        (r#"require("std:text").pad("x", 1.5)"#, "invalid argument #2 to 'pad' (whole number from 0 to 4294967295 expected, got 1.5)"),
        (r#"require("std:text").pad("x", "3")"#, "invalid argument #2 to 'pad' (whole number from 0 to 4294967295 expected, got string)"),
        (r#"require("std:text").pad("x", 3, "extra")"#, "invalid argument #3 to 'pad' (too many arguments: it takes 2)"),
        (r#"require("std:geo").distance({ x = 0, y = 0, lable = "a" }, { x = 0, y = 0 })"#, "invalid argument #1 to 'distance' (unknown field `lable`, expected one of x, y, label)"),
        (r#"require("std:geo").distance({ x = 0 }, { x = 0, y = 0 })"#, "invalid argument #1 to 'distance' (missing field `y`)"),
        (r#"require("std:dir").list("src", { recursve = true })"#, "invalid argument #2 to 'list' (unknown field `recursve`, expected one of recursive, hidden, max_depth)"),
        (r#"require("vnd:docker_models").line({ Names = "/x" })"#, "invalid argument #1 to 'line' (Names: list expected, got string)"),
        (r#"require("vnd:docker_models").line({ Labels = { "a=b" } })"#, "invalid argument #1 to 'line' (Labels key `1`: string expected, got number)"),
        (r#"require("std:dir").list("src", { max_depth = "5" })"#, "invalid argument #2 to 'list' (max_depth: whole number from 0 to 4294967295 expected, got string)"),
        (r#"require("std:geo").distance({ x = 0, y = "1" }, { x = 0, y = 0 })"#, "invalid argument #1 to 'distance' (y: number expected, got string)"),
        (r#"require("std:log").write("loud", "x")"#, "invalid argument #1 to 'write' (one of \"debug\", \"info\", \"warn\", \"error\" expected, got \"loud\")"),
        (r#"require("std:draw").area({ kind = "triangle" })"#, "invalid argument #1 to 'area' (`kind` must be one of \"circle\", \"rect\")"),
        (r#"require("std:draw").area({ kind = "circle", r = 1, w = 2 })"#, "invalid argument #1 to 'area' (unknown field `w`, expected one of r)"),
        (r#"require("vnd:docker_models").line({ Names = { first = "/x" } })"#, "invalid argument #1 to 'line' (Names: a list has only the keys 1, 2, 3, ...; found the key `first`)"),
        (r#"require("std:labels").keys({ 1, 2 })"#, "invalid argument #1 to 'keys' (key 1: string expected, got number)"),
        (r#"require("std:labels").parse({ [1] = "a=b", [3] = "c=d" })"#, "invalid argument #1 to 'parse' (a list has no holes; item 2 is missing)"),
        (r#"require("std:collections").Counter.new():add("x")"#, "invalid argument #2 to 'add' (whole number from -9223372036854775808 to 9223372036854775807 expected, got string)"),
        (r#"require("std:time").Duration.seconds(1):plus({})"#, "invalid argument #2 to 'plus' (Duration expected, got table)"),
        (r#"require("std:time").describe("soon")"#, "invalid argument #1 to 'describe' (Duration expected, got string; or number expected, got string)"),
        (r#"require("std:names").describe("-bad")"#, "invalid argument #1 to 'describe' (`-bad` is not a container name: letters, digits and `_.-`, starting with a letter or digit)"),
        (r#"require("vnd:docker_models").line({ Nmaes = { "/x" } })"#, "invalid argument #1 to 'line' (unknown field `Nmaes`, expected one of Id, Names, Image, ImageID, ImageManifestDescriptor, Command, Created, Ports, SizeRw, SizeRootFs, Labels, State, Status, HostConfig, NetworkSettings, Mounts, Health)"),
        (r#"require("vnd:docker_models").line({ State = "sleeping" })"#, "invalid argument #1 to 'line' (State: one of \"\", \"created\", \"running\", \"paused\", \"restarting\", \"exited\", \"removing\", \"dead\" expected, got \"sleeping\")"),
        (r#"require("std:math2").TAU = 3"#, "attempt to modify a readonly table"),
        (r#"require("std:collections").Counter.new().increment()"#, "missing argument #1 to 'increment' (Counter expected)"),
        (r#"require("std:task").Clock.new().wait(1)"#, "invalid argument #1 to 'wait' (Clock expected, got number)"),
        (r#"require("std:blob").to_hex(1)"#, "invalid argument #1 to 'to_hex' (string or buffer expected, got number)"),
        (r#"require("std:blob").length("abc")"#, "invalid argument #1 to 'length' (buffer expected, got string)"),
        (r#"require("nope:module")"#, "no module named \"nope:module\""),
    ];
    let mut wrong = Vec::new();
    for (code, expected) in cases {
        // under `pcall`, as a script sees it: the line of the call is the only position put in front
        let (kind, text) = refusal(code);
        let expected = format!("refusal:1: {expected}");
        if kind != "string" || text != expected {
            wrong.push(format!("`{code}`\n  expected: string {expected}\n  got: {kind} {text}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a script's `pcall` catches when `code` runs: the type of the value (as `typeof` names it) and its text.
fn refusal(code: &str) -> (String, String) {
    let script = format!("local ok, err = pcall(function() {code} end)\nreturn ok, typeof(err), tostring(err)");
    let (ok, kind, text): (bool, String, String) = block_on(async {
        let lua = mlua_ir_demo::lua()?;
        lua.load(script).set_name("=refusal").eval_async().await
    })
    .unwrap_or_else(|e| panic!("`{code}` could not run: {e}"));
    assert!(!ok, "`{code}` was not refused");
    (kind, text)
}

#[test]
fn a_foreign_body_is_checked_before_it_is_read() {
    let code = r#"
        local bollard = require("vnd:bollard")
        local docker = assert(bollard.connect())
        docker:create_container("x", { Image = "nginx", HostConfig = { RestartPolicy = { Name = "sometimes" } } })
    "#;
    let err = run("body", code).expect_err("a restart policy Docker does not have");
    assert!(err.to_string().contains("HostConfig.RestartPolicy.Name: one of"), "{err}");
}

#[test]
fn the_generated_files_are_the_schema_s() {
    let ir = mlua_ir_demo::schema();
    let read = |p: &str| std::fs::read_to_string(root().join(p)).expect("run `cargo run -p mlua-ir-demo --bin schema`").replace("\r\n", "\n");
    let on_disk: Ir = serde_json::from_str(&read("generated/schema.json")).expect("a schema");
    assert_eq!(on_disk, ir, "generated/schema.json is stale: run `cargo run -p mlua-ir-demo --bin schema`");
    assert_eq!(read("generated/types.d.luau"), mlua_ir_gen::luau::file(&ir));
    assert_eq!(read("generated/types.d.ts"), mlua_ir_gen::ts::file(&ir));
    for file in mlua_ir_gen::definitions::files(&ir).expect("every module has a file") {
        assert_eq!(read(&format!("generated/definitions/{}", file.path)), file.contents, "{} is stale", file.path);
    }
    assert_eq!(read("generated/definitions/.luaurc"), mlua_ir_gen::definitions::luaurc(&ir, "."));
}

/// One file per module, each reached by the name its module is required by (decision 035): a scoped name through
/// its alias, and a type named by its module's file, not by a qualified identifier.
#[test]
fn every_module_has_its_own_definitions_file() {
    let ir = mlua_ir_demo::schema();
    let files = mlua_ir_gen::definitions::files(&ir).expect("every module has a file");
    assert_eq!(files.len(), ir.modules.len() + 1, "one file per module, and one for the types of @demo/ping and @demo/pong");
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    for expected in [
        "demo/greet.luau",
        "std/text.luau",
        "vnd/bollard.luau",
        "lib/json.luau",
        "globals.d.luau",
        "edges.d.luau",
        "demo/shout.v2.luau",
        "_shared/demo_ping__demo_pong.luau",
    ] {
        assert!(paths.contains(&expected), "{expected} is in {paths:?}");
    }
    let greet = files.iter().find(|f| f.path == "demo/greet.luau").expect("the scoped module's file");
    assert!(greet.contents.contains("export type GreetError ="), "{}", greet.contents);
    assert!(greet.contents.contains("function greet.hello(name: string): (string?, GreetError?)"), "{}", greet.contents);
    assert!(!greet.contents.contains("demo_greet_"), "a module file names its types as the module exports them");
    assert!(
        mlua_ir_gen::definitions::luaurc(&ir, ".").contains("\"demo\": \"./demo\""),
        "a scope is an alias for its folder"
    );
    // the declarations file keeps its overloaded `require` for the names no alias can reach, and leaves a scoped
    // module to its definitions file: an overload there would take the call from luau-lsp's own require
    let declared = mlua_ir_gen::luau::file(&ir);
    assert!(declared.contains("(path: \"std:text\")") && !declared.contains("(path: \"@demo/greet\")"));
}

#[test]
fn the_schema_reads_every_shape() {
    let ir = mlua_ir_demo::schema();
    let names: Vec<&str> = ir.modules.iter().map(|m| m.name.as_str()).collect();
    for expected in ["std:text", "globals", "std:geo", "vnd:bollard", "lib:json", "vnd:docker_models"] {
        assert!(names.contains(&expected), "{expected} is in {names:?}");
    }
    let unknowns: Vec<String> = all_unknown_reasons(&ir);
    assert_eq!(
        unknowns,
        vec![
            "any plain data a script built: tables, strings, numbers, booleans".to_owned(),
            "whatever JSON text was parsed: its shape is the text's, not this API's".to_owned(),
            "whatever `pcall` caught: any value can be raised".to_owned(),
            "whatever the script passed: it comes back as it is, the same table or function".to_owned(),
        ],
        "every unknown says why, and there are no others"
    );
}

/// `Bytes` is declared `string | buffer` where a script passes it and `string` where it is given back; `Buffer` is
/// `buffer` both ways.
#[test]
fn bytes_take_a_string_or_a_buffer_and_a_buffer_is_a_buffer() {
    let ir = mlua_ir_demo::schema();
    let blob = ir.modules.iter().find(|m| m.name == "std:blob").expect("std:blob");
    let function = |name: &str| blob.functions.iter().find(|f| f.name == name).expect("the function");
    assert_eq!(function("to_hex").params[0].ty, Ty::Union { members: vec![Ty::String, Ty::Buffer] });
    assert!(matches!(&function("from_hex").returns, Returns::Fallible { ok: Ty::String, .. }), "Bytes returns a string");
    assert!(matches!(&function("hex_buffer").returns, Returns::Fallible { ok: Ty::Buffer, .. }), "Buffer returns a buffer");
    assert_eq!(function("length").params[0].ty, Ty::Buffer);
}

/// `@demo/greet` and `std:geo` alike: every type and module type the declarations name is an identifier.
#[test]
fn every_declared_name_is_an_identifier() {
    let ir = mlua_ir_demo::schema();
    let identifier = |name: &str| {
        let mut chars = name.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let names: Vec<String> = ir
        .types
        .iter()
        .map(|t| t.name.clone())
        .chain(ir.modules.iter().map(|m| mlua_ir::ir::module_prefix(&m.name)))
        .collect();
    let bad: Vec<&String> = names.iter().filter(|n| !identifier(n)).collect();
    assert!(bad.is_empty(), "not identifiers: {bad:?}");
    for expected in ["demo_greet", "demo_greet_GreetError", "demo_greet_Tally", "std_geo_Point"] {
        assert!(names.iter().any(|n| n == expected), "{expected} is declared");
    }
}

fn all_unknown_reasons(ir: &Ir) -> Vec<String> {
    let json = serde_json::to_value(ir).expect("json");
    let mut found = Vec::new();
    walk(&json, &mut found);
    found.sort();
    found.dedup();
    found
}

fn walk(value: &serde_json::Value, found: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            if map.get("kind").and_then(|k| k.as_str()) == Some("unknown")
                && let Some(reason) = map.get("reason").and_then(|r| r.as_str())
            {
                found.push(reason.to_owned());
            }
            map.values().for_each(|v| walk(v, found));
        }
        serde_json::Value::Array(items) => items.iter().for_each(|v| walk(v, found)),
        _ => {}
    }
}

#[test]
fn a_release_diff_tells_additions_from_breaks() {
    let new = mlua_ir_demo::schema();
    let mut old = new.clone();
    old.version = "0.0.9".into();
    let text = old.modules.iter_mut().find(|m| m.name == "std:text").expect("std:text");
    // the older release had a `pad` without `width` and a `shout` that is gone now
    let pad = text.functions.iter_mut().find(|f| f.name == "pad").expect("pad");
    pad.params.truncate(1);
    let mut shout = pad.clone();
    shout.name = "shout".into();
    text.functions.push(shout);
    // and `std:dir.list` took no options yet
    let dir = old.modules.iter_mut().find(|m| m.name == "std:dir").expect("std:dir");
    dir.functions[0].params.truncate(1);

    let changes = diff(&old, &new);
    let shown: Vec<String> = changes.iter().map(ToString::to_string).collect();
    assert!(shown.contains(&"BREAKING: `std:text.shout` was removed".to_owned()), "{shown:#?}");
    assert!(shown.contains(&"BREAKING: `std:text.pad` changed its signature".to_owned()), "{shown:#?}");
    assert!(shown.contains(&"addition: `std:dir.list` changed its signature".to_owned()), "{shown:#?}");
    assert!(changes.iter().any(|c| c.level == Level::Breaking));
    let _ = Param { name: String::new(), ty: Ty::Nil, optional: false, variadic: false };
}

/// `ts/usage.ts`, compiled to Luau by TypeScriptToLua (`bun run build:ts`), runs in the same VM. `tools/check.sh`
/// builds it first and sets `MLUA_IR_REQUIRE_TS`, so there it cannot be skipped.
#[test]
fn the_typescript_backend_compiled_by_tstl_runs() {
    let path = root().join("ts/out/usage.lua");
    let Ok(code) = std::fs::read_to_string(&path) else {
        assert!(std::env::var_os("MLUA_IR_REQUIRE_TS").is_none(), "{} is missing: run `bun run build:ts`", path.display());
        eprintln!("skipped: {} is not built (`bun run build:ts`)", path.display());
        return;
    };
    if let Err(e) = run("usage.lua", &code) {
        panic!("ts/out/usage.lua failed:\n{e}");
    }
}

/// bollard's models with parsed dates (its `time` feature) and enums that parse their own text both trace: a
/// trace reads every string as `""`, then, if that fails, as a valid date-time. A model that needs both in one tree
/// (bollard's `Volume`: a `CreatedAt` date and `ClusterVolume`'s text-parsed enums) does not trace; a module mirrors
/// such a model with its own typed record.
#[test]
fn models_with_dates_and_self_parsing_enums_trace() {
    use bollard_stubs::models::{ContainerInspectResponse, ContainerStatsResponse, Network, SystemInfo};
    use mlua_ir::{Foreign, Registry, Shape};
    let mut reg = Registry::new();
    reg.enter_module("probe");
    let _ = <Foreign<SystemInfo> as Shape>::shape(&mut reg);
    let _ = <Foreign<ContainerInspectResponse> as Shape>::shape(&mut reg);
    let _ = <Foreign<ContainerStatsResponse> as Shape>::shape(&mut reg);
    let _ = <Foreign<Vec<Network>> as Shape>::shape(&mut reg);
    assert!(reg.into_types().len() > 50);
}
