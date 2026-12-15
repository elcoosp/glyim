// Proc-macro dependency source for `swarm_e_proc_macro_decl.g` (identical
// copy of the run-pass dep `swarm_c_pm_dep.g.inc`, placed next to the
// compile-pass fixture because dep paths resolve relative to the
// fixture's directory), built to a
// host cdylib by the harness's `--proc-macro-deps` forwarding (the CLI
// two-stage build) and dlopened via `glyim_proc_macro::load_cdylib`.
//
// This file is deliberately NOT named `*.g`: the corpus collectors treat
// every `*.g` under `tests/` as a fixture, but a proc-macro dep crate is
// not a runnable fixture (it has no `main`). The `.g.inc` spelling keeps
// it out of the fixture walk while remaining plain glyim source.
//
// The entry/expand fns are plain (non-`extern "C"`) glyim fns: the backend
// emits the C-ABI `glyim_proc_macro_main` wrapper symbol, and `extern "C"`
// fn bodies are treated as bodyless by typeck/mono. Source adapted from
// the PM-CDylib witness in `crates/glyim-cli/src/tests/cli_tests.rs`.
struct PmStr {
    ptr: *const u8,
    len: u32,
}

struct PmToken {
    kind: u16,
    text: PmStr,
}

struct PmTokenStream {
    ptr: *mut PmToken,
    len: u32,
    cap: u32,
}

type PmMacroFn = extern "C" fn(*mut PmTokenStream, *mut PmTokenStream);
type PmRegisterFn = extern "C" fn(*mut u8, *const u8, PmMacroFn);

fn mk_expand(_input: *mut PmTokenStream, output: *mut PmTokenStream) -> () {
    extern "C" {
        fn malloc(size: usize) -> *mut u8;
    }
    unsafe {
        let buf = malloc(24) as *mut PmToken;
        let text = "42";
        (*buf).kind = 50;
        (*buf).text.ptr = text.as_ptr();
        (*buf).text.len = 2;
        (*output).ptr = buf;
        (*output).len = 1;
        (*output).cap = 1;
    }
}

#[no_mangle]
pub fn glyim_proc_macro_main(reg: *mut u8, cb: PmRegisterFn) -> () {
    let name = "mk";
    unsafe {
        cb(reg, name.as_ptr(), mk_expand);
    }
}
