// RG-21 stdlib item coverage: std::env public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-ENV, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_home_dir_error(_e: HomeDirError) {}
fn probe_os_consts(_c: OsConsts) {}
fn probe_consts() { let _c = env::CONSTS; }
fn probe_current_exe() { let _p = env::current_exe(); }
fn probe_set_current_dir() { let _r = env::set_current_dir("."); }
fn main() -> i32 {
    0
}
