// Proc-macro dependency source for `swarm_pm_abi_bad_kind.g` (same shape as
// `swarm_e_pm_dep.g.inc`; see that file for the ABI notes). The difference
// is deliberate: the expand callback emits a token whose `kind` is not a
// valid `SyntaxKind` discriminator. The ABI decoder must map the unknown
// kind to `SyntaxKind::Error` (never trust the cdylib, never panic), and the
// parser must then reject the expansion with a user-facing diagnostic.
//
// Not named `*.g`: a proc-macro dep crate is not a runnable fixture.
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

fn bad_kind_expand(_input: *mut PmTokenStream, output: *mut PmTokenStream) -> () {
    extern "C" {
        fn malloc(size: usize) -> *mut u8;
    }
    unsafe {
        let buf = malloc(24) as *mut PmToken;
        let text = "42";
        // 60000 is outside the compiler's kind space.
        (*buf).kind = 60000;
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
        cb(reg, name.as_ptr(), bad_kind_expand);
    }
}
