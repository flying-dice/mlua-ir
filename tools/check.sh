#!/usr/bin/env bash
# Everything that proves the DX: the Rust side, the generated files, Luau's checker and TypeScript's, and the
# TypeScript backend compiled to Luau and run.
set -euo pipefail
cd "$(dirname "$0")/.."

LUAU_LSP="${LUAU_LSP:-luau-lsp}"
DEFS="--definitions:@mlua=generated/types.d.luau"
analyze() { "$LUAU_LSP" analyze --formatter=plain --platform=standard "$DEFS" "$@" 2>&1 | grep -v '^\[INFO\]' || true; }
# A scoped module (`@demo/greet`) is typed by its definitions file, through the alias in the `.luaurc` beside the
# script: with no declarations file, whose `require` would take the call from luau-lsp's own.
analyze_by_alias() {
  "$LUAU_LSP" analyze --formatter=plain --platform=standard "$@" 2>&1 | grep -v -e '^\[INFO\]' -e '^\[WARN\] No definitions file' || true
}

echo "== the generated files are the schema's"
cargo run -q -p mlua-ir-demo --bin schema -- --check

echo "== luau-lsp: every scenario script and doc example checks clean"
found="$(analyze lua/*.luau generated/examples/*.luau)"
if [ -n "$found" ]; then echo "$found"; exit 1; fi

echo "== luau-lsp: every negative fixture is refused"
for f in lua/negative/*.luau; do
  if ! analyze "$f" | grep -q 'TypeError'; then echo "expected a type error in $f"; exit 1; fi
done

echo "== luau-lsp: every generated definitions file (one per module) checks clean"
found="$(analyze_by_alias $(find generated/definitions -name '*.luau' ! -name '*.d.luau' | sort))"
if [ -n "$found" ]; then echo "$found"; exit 1; fi

echo "== luau-lsp: every globals definitions file reads on its own: it defines every type it names"
for f in generated/definitions/*.d.luau; do
  found="$("$LUAU_LSP" analyze --formatter=plain --platform=standard "--definitions:@globals=$f" tools/definitions-alone.luau 2>&1 | grep -v '^\[INFO\]' || true)"
  if [ -n "$found" ]; then echo "$f:"; echo "$found"; exit 1; fi
done

echo "== luau-lsp: scoped scripts and doc examples check clean against their definitions file, through the alias"
found="$(analyze_by_alias lua/scoped/*.luau generated/examples/scoped/*.luau)"
if [ -n "$found" ]; then echo "$found"; exit 1; fi

echo "== luau-lsp: every scoped negative fixture is refused"
for f in lua/scoped/negative/*.luau; do
  if ! analyze_by_alias "$f" | grep -q 'TypeError'; then echo "expected a type error in $f"; exit 1; fi
done

echo "== tsc: usage checks, every @ts-expect-error meets an error"
./node_modules/.bin/tsc -p ts

echo "== tstl: the TypeScript usage compiles to Luau"
./node_modules/.bin/tstl -p ts/tsconfig.tstl.json

echo "== every scenario script and doc example runs, one line each"
cargo test -q -p mlua-ir-demo --test scenarios -- --nocapture --test-threads=1 every_

echo "== cargo test: scripts, doc examples, refusals, the compiled TypeScript, the release diff"
MLUA_IR_REQUIRE_TS=1 cargo test -q --workspace

echo "== cargo test: the macros under mlua's \`send\` (as neoc uses it)"
cargo test -q -p mlua-ir --features send

echo "== clippy"
cargo clippy -q --workspace --all-targets -- -D warnings
cargo clippy -q -p mlua-ir --all-targets --features send -- -D warnings

echo "all checks passed"
