// RG-21 stdlib item coverage: std::fs public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-FS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_dir_builder(_b: DirBuilder) {}
fn probe_dir_entry(_e: DirEntry) {}
fn probe_metadata(_m: Metadata) {}
fn probe_metadata_raw(_m: MetadataRaw) {}
fn probe_permissions(_p: Permissions) {}
fn probe_read_dir(_d: ReadDir) {}
fn probe_fs_calls() {
    let _a = canonicalize(".");
    let _b = copy("a", "b");
    let _c = remove_dir_all("tmp");
    let _d = rename("a", "b");
}
fn main() -> i32 {
    0
}
