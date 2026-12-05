//! Where the generated code finds mlua-ir.
//!
//! The macros write every path from `::mlua_ir` (mlua itself is reached as `::mlua_ir::__private::mlua`). That
//! works when the crate using them depends on mlua-ir under that name. A crate may instead reach mlua-ir through a
//! crate that re-exports it, so that one dependency pins both (a neoc module depends only on `neoc-module`, which
//! re-exports `mlua_ir` and `mlua`). The root is read from the using crate's Cargo.toml:
//!
//! - a direct `mlua-ir` dependency, under whatever name it is given: that name;
//! - otherwise a `neoc-module` dependency: its `mlua_ir` re-export;
//! - otherwise `::mlua_ir`, which fails to compile with rustc's own message.

use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::{Group, Ident, Span, TokenStream, TokenTree};
use quote::quote;

/// The root to write in place of `::mlua_ir`, or `None` when `::mlua_ir` is right.
fn root() -> Option<TokenStream> {
    let named = |name: &str| Ident::new(name, Span::call_site());
    match crate_name("mlua-ir") {
        // mlua-ir's own tests and examples (the library declares `extern crate self as mlua_ir`)
        Ok(FoundCrate::Itself) => None,
        Ok(FoundCrate::Name(name)) if name == "mlua_ir" => None,
        Ok(FoundCrate::Name(name)) => {
            let name = named(&name);
            Some(quote!(::#name))
        }
        Err(_) => match crate_name("neoc-module") {
            // neoc-module's own tests (it declares `extern crate self as neoc_module`)
            Ok(FoundCrate::Itself) => Some(quote!(::neoc_module::mlua_ir)),
            Ok(FoundCrate::Name(name)) => {
                let name = named(&name);
                Some(quote!(::#name::mlua_ir))
            }
            Err(_) => None,
        },
    }
}

/// `tokens` with every path that starts `::mlua_ir` started from [`root`] instead.
pub fn reroot(tokens: TokenStream) -> TokenStream {
    match root() {
        Some(root) => replace(tokens, &root),
        None => tokens,
    }
}

/// Words after which `::` starts a path rather than continuing one (`<T as ::mlua_ir::Shape>`, `-> ::mlua_ir::X`
/// needs no word). `self`, `super`, `crate` and `Self` are left out: `crate::mlua_ir` continues a path.
const STARTS_A_PATH: &[&str] = &[
    "as", "async", "await", "box", "break", "const", "continue", "dyn", "else", "enum", "extern", "fn", "for", "if",
    "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "trait",
    "type", "unsafe", "use", "where", "while", "yield",
];

fn replace(tokens: TokenStream, root: &TokenStream) -> TokenStream {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        if let (Some(TokenTree::Punct(a)), Some(TokenTree::Punct(b)), Some(TokenTree::Ident(name))) =
            (tokens.get(i), tokens.get(i + 1), tokens.get(i + 2))
        {
            let continues = match out.last() {
                Some(TokenTree::Ident(word)) => !STARTS_A_PATH.contains(&word.to_string().as_str()),
                _ => false,
            };
            if a.as_char() == ':' && b.as_char() == ':' && name == "mlua_ir" && !continues {
                let span = name.span();
                out.extend(root.clone().into_iter().map(|mut tree| {
                    tree.set_span(span);
                    tree
                }));
                i += 3;
                continue;
            }
        }
        out.push(match &tokens[i] {
            TokenTree::Group(group) => {
                let mut inner = Group::new(group.delimiter(), replace(group.stream(), root));
                inner.set_span(group.span());
                TokenTree::Group(inner)
            }
            other => other.clone(),
        });
        i += 1;
    }
    out.into_iter().collect()
}
