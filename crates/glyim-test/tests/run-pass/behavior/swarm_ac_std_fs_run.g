// Run-pass rung (L3) for STD-STD-FS: exercises the parts of `fs` the GAM
// interpreter can execute deterministically without touching the real
// filesystem.
//
// The interpreter does not model OS filesystem calls, so the runtime externs
// the stdlib's `File` layer calls evaluate to zero values (documented fidelity
// gap, KNOWN_GAPS §externs). No file is created, read from disk, renamed or
// deleted. The fixture asserts the resulting in-memory values:
//   - `OpenOptions` builder flag setters and `open`,
//   - `File::open` / `File::path`,
//   - `Metadata` accessors over the zeroed `MetadataRaw`,
//   - `Permissions::readonly` / `set_readonly` flag manipulation,
//   - `fs::metadata`, `fs::symlink_metadata` and `fs::exists`,
//   - `FileType::from_raw` + `is_file` / `is_dir` / `is_symlink`,
//   - `io::ErrorKind` classification and `io::Error` accessors.
//
// Deliberately omitted because the interpreter cannot execute them yet:
// `fs::is_file` / `fs::is_dir` (the `Result::map_or` closure path),
// `fs::read` / `fs::read_to_string` (the `File::read` loop), `fs::canonicalize`
// (extern output buffer), and matching the `ErrorKind::OsError(i32)` payload.
// Mutating calls (`write`, `create_dir*`, `remove*`, `rename`) are omitted so
// the fixture stays read-only on every backend.
//
// Returns 42 only if every check passes.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-STD-FS, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let path = "/tmp/glyim-swarm-ac-std-fs";

    // OpenOptions builder: every flag setter returns the updated options.
    let opts = fs::OpenOptions::new()
        .read(true)
        .write(false)
        .append(false)
        .truncate(false)
        .create(false)
        .create_new(false);
    let file = match opts.open(path) {
        Result::Ok(f) => f,
        Result::Err(_) => return 1,
    };
    if file.path().len() != path.len() {
        return 2;
    }
    let ro = match fs::File::open(path) {
        Result::Ok(f) => f,
        Result::Err(_) => return 30,
    };
    if ro.path().len() != path.len() {
        return 31;
    }

    // File::metadata over the zeroed MetadataRaw.
    let file_meta = match file.metadata() {
        Result::Ok(m) => m,
        Result::Err(_) => return 3,
    };
    if file_meta.len() != 0 {
        return 4;
    }
    if file_meta.is_file() {
        return 5;
    }
    if file_meta.is_dir() {
        return 6;
    }
    if file_meta.is_symlink() {
        return 7;
    }

    // Permissions: the zeroed mode is readonly; toggling updates the mode bits.
    let mut perms = file_meta.permissions();
    if !perms.readonly() {
        return 8;
    }
    perms.set_readonly(false);
    if perms.readonly() {
        return 9;
    }
    perms.set_readonly(true);
    if !perms.readonly() {
        return 10;
    }

    // Path-based metadata helpers: all succeed over the zeroed externs.
    let meta = match fs::metadata(path) {
        Result::Ok(m) => m,
        Result::Err(_) => return 11,
    };
    if meta.len() != 0 {
        return 12;
    }
    let link_meta = match fs::symlink_metadata(path) {
        Result::Ok(m) => m,
        Result::Err(_) => return 13,
    };
    if link_meta.len() != 0 {
        return 14;
    }
    if !fs::exists(path) {
        return 15;
    }

    // ErrorKind classification used by the fs error paths.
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

    // FileType accessors on every raw discriminant (metadata only yields 0).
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
