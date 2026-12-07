//! IR → Lute-style definition files for luau-lsp: one `<module>.luau` per module (decision 035).
//!
//! A module file is what Lute ships in its `definitions/` folder: the module's `export type`s, then its table with a
//! stub function for each function (`error("not implemented")`), then `return`. luau-lsp reaches it the way a script
//! reaches the module, by its alias: `.luaurc` says `"neoc": "./definitions/neoc"` and `require("@neoc/fs")` is
//! typed by `definitions/neoc/fs.luau`. A module's types are its file's exports under their short names, so a script
//! writes `fs.FsError`, not `neoc_fs_FsError`.
//!
//! A userdata is a table type here (a module file cannot `declare extern type`), so `typeof(x) == "<type>"` does not
//! narrow a union that holds one; the declarations file ([`crate::luau`]) keeps that. Globals are not required, so a
//! globals module stays a declarations file (`<name>.d.luau`, for `--definitions`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use mlua_ir::ir::{Constant, Function, Ir, Module, ModuleKind, Param, Ty, TypeBody, TypeDef, module_prefix};

use crate::common::{function_doc, is_identifier, owned_types, quoted};
use crate::luau::{self, Cx, Objects, doc, param, raises, returns_in, ty_in};

/// A generated file: where it goes below the definitions directory, and what is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub contents: String,
}

/// One path segment of a module name, as a file name holds it: letters, digits, `_`, `-` and `.` are kept, anything
/// else is `_`. `None` for a segment no file can be named by: empty, `.` or `..` (which would climb out of the
/// definitions directory).
fn segment(text: &str) -> Option<String> {
    if matches!(text, "" | "." | "..") {
        return None;
    }
    Some(text.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') { c } else { '_' }).collect())
}

/// The top folder of the shared files of cycles ([`Layout`]): no module's file goes in it.
const SHARED_DIR: &str = "_shared";

/// The file a module's definitions go in, below the definitions directory: `/` and `:` separate folders and the
/// leading `@` goes. `@neoc/fs` is `neoc/fs.luau`, `@lute/net/client` is `lute/net/client.luau`, `@demo/fs.v2` is
/// `demo/fs.v2.luau` (Luau's require-by-string reaches a dotted name as it is), `std:text` is `std/text.luau`; a
/// globals module is `<name>.d.luau`. A name with an empty, `.` or `..` part has no file, and neither has one in
/// the folder `_shared` (in any case), which holds the cycles' shared files: the error says so.
pub fn path(module: &Module) -> Result<String, String> {
    let unnamed = || format!("the module name `{}` has an empty, `.` or `..` part, which no file can be named by", module.name);
    match module.kind {
        ModuleKind::Globals => Ok(format!("{}.d.luau", segment(&module.name).ok_or_else(unnamed)?)),
        ModuleKind::Require => {
            let name = module.name.strip_prefix('@').unwrap_or(&module.name);
            let parts = name.split(['/', ':']).map(segment).collect::<Option<Vec<String>>>().ok_or_else(unnamed)?;
            if parts.len() > 1 && parts[0].eq_ignore_ascii_case(SHARED_DIR) {
                return Err(format!(
                    "the module name `{}` is in the folder `{SHARED_DIR}`, which holds the types of modules that name each other's",
                    module.name
                ));
            }
            Ok(format!("{}.luau", parts.join("/")))
        }
    }
}

/// The require string from the file `from` to the file `to` (both as [`path`] gives them), without the extension:
/// `vnd/bollard.luau` to `std/names.luau` is `../std/names`.
fn relative(from: &str, to: &str) -> String {
    let to = to.strip_suffix(".luau").unwrap_or(to);
    let mut from_dirs: Vec<&str> = from.split('/').collect();
    from_dirs.pop();
    let to_parts: Vec<&str> = to.split('/').collect();
    let shared = from_dirs.iter().zip(&to_parts).take_while(|(a, b)| a == b).count();
    let ups = from_dirs.len() - shared;
    let mut parts: Vec<&str> = if ups == 0 { vec!["."] } else { vec![".."; ups] };
    parts.extend(&to_parts[shared..]);
    parts.join("/")
}

/// The alias a module is required through, if it has one: the scope of a scoped name (`neoc` for `@neoc/fs`). A
/// name that is not scoped (`std:text`) has none: Luau's require-by-string reaches modules by path or by alias only.
pub fn alias(module: &str) -> Option<&str> {
    let scoped = module.strip_prefix('@')?;
    scoped.split_once('/').map(|(scope, _)| scope).filter(|scope| !scope.is_empty())
}

/// The `.luaurc` that makes the files reachable: an alias for every scope, pointing at its folder below `dir`, which
/// is the definitions directory as the `.luaurc` is to find it (`.` beside it, `../definitions` from a script's
/// folder).
pub fn luaurc(ir: &Ir, dir: &str) -> String {
    let scopes: BTreeSet<&str> = ir.modules.iter().filter(|m| m.kind == ModuleKind::Require).filter_map(|m| alias(&m.name)).collect();
    let dir = dir.trim_end_matches('/');
    let aliases: serde_json::Map<String, serde_json::Value> = scopes
        .into_iter()
        .filter_map(|scope| Some((scope.to_owned(), serde_json::Value::String(format!("{dir}/{}", segment(scope)?)))))
        .collect();
    let rc = serde_json::json!({ "aliases": aliases });
    serde_json::to_string_pretty(&rc).unwrap_or_default() + "\n"
}

/// Every file: one per module, and one for each set of modules that name each other's types (see [`Layout`]). A
/// module whose name no file can have ([`path`]) is the error, and so are two files at one path: two names that come
/// to one file (`@demo/fs` and `demo:fs`, `@a/b c` and `@a/b_c`), or to two that differ only in case, which a file
/// system that ignores case keeps as one.
pub fn files(ir: &Ir) -> Result<Vec<File>, String> {
    let layout = Layout::of(ir)?;
    let mut out = Vec::new();
    let mut origins = Vec::new();
    for module in &ir.modules {
        out.push(File { path: path(module)?, contents: module_file_in(ir, module, &layout)? });
        origins.push(format!("`{}`", module.name));
    }
    for cycle in layout.cycles() {
        out.push(File { path: shared_path(cycle), contents: shared_file(ir, cycle)? });
        let names: Vec<String> = cycle.iter().map(|m| format!("`{m}`")).collect();
        origins.push(format!("the shared types of {}", names.join(", ")));
    }
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    for (index, file) in out.iter().enumerate() {
        let Some(first) = taken.insert(file.path.to_ascii_lowercase(), index) else { continue };
        let (first_path, first_origin) = (&out[first].path, &origins[first]);
        return Err(if *first_path == file.path {
            format!("{first_origin} and {} would both be written to `{first_path}`", origins[index])
        } else {
            format!(
                "{first_origin} would be written to `{first_path}` and {} to `{}`, one file where names ignore case",
                origins[index], file.path
            )
        });
    }
    Ok(out)
}

/// One module's file. A globals module is a declarations file (`declare` is for definitions, which a module file is
/// not).
pub fn module_file(ir: &Ir, module: &Module) -> Result<String, String> {
    module_file_in(ir, module, &Layout::of(ir)?)
}

fn header(ir: &Ir) -> String {
    format!("-- GENERATED by mlua-ir-gen from the schema of runtime {}. Do not edit.\n", ir.version)
}

fn module_file_in(ir: &Ir, module: &Module, layout: &Layout) -> Result<String, String> {
    Ok(match module.kind {
        ModuleKind::Globals => format!("{}\n{}{}{}", header(ir), luau::PRELUDE, referenced_types(ir, module), luau::module_section(ir, module)),
        ModuleKind::Require => format!("--!strict\n{}\n{}", header(ir), require_module(ir, module, layout)?),
    })
}

/// The definitions of the types a globals module names that other modules own, and of every type those name in
/// turn, as a declarations file writes them: a globals file is read on its own (`--definitions`), with nothing else
/// to define them.
fn referenced_types(ir: &Ir, module: &Module) -> String {
    let mut pending: Vec<String> = Vec::new();
    for f in &module.functions {
        function_names(f, &mut pending);
    }
    for c in &module.constants {
        names_in(&c.ty, &mut pending);
    }
    for def in owned_types(ir, module) {
        body_names(&def.body, &mut pending);
    }
    let mut seen = BTreeSet::new();
    let mut defs: Vec<&TypeDef> = Vec::new();
    while let Some(name) = pending.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(def) = ir.type_def(&name) else { continue };
        if def.module.is_none() {
            // a type no module owns is the globals' own, written by their section
            continue;
        }
        body_names(&def.body, &mut pending);
        defs.push(def);
    }
    defs.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = String::new();
    for def in defs {
        out.push_str(&luau::type_def(def));
        out.push('\n');
    }
    out
}

/// The named types a type mentions, by their qualified names.
fn names_in(ty: &Ty, out: &mut Vec<String>) {
    match ty {
        Ty::Named { name } => out.push(name.clone()),
        Ty::Optional { inner } => names_in(inner, out),
        Ty::List { item } => names_in(item, out),
        Ty::Map { key, value } => {
            names_in(key, out);
            names_in(value, out);
        }
        Ty::Union { members } => members.iter().for_each(|m| names_in(m, out)),
        Ty::Function { params, returns } => {
            params.iter().for_each(|p| names_in(&p.ty, out));
            returns_names(returns, out);
        }
        Ty::Stream { item, error } => {
            names_in(item, out);
            names_in(error, out);
        }
        _ => {}
    }
}

fn returns_names(returns: &mlua_ir::ir::Returns, out: &mut Vec<String>) {
    use mlua_ir::ir::Returns;
    match returns {
        Returns::None => {}
        Returns::One { ty } => names_in(ty, out),
        Returns::Many { tys } => tys.iter().for_each(|t| names_in(t, out)),
        Returns::Fallible { ok, err } => {
            names_in(ok, out);
            names_in(err, out);
        }
    }
}

fn function_names(f: &Function, out: &mut Vec<String>) {
    f.params.iter().for_each(|p| names_in(&p.ty, out));
    returns_names(&f.returns, out);
    if let Some(raised) = &f.raises {
        names_in(raised, out);
    }
}

fn body_names(body: &TypeBody, out: &mut Vec<String>) {
    match body {
        TypeBody::Record { fields } | TypeBody::Options { fields } => fields.iter().for_each(|f| names_in(&f.ty, out)),
        TypeBody::StringEnum { .. } => {}
        TypeBody::TaggedUnion { variants, .. } => variants.iter().flat_map(|v| &v.fields).for_each(|f| names_in(&f.ty, out)),
        TypeBody::Error { variants, common, .. } => {
            variants.iter().flat_map(|v| &v.fields).chain(common).for_each(|f| names_in(&f.ty, out));
        }
        TypeBody::Object { fields, methods, statics } => {
            fields.iter().for_each(|f| names_in(&f.ty, out));
            methods.iter().chain(statics).for_each(|m| function_names(m, out));
        }
        TypeBody::Alias { ty } => names_in(ty, out),
    }
}

/// How the module files reach each other's types. A module names another's type through a `require` of that
/// module's file; two modules that name each other's types would `require` each other, which luau-lsp refuses. So
/// the modules of such a cycle keep their types in one shared file instead (`_shared/<modules>.luau`, the types
/// under their qualified names), which each of them requires and re-exports under the short names: the shared file
/// requires only modules outside the cycle, and none of those requires back into it.
struct Layout {
    /// For each module in a cycle, the modules of its cycle (itself included).
    cycle_of: BTreeMap<String, BTreeSet<String>>,
}

impl Layout {
    fn of(ir: &Ir) -> Result<Layout, String> {
        let plain = Layout { cycle_of: BTreeMap::new() };
        let mut requires: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for module in ir.modules.iter().filter(|m| m.kind == ModuleKind::Require) {
            path(module)?;
            requires.insert(module.name.clone(), render(ir, module, &plain).foreign);
        }
        let reaches = |from: &str, to: &str| -> bool {
            let mut stack = vec![from.to_owned()];
            let mut seen = BTreeSet::new();
            while let Some(at) = stack.pop() {
                for next in requires.get(&at).into_iter().flatten() {
                    if next == to {
                        return true;
                    }
                    if seen.insert(next.clone()) {
                        stack.push(next.clone());
                    }
                }
            }
            false
        };
        let mut cycle_of = BTreeMap::new();
        for name in requires.keys() {
            let cycle: BTreeSet<String> =
                requires.keys().filter(|other| *other == name || (reaches(name, other) && reaches(other, name))).cloned().collect();
            if cycle.len() > 1 {
                cycle_of.insert(name.clone(), cycle);
            }
        }
        Ok(Layout { cycle_of })
    }

    fn cycle(&self, module: &str) -> Option<&BTreeSet<String>> {
        self.cycle_of.get(module)
    }

    /// Every cycle, once.
    fn cycles(&self) -> BTreeSet<&BTreeSet<String>> {
        self.cycle_of.values().collect()
    }
}

/// The shared file of a cycle of modules.
fn shared_path(cycle: &BTreeSet<String>) -> String {
    let names: Vec<String> = cycle.iter().map(|m| module_prefix(m)).collect();
    format!("_shared/{}.luau", names.join("__"))
}

/// The local a cycle's shared file is required as, unless a module the file requires is required as that (see
/// [`shared_local`]).
const SHARED: &str = "shared_types";

/// What a file's names of the shared file's types are written with, until the local it is required as is known.
const SHARED_MARK: &str = "\u{0}shared\u{0}";

/// The local a cycle's shared file is required as: [`SHARED`], with `_` added for as long as one of the modules the
/// file requires (`foreign`) is required as that, so that neither `local` hides the other.
fn shared_local(foreign: &BTreeSet<String>) -> String {
    let mut local = SHARED.to_owned();
    while foreign.iter().any(|f| module_prefix(f) == local) {
        local.push('_');
    }
    local
}

/// What a file says, before its `require`s are known.
struct Rendered {
    types: String,
    body: String,
    /// The modules whose files it requires for their types.
    foreign: BTreeSet<String>,
    /// Whether it names a type of its cycle's shared file.
    shared: bool,
}

/// How a file names the type `qualified`, and what it then requires: `here` is the module the file is (`None` for a
/// cycle's shared file), `cycle` the modules whose types are in the shared file.
fn name_type(
    ir: &Ir,
    qualified: &str,
    here: Option<&str>,
    cycle: Option<&BTreeSet<String>>,
    foreign: &RefCell<BTreeSet<String>>,
    shared: &RefCell<bool>,
) -> String {
    let Some(def) = ir.type_def(qualified) else { return qualified.to_owned() };
    let Some(owner) = def.module.as_deref() else { return def.short_name.clone() };
    let in_cycle = cycle.is_some_and(|c| c.contains(owner));
    match here {
        Some(module) if owner == module => def.short_name.clone(),
        None if in_cycle => qualified.to_owned(),
        Some(_) if in_cycle => {
            *shared.borrow_mut() = true;
            format!("{SHARED_MARK}.{qualified}")
        }
        _ => {
            foreign.borrow_mut().insert(owner.to_owned());
            format!("{}.{}", module_prefix(owner), def.short_name)
        }
    }
}

/// A module's types and table, with every type named as `layout` says.
fn render(ir: &Ir, module: &Module, layout: &Layout) -> Rendered {
    let foreign = RefCell::new(BTreeSet::<String>::new());
    let shared = RefCell::new(false);
    let cycle = layout.cycle(&module.name);
    let names = |qualified: &str| name_type(ir, qualified, Some(&module.name), cycle, &foreign, &shared);
    let cx = Cx { names: &names, objects: Objects::Table };

    let mut types = String::new();
    for def in owned_types(ir, module) {
        if cycle.is_some() {
            // the type is defined in the cycle's shared file: exported here under its short name
            *shared.borrow_mut() = true;
            for (short, qualified) in exported_names(def) {
                if short == def.short_name {
                    doc(&mut types, def.doc.as_deref(), "");
                }
                let _ = writeln!(types, "export type {short} = {SHARED_MARK}.{qualified}\n");
            }
        } else {
            types.push_str(&luau::type_def_in(def, &cx));
            types.push('\n');
        }
    }
    let mut body = String::new();
    doc(&mut body, module.doc.as_deref(), "");
    let _ = writeln!(body, "local {OWN} = {{}}\n");
    for c in &module.constants {
        constant(&mut body, OWN, c, &cx);
    }
    for f in &module.functions {
        stub(&mut body, OWN, f, &cx);
    }
    for export in &module.objects {
        let Some(TypeBody::Object { statics, .. }) = ir.type_def(&export.type_name).map(|d| &d.body) else { continue };
        let target = member(OWN, &export.name);
        let _ = writeln!(body, "{target} = {{}}\n");
        for s in statics {
            stub(&mut body, &target, s, &cx);
        }
    }
    Rendered { types, body, foreign: foreign.into_inner(), shared: shared.into_inner() }
}

/// The names a type definition exports, short and qualified: an error type exports its kinds too.
fn exported_names(def: &TypeDef) -> Vec<(String, String)> {
    let mut names = vec![(def.short_name.clone(), def.name.clone())];
    if matches!(def.body, TypeBody::Error { .. }) {
        names.insert(0, (format!("{}Kind", def.short_name), format!("{}Kind", def.name)));
    }
    names
}

/// What the module's own table is called, decided once every foreign module is known: written as this marker.
const OWN: &str = "\u{0}own\u{0}";

/// The local a module's own table is: the last part of its name, unless that is a keyword, a name the stubs call,
/// or what a foreign module or the shared file is required as (`shared`, given only when the file requires it), and
/// else `module`, with `_` added for as long as that is taken.
fn own_local(module: &Module, foreign: &BTreeSet<String>, shared: Option<&str>) -> String {
    let taken = |name: &str| shared == Some(name) || foreign.iter().any(|f| module_prefix(f) == name);
    let last = module.name.rsplit(['/', ':']).next().unwrap_or("module");
    let local = module_prefix(last);
    if is_identifier(&local) && !is_reserved(&local) && !taken(&local) {
        return local;
    }
    let mut local = "module".to_owned();
    while taken(&local) {
        local.push('_');
    }
    local
}

fn is_reserved(name: &str) -> bool {
    luau::KEYWORDS.contains(&name) || matches!(name, "error" | "require" | "type" | "typeof")
}

/// The `require`s of a file at `from` for the modules it names types of, and of its cycle's shared file (with the
/// local it is required as).
fn requires(ir: &Ir, from: &str, foreign: &BTreeSet<String>, shared: Option<(&BTreeSet<String>, &str)>) -> Result<String, String> {
    let mut out = String::new();
    if let Some((cycle, local)) = shared {
        let _ = writeln!(out, "local {local} = require({})", quoted(&relative(from, &shared_path(cycle))));
    }
    for other in foreign {
        // by the path between the two files: a module that is not scoped (`std:names`) has no alias to be required by
        let target = match ir.modules.iter().find(|m| m.name == *other) {
            Some(m) => path(m)?,
            None => format!("{}.luau", module_prefix(other)),
        };
        let _ = writeln!(out, "local {} = require({})", module_prefix(other), quoted(&relative(from, &target)));
    }
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

fn require_module(ir: &Ir, module: &Module, layout: &Layout) -> Result<String, String> {
    let rendered = render(ir, module, layout);
    let shared_local = shared_local(&rendered.foreign);
    let shared = layout.cycle(&module.name).filter(|_| rendered.shared).map(|cycle| (cycle, shared_local.as_str()));
    let local = own_local(module, &rendered.foreign, shared.map(|(_, local)| local));
    let mut out = requires(ir, &path(module)?, &rendered.foreign, shared)?;
    let uses_streams = rendered.types.contains("mlua_Stream<") || rendered.body.contains("mlua_Stream<");
    if uses_streams {
        out.push_str(luau::PRELUDE);
        out.push('\n');
    }
    out.push_str(&rendered.types.replace(SHARED_MARK, &shared_local));
    out.push_str(&rendered.body.replace(OWN, &local).replace(SHARED_MARK, &shared_local));
    let _ = writeln!(out, "return {local}");
    Ok(out)
}

/// The shared file of a cycle: every type its modules own, under their qualified names.
fn shared_file(ir: &Ir, cycle: &BTreeSet<String>) -> Result<String, String> {
    let foreign = RefCell::new(BTreeSet::<String>::new());
    let shared = RefCell::new(false);
    let names = |qualified: &str| name_type(ir, qualified, None, Some(cycle), &foreign, &shared);
    let cx = Cx { names: &names, objects: Objects::Table };
    let mut types = String::new();
    for module in ir.modules.iter().filter(|m| cycle.contains(&m.name)) {
        for def in owned_types(ir, module) {
            types.push_str(&luau::type_def_in(def, &cx));
            types.push('\n');
        }
    }
    let names: Vec<&str> = cycle.iter().map(String::as_str).collect();
    let mut out = format!(
        "--!strict\n{}-- The types of {}, which name each other's: in one file, so that no module file requires another \
         that requires it back.\n\n",
        header(ir),
        names.join(", ")
    );
    out.push_str(&requires(ir, &shared_path(cycle), &foreign.into_inner(), None)?);
    if types.contains("mlua_Stream<") {
        out.push_str(luau::PRELUDE);
        out.push('\n');
    }
    out.push_str(&types);
    out.push_str("return {}\n");
    Ok(out)
}

/// `target.name`, or `target["name"]` for a name an identifier cannot hold.
fn member(target: &str, name: &str) -> String {
    if is_identifier(name) && !luau::KEYWORDS.contains(&name) { format!("{target}.{name}") } else { format!("{target}[{}]", quoted(name)) }
}

fn constant(out: &mut String, target: &str, c: &Constant, cx: &Cx) {
    doc(out, c.doc.as_deref(), "");
    let _ = writeln!(out, "{} = (nil :: any) :: {}\n", member(target, &c.name), ty_in(&c.ty, cx));
}

/// A stub's parameters. One named `error` is written `error_`: the stub's body calls `error`, which it would hide.
fn decl_params(ps: &[Param], cx: &Cx) -> String {
    ps.iter()
        .map(|p| {
            if p.variadic {
                format!("...: {}", ty_in(&p.ty, cx))
            } else if p.name == "error" {
                param(&Param { name: "error_".to_owned(), ..p.clone() }, cx)
            } else {
                param(p, cx)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A function of the module as a stub: its signature, and a body that says it is not implemented.
fn stub(out: &mut String, target: &str, f: &Function, cx: &Cx) {
    doc(out, function_doc(f, raises(f, cx)).as_deref(), "");
    let returns = returns_in(&f.returns, cx);
    let params = decl_params(&f.params, cx);
    if is_identifier(&f.name) && !luau::KEYWORDS.contains(&f.name.as_str()) {
        let _ = writeln!(out, "function {target}.{}({params}): {returns}", f.name);
    } else {
        let _ = writeln!(out, "{} = function({params}): {returns}", member(target, &f.name));
    }
    out.push_str("\terror(\"not implemented\")\nend\n\n");
}

#[cfg(test)]
mod tests {
    use mlua_ir::ir::{
        Constant, EnumVariant, Field, Function, Ir, Module, ModuleKind, ObjectExport, Param, Returns, Ty, TypeBody, TypeDef,
        Variant,
    };

    use super::*;

    fn function(name: &str, params: Vec<Param>, returns: Returns) -> Function {
        Function { name: name.into(), doc: Some(format!("Does {name}.")), params, returns, raises: None, is_async: false }
    }

    fn param(name: &str, ty: Ty) -> Param {
        Param { name: name.into(), ty, optional: false, variadic: false }
    }

    fn module(name: &str, functions: Vec<Function>) -> Module {
        Module { name: name.into(), kind: ModuleKind::Require, doc: Some("A module.".into()), functions, constants: vec![], objects: vec![] }
    }

    fn type_def(module: &str, short: &str, body: TypeBody) -> TypeDef {
        TypeDef {
            name: mlua_ir::ir::qualified_name(Some(module), short),
            short_name: short.into(),
            module: Some(module.into()),
            rust: short.into(),
            doc: None,
            body,
        }
    }

    fn ir(modules: Vec<Module>, types: Vec<TypeDef>) -> Ir {
        Ir { version: "9.9.9".into(), modules, types }
    }

    fn fs_error() -> TypeDef {
        type_def(
            "@neoc/fs",
            "FsError",
            TypeBody::Error {
                tag: "kind".into(),
                variants: vec![Variant {
                    tag_value: "not_found".into(),
                    doc: None,
                    fields: vec![Field { name: "path".into(), doc: None, ty: Ty::String, default: None, readonly: false }],
                }],
                common: vec![],
            },
        )
    }

    #[test]
    fn a_file_goes_where_its_name_says_and_a_scope_is_an_alias() {
        let path_of = |name: &str| path(&module(name, vec![])).expect("a file");
        assert_eq!(path_of("@neoc/fs"), "neoc/fs.luau");
        assert_eq!(path_of("@lute/net/client"), "lute/net/client.luau");
        assert_eq!(path_of("std:text"), "std/text.luau");
        assert_eq!(path_of("@neoc/fs-extra"), "neoc/fs-extra.luau");
        assert_eq!(path_of("@demo/fs.v2"), "demo/fs.v2.luau", "a dot stays: require-by-string reads the name as it is");
        assert_eq!(path_of("@a/b c"), "a/b_c.luau");
        for climbing in ["@a/../b", "@a/./b", "@a//b", "@..", "std:.."] {
            assert_eq!(
                path(&module(climbing, vec![])),
                Err(format!("the module name `{climbing}` has an empty, `.` or `..` part, which no file can be named by")),
                "a name cannot climb out of the definitions folder"
            );
        }
        let globals = Module { kind: ModuleKind::Globals, ..module("globals", vec![]) };
        assert_eq!(path(&globals).expect("a file"), "globals.d.luau");
        assert!(path(&Module { kind: ModuleKind::Globals, ..module("..", vec![]) }).is_err());
        assert!(files(&ir(vec![module("@a/../b", vec![])], vec![])).is_err(), "no file is written for such a name");
        assert_eq!(alias("@neoc/fs"), Some("neoc"));
        assert_eq!(alias("@lute/net/client"), Some("lute"));
        assert_eq!(alias("std:text"), None, "a name that is not scoped has no alias to be required by");
        assert_eq!(alias("@neoc"), None);
    }

    #[test]
    fn the_luaurc_has_an_alias_for_every_scope() {
        let schema = ir(vec![module("@neoc/fs", vec![]), module("@neoc/net", vec![]), module("@lute/time", vec![]), module("std:text", vec![])], vec![]);
        let rc: serde_json::Value = serde_json::from_str(&luaurc(&schema, "../definitions/")).expect("json");
        assert_eq!(rc, serde_json::json!({ "aliases": { "lute": "../definitions/lute", "neoc": "../definitions/neoc" } }));
    }

    #[test]
    fn a_scoped_module_is_a_lute_style_file_with_short_type_names() {
        let mut read = function(
            "read",
            vec![param("path", Ty::String)],
            Returns::Fallible { ok: Ty::String, err: Ty::named("neoc_fs_FsError") },
        );
        read.doc = Some("The text of a file.".into());
        let mut fs = module("@neoc/fs", vec![read]);
        fs.constants.push(Constant { name: "SEP".into(), doc: Some("The separator.".into()), ty: Ty::String });
        let text = module_file(&ir(vec![fs.clone()], vec![fs_error()]), &fs).expect("a file");
        assert!(text.starts_with("--!strict\n-- GENERATED by mlua-ir-gen from the schema of runtime 9.9.9. Do not edit.\n"), "{text}");
        for expected in [
            "export type FsErrorKind = \"not_found\"",
            "export type FsError =\n\t{ kind: \"not_found\", path: string }",
            "--- A module.\nlocal fs = {}",
            "--- The separator.\nfs.SEP = (nil :: any) :: string",
            "--- The text of a file.\nfunction fs.read(path: string): (string?, FsError?)\n\terror(\"not implemented\")\nend",
        ] {
            assert!(text.contains(expected), "{expected}\n---\n{text}");
        }
        assert!(text.ends_with("return fs\n"), "{text}");
        assert!(!text.contains("neoc_fs") && !text.contains('@'), "no qualified name, no scope: {text}");
        assert!(!text.contains("declare"), "a module file declares nothing");
    }

    #[test]
    fn a_name_luau_reserves_is_written_so_it_parses() {
        let hard = function("end", vec![param("in", Ty::Number), param("then", Ty::String)], Returns::None);
        let mut spread = param("rest", Ty::String);
        spread.variadic = true;
        let join = function("join", vec![param("sep", Ty::String), spread], Returns::One { ty: Ty::String });
        let m = module("@neoc/text", vec![hard, join]);
        let text = module_file(&ir(vec![m.clone()], vec![]), &m).expect("a file");
        assert!(text.contains("text[\"end\"] = function(in_: number, then_: string): ()"), "{text}");
        assert!(text.contains("function text.join(sep: string, ...: string): string"), "{text}");
    }

    #[test]
    fn a_userdata_is_a_table_type_and_its_statics_hang_off_the_module() {
        let counter = type_def(
            "@neoc/count",
            "Counter",
            TypeBody::Object {
                fields: vec![Field { name: "value".into(), doc: Some("The value.".into()), ty: Ty::Number, default: None, readonly: true }],
                methods: vec![function("add", vec![param("n", Ty::Number)], Returns::One { ty: Ty::Number })],
                statics: vec![function("new", vec![], Returns::One { ty: Ty::named("neoc_count_Counter") })],
            },
        );
        let mut m = module("@neoc/count", vec![]);
        m.objects.push(ObjectExport { name: "Counter".into(), type_name: "neoc_count_Counter".into() });
        let text = module_file(&ir(vec![m.clone()], vec![counter]), &m).expect("a file");
        for expected in [
            "export type Counter = {\n\t--- The value. Read-only.\n\tvalue: number,\n\t--- Does add.\n\tadd: (self: Counter, n: number) -> number,\n}",
            "count.Counter = {}",
            "function count.Counter.new(): Counter",
        ] {
            assert!(text.contains(expected), "{expected}\n---\n{text}");
        }
        assert!(!text.contains("extern"), "a module file cannot declare an extern type: {text}");
    }

    #[test]
    fn a_stream_brings_its_type_and_a_string_enum_its_choices() {
        let level = type_def(
            "@neoc/log",
            "Level",
            TypeBody::StringEnum { variants: vec![EnumVariant { value: "info".into(), doc: None }, EnumVariant { value: "warn".into(), doc: None }] },
        );
        let tail = function(
            "tail",
            vec![param("level", Ty::named("neoc_log_Level"))],
            Returns::One { ty: Ty::Stream { item: Box::new(Ty::String), error: Box::new(Ty::Never) } },
        );
        let m = module("@neoc/log", vec![tail]);
        let text = module_file(&ir(vec![m.clone()], vec![level]), &m).expect("a file");
        assert!(text.contains("export type mlua_Stream<T, E> = {"), "{text}");
        assert!(text.contains("export type Level = \"info\" | \"warn\""), "{text}");
        assert!(text.contains("function log.tail(level: Level): mlua_Stream<string, never>"), "{text}");
    }

    #[test]
    fn another_module_s_type_is_reached_through_the_path_between_the_files() {
        let mut open = function("open", vec![], Returns::Fallible { ok: Ty::String, err: Ty::named("neoc_fs_FsError") });
        open.doc = None;
        let net = module("@neoc/net", vec![open]);
        let fs = module("@neoc/fs", vec![]);
        let schema = ir(vec![fs, net.clone()], vec![fs_error()]);
        let text = module_file(&schema, &net).expect("a file");
        assert!(text.contains("local neoc_fs = require(\"./fs\")"), "{text}");
        assert!(text.contains("function net.open(): (string?, neoc_fs.FsError?)"), "{text}");
        assert!(!text.contains("export type FsError"), "the type is exported by its own module: {text}");
        assert_eq!(relative("vnd/bollard.luau", "std/names.luau"), "../std/names");
        assert_eq!(relative("neoc/net.luau", "neoc/fs.luau"), "./fs");
        assert_eq!(relative("net.luau", "lute/fs.luau"), "./lute/fs");
        assert_eq!(relative("a/b/c.luau", "d.luau"), "../../d");
    }

    #[test]
    fn a_globals_module_stays_a_declarations_file() {
        let globals = Module {
            kind: ModuleKind::Globals,
            functions: vec![function("uptime", vec![], Returns::One { ty: Ty::Number })],
            ..module("globals", vec![])
        };
        let schema = ir(vec![globals.clone()], vec![]);
        let all = files(&schema).expect("the files");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].path, "globals.d.luau");
        assert!(all[0].contents.contains("declare function uptime(): number"), "{}", all[0].contents);
    }

    #[test]
    fn a_parameter_named_error_does_not_hide_the_stub_s_error() {
        let report = function("report", vec![param("error", Ty::String), param("then", Ty::Number)], Returns::None);
        let m = module("@neoc/log", vec![report]);
        let text = module_file(&ir(vec![m.clone()], vec![]), &m).expect("a file");
        assert!(text.contains("function log.report(error_: string, then_: number): ()\n\terror(\"not implemented\")"), "{text}");
    }

    #[test]
    fn the_module_s_own_table_is_called_module_when_its_name_is_taken() {
        // a reserved word, the stub's `error`, and the name a foreign module is required as
        for (name, other) in [("@x/end", None), ("@x/error", None), ("@x/fs", Some("@fs"))] {
            let mut uses = function("uses", vec![], Returns::None);
            if let Some(other) = other {
                uses.params.push(param("e", Ty::named(mlua_ir::ir::qualified_name(Some(other), "E"))));
            }
            let m = module(name, vec![uses]);
            let mut modules = vec![m.clone()];
            let mut types = vec![];
            if let Some(other) = other {
                modules.push(module(other, vec![]));
                types.push(type_def(other, "E", TypeBody::Alias { ty: Ty::String }));
            }
            let text = module_file(&ir(modules, types), &m).expect("a file");
            assert!(text.contains("local module = {}") && text.ends_with("return module\n"), "{name}: {text}");
        }
    }

    #[test]
    fn a_type_the_schema_does_not_define_is_written_by_its_name() {
        let f = function("odd", vec![param("x", Ty::named("nowhere_Thing"))], Returns::None);
        let m = module("@neoc/odd", vec![f]);
        let text = module_file(&ir(vec![m.clone()], vec![]), &m).expect("a file");
        assert!(text.contains("function odd.odd(x: nowhere_Thing): ()"), "{text}");
    }

    #[test]
    fn modules_that_name_each_other_s_types_share_one_file_of_types() {
        let ball = type_def(
            "@demo/pong",
            "Ball",
            TypeBody::Record {
                fields: vec![
                    Field { name: "speed".into(), doc: None, ty: Ty::Number, default: None, readonly: false },
                    Field { name: "lost".into(), doc: None, ty: Ty::optional(Ty::named("neoc_fs_FsError")), default: None, readonly: false },
                ],
            },
        );
        let paddle = type_def(
            "@demo/ping",
            "Paddle",
            TypeBody::Record { fields: vec![Field { name: "last".into(), doc: None, ty: Ty::optional(Ty::named("demo_pong_Ball")), default: None, readonly: false }] },
        );
        let err = type_def(
            "@demo/ping",
            "Miss",
            TypeBody::Error { tag: "kind".into(), variants: vec![Variant { tag_value: "net".into(), doc: None, fields: vec![] }], common: vec![] },
        );
        let fs = fs_error();
        let mut ping = module("@demo/ping", vec![function("hit", vec![param("ball", Ty::named("demo_pong_Ball"))], Returns::One { ty: Ty::named("demo_ping_Paddle") })]);
        ping.functions.push(function("miss", vec![], Returns::Fallible { ok: Ty::Boolean, err: Ty::named("demo_ping_Miss") }));
        let pong = module(
            "@demo/pong",
            vec![function("bounce", vec![param("paddle", Ty::named("demo_ping_Paddle"))], Returns::Fallible { ok: Ty::named("demo_pong_Ball"), err: Ty::named("neoc_fs_FsError") })],
        );
        let alone = module("@demo/alone", vec![function("serve", vec![], Returns::One { ty: Ty::named("demo_pong_Ball") })]);
        let schema = ir(vec![module("@neoc/fs", vec![]), alone, ping, pong], vec![ball, paddle, err, fs]);
        let all = files(&schema).expect("the files");
        let file = |path: &str| all.iter().find(|f| f.path == path).map(|f| f.contents.clone()).unwrap_or_else(|| panic!("{path} in {all:?}"));

        let shared = file("_shared/demo_ping__demo_pong.luau");
        for expected in [
            "local neoc_fs = require(\"../neoc/fs\")",
            "export type demo_ping_MissKind = \"net\"",
            "export type demo_ping_Paddle = {\n\tlast: demo_pong_Ball?,\n}",
            "export type demo_pong_Ball = {\n\tspeed: number,\n\tlost: neoc_fs.FsError?,\n}",
        ] {
            assert!(shared.contains(expected), "{expected}\n---\n{shared}");
        }
        assert!(shared.ends_with("return {}\n") && !shared.contains("require(\"../demo/"), "{shared}");

        let ping = file("demo/ping.luau");
        for expected in [
            "local shared_types = require(\"../_shared/demo_ping__demo_pong\")",
            "export type MissKind = shared_types.demo_ping_MissKind",
            "export type Miss = shared_types.demo_ping_Miss",
            "export type Paddle = shared_types.demo_ping_Paddle",
            "function ping.hit(ball: shared_types.demo_pong_Ball): Paddle",
        ] {
            assert!(ping.contains(expected), "{expected}\n---\n{ping}");
        }
        assert!(!ping.contains("require(\"./pong\")"), "the cycle is broken: {ping}");
        let pong = file("demo/pong.luau");
        assert!(pong.contains("local neoc_fs = require(\"../neoc/fs\")") && !pong.contains("require(\"./ping\")"), "{pong}");
        assert!(pong.contains("function pong.bounce(paddle: shared_types.demo_ping_Paddle): (Ball?, neoc_fs.FsError?)"), "{pong}");
        // a module outside the cycle requires the owner's file as before
        let alone = file("demo/alone.luau");
        assert!(alone.contains("local demo_pong = require(\"./pong\")") && alone.contains("function alone.serve(): demo_pong.Ball"), "{alone}");
    }

    #[test]
    fn a_globals_file_defines_the_types_it_names_that_other_modules_own() {
        let point = type_def(
            "@neoc/geo",
            "Point",
            TypeBody::Record { fields: vec![Field { name: "near".into(), doc: None, ty: Ty::optional(Ty::named("neoc_geo_Place")), default: None, readonly: false }] },
        );
        let place = type_def("@neoc/geo", "Place", TypeBody::Alias { ty: Ty::List { item: Box::new(Ty::named("neoc_geo_Point")) } });
        let fs = fs_error();
        let mut here = function("here", vec![param("hint", Ty::Map { key: Box::new(Ty::String), value: Box::new(Ty::named("neoc_fs_FsError")) })], Returns::One { ty: Ty::named("neoc_geo_Point") });
        here.raises = Some(Ty::named("neoc_fs_FsError"));
        let globals = Module {
            kind: ModuleKind::Globals,
            functions: vec![here],
            constants: vec![Constant { name: "ORIGIN".into(), doc: None, ty: Ty::Union { members: vec![Ty::named("neoc_geo_Point"), Ty::Nil] } }],
            ..module("globals", vec![])
        };
        let schema = ir(vec![globals.clone(), module("@neoc/geo", vec![]), module("@neoc/fs", vec![])], vec![fs, place, point]);
        let text = module_file(&schema, &globals).expect("a file");
        for expected in ["export type neoc_geo_Point = {", "export type neoc_geo_Place = { neoc_geo_Point }", "export type neoc_fs_FsError =", "declare function here(hint: { [string]: neoc_fs_FsError }): neoc_geo_Point"] {
            assert!(text.contains(expected), "{expected}\n---\n{text}");
        }
        assert_eq!(text.matches("export type neoc_geo_Point =").count(), 1, "each type once: {text}");
    }

    #[test]
    fn a_globals_file_follows_every_shape_to_the_types_it_names() {
        let named = |n: &str| Ty::named(format!("neoc_x_{n}"));
        let def = |short: &str, body: TypeBody| type_def("@neoc/x", short, body);
        let field = |name: &str, ty: Ty| Field { name: name.into(), doc: None, ty, default: None, readonly: false };
        let types = vec![
            def("A", TypeBody::StringEnum { variants: vec![EnumVariant { value: "a".into(), doc: None }] }),
            def("B", TypeBody::TaggedUnion { tag: "t".into(), variants: vec![Variant { tag_value: "b".into(), doc: None, fields: vec![field("a", named("A"))] }] }),
            def(
                "C",
                TypeBody::Object {
                    fields: vec![field("b", named("B"))],
                    methods: vec![function("m", vec![], Returns::Many { tys: vec![named("D"), Ty::Nil] })],
                    statics: vec![function("new", vec![], Returns::None)],
                },
            ),
            def("D", TypeBody::Options { fields: vec![field("e", named("E"))] }),
            def("E", TypeBody::Alias { ty: Ty::Stream { item: Box::new(named("F")), error: Box::new(Ty::Never) } }),
            def("F", TypeBody::Record { fields: vec![] }),
            // owned by no module: the globals' own, written by their section
            TypeDef { name: "Mine".into(), short_name: "Mine".into(), module: None, rust: "Mine".into(), doc: None, body: TypeBody::Alias { ty: named("A") } },
        ];
        let callback = Ty::Function { params: vec![param("c", named("C"))], returns: Box::new(Returns::None) };
        let globals = Module {
            kind: ModuleKind::Globals,
            functions: vec![function("run", vec![param("f", callback)], Returns::Fallible { ok: Ty::named("Mine"), err: Ty::String })],
            ..module("globals", vec![])
        };
        let schema = ir(vec![globals.clone(), module("@neoc/x", vec![])], types);
        let text = module_file(&schema, &globals).expect("a file");
        for short in ["A", "B", "C", "D", "E", "F"] {
            assert!(text.contains(&format!(" neoc_x_{short} ")), "{short}: {text}");
        }
        assert!(text.contains("declare extern type neoc_x_C with") && text.contains("export type Mine = neoc_x_A"), "{text}");
        assert_eq!(text.matches("export type Mine =").count(), 1, "{text}");
    }

    /// `@demo/ping` and `pong` (`@demo/pong` unless named), which name each other's types, and `others`; `spin`
    /// gives `pong` a function that returns the type `Spin` of `@shared/types`, required as `shared_types`.
    fn ping_pong_named(pong: &str, spin: bool, others: Vec<Module>, mut types: Vec<TypeDef>) -> Ir {
        let ball_name = mlua_ir::ir::qualified_name(Some(pong), "Ball");
        let ball = type_def(pong, "Ball", TypeBody::Record { fields: vec![] });
        let paddle = type_def(
            "@demo/ping",
            "Paddle",
            TypeBody::Record { fields: vec![Field { name: "last".into(), doc: None, ty: Ty::named(&ball_name), default: None, readonly: false }] },
        );
        let ping = module("@demo/ping", vec![function("hit", vec![param("ball", Ty::named(&ball_name))], Returns::None)]);
        let mut pong = module(pong, vec![function("bounce", vec![param("paddle", Ty::named("demo_ping_Paddle"))], Returns::None)]);
        let mut modules = vec![ping];
        if spin {
            pong.functions.push(function("spin", vec![], Returns::One { ty: Ty::named("shared_types_Spin") }));
            modules.push(module("@shared/types", vec![]));
            types.push(type_def("@shared/types", "Spin", TypeBody::Alias { ty: Ty::String }));
        }
        modules.push(pong);
        modules.extend(others);
        types.extend([ball, paddle]);
        ir(modules, types)
    }

    fn ping_pong(others: Vec<Module>, types: Vec<TypeDef>) -> Ir {
        ping_pong_named("@demo/pong", false, others, types)
    }

    #[test]
    fn the_folder_of_the_shared_files_is_no_module_s() {
        for name in ["@_shared/demo_ping__demo_pong", "@_Shared/other", "_shared:x"] {
            assert_eq!(
                files(&ping_pong(vec![module(name, vec![])], vec![])),
                Err(format!("the module name `{name}` is in the folder `_shared`, which holds the types of modules that name each other's")),
            );
        }
        assert!(path(&module("@demo/_shared", vec![])).is_ok(), "only the top folder is taken");
    }

    #[test]
    fn two_modules_never_go_to_one_file() {
        let globals = |name: &str| Module { kind: ModuleKind::Globals, ..module(name, vec![]) };
        for (first, second, message) in [
            (module("@demo/fs", vec![]), module("demo:fs", vec![]), "`@demo/fs` and `demo:fs` would both be written to `demo/fs.luau`"),
            (module("@a/b c", vec![]), module("@a/b_c", vec![]), "`@a/b c` and `@a/b_c` would both be written to `a/b_c.luau`"),
            (globals("x"), module("x.d", vec![]), "`x` and `x.d` would both be written to `x.d.luau`"),
            (
                module("@demo/Fs", vec![]),
                module("@demo/fs", vec![]),
                "`@demo/Fs` would be written to `demo/Fs.luau` and `@demo/fs` to `demo/fs.luau`, one file where names ignore case",
            ),
        ] {
            assert_eq!(files(&ir(vec![first, second], vec![])), Err(message.to_owned()));
        }
    }

    #[test]
    fn a_cycle_s_shared_file_is_required_as_a_name_no_other_require_has() {
        let all = files(&ping_pong_named("@demo/pong", true, vec![], vec![])).expect("the files");
        let pong = &all.iter().find(|f| f.path == "demo/pong.luau").expect("pong's file").contents;
        for expected in [
            "local shared_types_ = require(\"../_shared/demo_ping__demo_pong\")",
            "local shared_types = require(\"../shared/types\")",
            "export type Ball = shared_types_.demo_pong_Ball",
            "function pong.bounce(paddle: shared_types_.demo_ping_Paddle): ()",
            "function pong.spin(): shared_types.Spin",
        ] {
            assert!(pong.contains(expected), "{expected}\n---\n{pong}");
        }
        // the module's own table is not called what the shared file is required as either
        let all = files(&ping_pong_named("@demo/shared_types_", true, vec![], vec![])).expect("the files");
        let renamed = &all.iter().find(|f| f.path == "demo/shared_types_.luau").expect("the file").contents;
        assert!(renamed.contains("local shared_types_ = require(") && renamed.contains("local module = {}"), "{renamed}");
    }

    #[test]
    fn a_module_s_table_avoids_only_the_requires_its_file_writes() {
        // `@demo/shared_types_` is in no cycle and requires `@shared/types` and `module`: the shared file's local is
        // never written, so the table keeps its name and `module` stays the required module's
        let spin = type_def("@shared/types", "Spin", TypeBody::Alias { ty: Ty::String });
        let other = type_def("module", "Other", TypeBody::Alias { ty: Ty::Number });
        let user = module(
            "@demo/shared_types_",
            vec![function("spin", vec![param("other", Ty::named("module_Other"))], Returns::One { ty: Ty::named("shared_types_Spin") })],
        );
        let modules = vec![user, module("@shared/types", vec![]), module("module", vec![])];
        let all = files(&ir(modules, vec![spin, other])).expect("the files");
        let text = &all.iter().find(|f| f.path == "demo/shared_types_.luau").expect("the file").contents;
        for expected in [
            "local shared_types = require(\"../shared/types\")",
            "local module = require(\"../module\")",
            "local shared_types_ = {}",
            "function shared_types_.spin(other: module.Other): shared_types.Spin",
            "return shared_types_",
        ] {
            assert!(text.contains(expected), "{expected}\n---\n{text}");
        }
        assert_eq!(text.matches("local module").count(), 1, "{text}");
        // the shared file's name is a module's when there is no cycle, and not when its file requires the shared file
        let alone = files(&ir(vec![module("@demo/shared_types", vec![])], vec![])).expect("the files");
        assert!(alone[0].contents.contains("local shared_types = {}"), "{}", alone[0].contents);
        let all = files(&ping_pong_named("@demo/shared_types", false, vec![], vec![])).expect("the files");
        let cycled = &all.iter().find(|f| f.path == "demo/shared_types.luau").expect("the file").contents;
        assert!(cycled.contains("local shared_types = require(\"../_shared/demo_ping__demo_shared_types\")"), "{cycled}");
        assert!(cycled.contains("local module = {}") && cycled.ends_with("return module\n"), "{cycled}");
        // a table that cannot have its name and finds `module` taken adds `_` until it is free
        let fs = type_def("fs", "Mode", TypeBody::Alias { ty: Ty::String });
        let modules = vec![
            module("@demo/fs", vec![function("mode", vec![param("other", Ty::named("module_Other"))], Returns::One { ty: Ty::named("fs_Mode") })]),
            module("fs", vec![]),
            module("module", vec![]),
        ];
        let all = files(&ir(modules, vec![fs, other_again()])).expect("the files");
        let text = &all.iter().find(|f| f.path == "demo/fs.luau").expect("the file").contents;
        assert!(text.contains("local module_ = {}") && text.contains("return module_"), "{text}");
        assert_eq!(text.matches("local module ").count(), 1, "{text}");
    }

    fn other_again() -> TypeDef {
        type_def("module", "Other", TypeBody::Alias { ty: Ty::Number })
    }

    #[test]
    fn a_cycle_s_shared_file_brings_the_stream_type_and_reaches_an_unlisted_module_by_its_name() {
        let a = type_def("@c/a", "A", TypeBody::Record { fields: vec![Field { name: "b".into(), doc: None, ty: Ty::named("c_b_B"), default: None, readonly: false }] });
        let b = type_def(
            "@c/b",
            "B",
            TypeBody::Alias { ty: Ty::Stream { item: Box::new(Ty::named("c_a_A")), error: Box::new(Ty::named("gone_G")) } },
        );
        let g = TypeDef { module: Some("gone".into()), ..type_def("gone", "G", TypeBody::Alias { ty: Ty::String }) };
        let schema = ir(
            vec![module("@c/a", vec![function("f", vec![param("b", Ty::named("c_b_B"))], Returns::None)]), module("@c/b", vec![function("g", vec![param("a", Ty::named("c_a_A"))], Returns::None)])],
            vec![a, b, g],
        );
        let all = files(&schema).expect("the files");
        let shared = &all.iter().find(|f| f.path == "_shared/c_a__c_b.luau").expect("the shared file").contents;
        assert!(shared.contains("export type mlua_Stream<T, E> = {"), "{shared}");
        assert!(shared.contains("local gone = require(\"../gone\")") && shared.contains("mlua_Stream<c_a_A, gone.G>"), "{shared}");
    }
}
