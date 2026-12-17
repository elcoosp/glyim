// env::set_var + env::var round-trip through the runtime buffer ABI
// (glyim_env_*_buf): the value set is read back unchanged, and an unset
// variable reports Err. Returns 42 only if both checks pass.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-ENV, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    env::set_var("GLYIM_SWARM_AB_X", "42");
    let a = match env::var("GLYIM_SWARM_AB_X") {
        Result::Ok(v) => if v == "42" { 42 } else { 1 },
        Result::Err(_) => 2,
    };
    if a != 42 { return a; }
    match env::var("GLYIM_SWARM_AB_UNSET_9F3K") {
        Result::Ok(_) => 3,
        Result::Err(_) => 42,
    }
}
