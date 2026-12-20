// CODEGEN-BC-EMIT negative witness. The bytecode backend encodes integer
// constants as i64 operands (`OP_LOAD_CONST` plus 8 little-endian bytes in
// the VM module image), so 2^63 has no representation on that path. The
// harness cannot select the bytecode backend for this fixture
// (`PipelineCompiler` ignores `--backend=`; compile-fail outcomes are
// decided by pre-codegen diagnostics), so this is a front-end witness for
// a program the bytecode emitter must reject.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: CODEGEN-BC-EMIT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let _x: i64 = 9223372036854775808; //~ ERROR does not fit
    0
}
