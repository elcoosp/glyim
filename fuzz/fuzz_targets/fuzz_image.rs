#![no_main]
// Target: the bytecode module-image decoder (`glyim.module-image/1`).
//
// `decode_module` consumes untrusted bytes from disk/another process and must
// reject every structural defect with an `ImageError`, never panic or
// allocate from an unvalidated count. For a module that decodes, a short
// fuelled run proves the validator handed back an executable module that
// still fails cleanly on bad opcodes/operands.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(module) = glyim_bytecode_vm::decode_module(data) {
        let mut vm = glyim_bytecode_vm::Vm::new().with_fuel(10_000);
        let _ = vm.run_module(&module);
    }
});
