# Migration 0001: `CodegenItem`/`Symbol` backend seam (plan M5.3)

**Breaking change** (allowed per C10): the mid/back-end APIs no longer
accept `(String, Arc<Body>)` symbol/body pairs; they take
`glyim_codegen::CodegenItem` whose symbol is a `glyim_type::Symbol` minted
by the single mangler.

| Was | Now |
|---|---|
| `CodegenBackend::generate(&self, bodies: &[(String, Arc<Body>)], output)` | `generate(&self, items: &[CodegenItem], output)` |
| `BytecodeBackend::generate_module_image(&[(String, Arc<Body>)])` | `generate_module_image(&[CodegenItem])` |
| `LlvmBackend::{lower_bodies_to_module, emit_assembly, emit_thinlto_bitcode_files}` | same signatures over `&[CodegenItem]` |
| `Database::set_mono_cache(Vec<String>)` / `mono_cache() -> Option<Vec<String>>` | `Vec<glyim_type::Symbol>` |
| `Pipeline::PreparedCompilation::{all_bodies, pre_opt_bodies}` / `CompileArtifacts::mir_bodies` | `Vec<(glyim_type::Symbol, Arc<Body>)>` |
| `MonoItemData::symbol: String` | `MonoItemData::symbol: Symbol` |
| `glyim_type::mangle_fn_symbol(def_id: u32, substs) -> String` | removed: `Instance::new(def_id, substs).symbol()` / `Symbol::fn_symbol` |

## Symbol spellings

Function-family spellings are **byte-identical** to the legacy
`mangle_fn_symbol` form (`__glyim_fn_<id>` /
`__glyim_fn_<id>_<subst_idx>_<len>`), so link symbol tables and the
bytecode wire format keep their shape. The other families change:

- closure bodies: `__glyim_fn_<closure_id>` → `__glyim_closure_<id>`
  (dedicated namespace: a closure id and a fn id can carry the same raw
  number, so the shared prefix was a cross-id-space collision hazard);
- statics: `format!("{item:?}")` Debug fallback → `__glyim_static_<id>`
  (LLVM-safe charset, parseable);
- consts: Debug fallback → `__glyim_const_<id>[_<idx>_<len>]`;
- drop glue: Debug fallback → `__glyim_drop_glue_ty_<ty_raw>`;
- extern (ABI) names: still carried verbatim (`Symbol::extern_fn`).

`Symbol::parse` inverts every glyim-mangled spelling
(`ParsedSymbol::{Fn, Closure, Static, Const, DropGlue, Extern}`);
injectivity + round-trip are proptest-pinned in
`crates/glyim-type/src/tests/symbol_proptests.rs`.

## Consumer codemod

```python
# scripts/codemods/m0001_string_bodies_to_codegen_items.py
import pathlib, re, sys

for path in pathlib.Path(sys.argv[1]).rglob('*.rs'):
    text = path.read_text()
    updated = re.sub(
        r'\(\s*([A-Za-z_][A-Za-z0-9_]*(_sym|_symbol|_name)?)\.clone\(\)\s*,\s*([A-Za-z_][A-Za-z0-9_]*)\.clone\(\)\s*\)',
        r'glyim_codegen::CodegenItem::new(\1.clone(), \3.clone())', text)
    if updated != text:
        path.write_text(updated)
        print(path)
```

In-repo call sites are already migrated; run the codemod only for
out-of-tree consumers that fed hand-formatted symbols into the backends.
