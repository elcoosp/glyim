// Backend-agnostic (GAM + LLVM/native) run-pass fixture for STD-STD-FS.
//
// Exercises the parts of `fs` whose result classes agree on both backends:
//   - `OpenOptions` builder + flag encoding (`glyim_fs_open` FS_O_* bits),
//   - `fs::create_dir` / `fs::remove_dir`,
//   - `OpenOptions::open` with write+create on a fresh path,
//   - `fs::remove_file`,
//   - `fs::File::open` on an existing directory,
//   - pure `io::ErrorKind` / `io::Error` / `FileType` helpers.
//
// On LLVM/native these hit the real runtime filesystem; on GAM the
// unmodeled fs externs evaluate to success zero values, so every call
// path below still succeeds and only backend-true facts are asserted.
// Metadata contents (size, permissions, file type) diverge (real values
// natively, zeroed on GAM), so they are deliberately not asserted here;
// the GAM-only companion `swarm_ac_std_fs_run.g` pins those
// zero-substitution facts.
//
// Returns 42 only if every check passes.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-STD-FS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let dir = "/tmp/glyim-af-std-fs-dir-9f3a";
    let file_path = "/tmp/glyim-af-std-fs-dir-9f3a/file";
    let _ = fs::remove_file(file_path);
    let _ = fs::remove_dir(dir);

    // 1. Directory creation and removal agree on both backends.
    match fs::create_dir(dir) {
        Result::Ok(_) => {}
        Result::Err(_) => return 1,
    }

    // 2. Write+create on a fresh path succeeds: requires the builder's
    // flags to match the runtime's FS_O_* encoding (WRONLY=1, CREAT=8),
    // not the historical write=2/create=16 layout that mapped to
    // RDWR|TRUNC and returned ENOENT natively.
    match fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(file_path)
    {
        Result::Ok(_) => {}
        Result::Err(_) => return 2,
    }

    // 3. Removing the file and directory succeeds on both backends.
    match fs::remove_file(file_path) {
        Result::Ok(_) => {}
        Result::Err(_) => return 3,
    }
    match fs::remove_dir(dir) {
        Result::Ok(_) => {}
        Result::Err(_) => return 4,
    }

    // 4. Opening an existing directory read-only succeeds on both.
    match fs::File::open(".") {
        Result::Ok(_) => {}
        Result::Err(_) => return 5,
    }

    // 5. Pure data helpers: ErrorKind / Error / FileType.
    let simple = ErrorKind::NotFound;
    match simple {
        ErrorKind::NotFound => {}
        _ => return 22,
    }
    let err = Error::new(ErrorKind::NotFound, "missing".to_string());
    match err.kind() {
        ErrorKind::NotFound => {}
        _ => return 26,
    }
    if err.message().len() != 7 {
        return 27;
    }
    match ErrorKind::from_raw_os_error(35) {
        ErrorKind::WouldBlock => {}
        _ => return 23,
    }
    let ft_file = fs::FileType::from_raw(1);
    if !ft_file.is_file() {
        return 32;
    }
    if ft_file.is_dir() {
        return 33;
    }
    let ft_dir = fs::FileType::from_raw(2);
    if !ft_dir.is_dir() {
        return 34;
    }
    let ft_link = fs::FileType::from_raw(3);
    if !ft_link.is_symlink() {
        return 35;
    }

    42
}
