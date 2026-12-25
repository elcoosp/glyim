//! Consumer walkthrough of the virtual filesystem: the path → `FileId`
//! interning seam every driver (compiler driver, LSP, glyip) sits on.
//!
//! Run from the repository root:
//!
//! ```text
//! cargo run -p glyim-vfs --example vfs_walkthrough
//! ```
//!
//! The example exercises the three registration faces — a real file on
//! disk, in-memory content (the LSP open-document path), and the
//! mutation face (`set_file_content`, the LSP change path) — plus the
//! lookups both keys support. An optional first argument is read as the
//! on-disk file (default: this example's own source, so the walkthrough
//! is self-contained).

use std::path::PathBuf;
use std::sync::Arc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let disk_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/vfs_walkthrough.rs")
        });

    let vfs = glyim_vfs::Vfs::new();

    // 1. Disk registration: the compiler-driver face. A missing file is an
    //    io::Result, not a panic.
    let file_id = vfs
        .add_file_from_disk(&disk_path)
        .map_err(|err| format!("cannot read {}: {err}", disk_path.display()))?;
    println!("registered {} as FileId({file_id:?})", disk_path.display());

    // 2. In-memory registration: the LSP open-document face. Content-keyed
    //    by path; re-registering the same path overwrites (idempotent).
    let buffer_path = PathBuf::from("file:///lsp-opened.g");
    let buffer_id = vfs
        .add_file_content(&buffer_path, Arc::from("fn main() -> i32 { 0 }"))
        .map_err(|err| format!("fixture sources are far below the VFS length gate: {err}"))?;
    println!(
        "registered LSP buffer {:?} as FileId({buffer_id:?})",
        buffer_path.display()
    );

    // 3. Mutation: the LSP change face — the same FileId, new content.
    //    The write is total: an unknown id is refused (a stale id never
    //    silently loses the edit).
    vfs.set_file_content(buffer_id, Arc::from("fn main() -> i32 { 42 }"))
        .map_err(|err| format!("buffer still registered: {err}"))?;
    let current = vfs
        .file_content(buffer_id)
        .ok_or("buffer still registered")?;
    assert!(current.contains("42"), "content updated in place");
    let bogus = glyim_span::FileId::from_usize(999);
    let refused = match vfs.set_file_content(bogus, Arc::from("never lands")) {
        Ok(()) => return Err("an unknown id is refused, never silently dropped".into()),
        Err(err) => err,
    };
    println!("a stale FileId is refused: {refused}");

    // 4. Lookups on both keys: path → id and id → content/path.
    assert_eq!(vfs.file_id(&disk_path), Some(file_id));
    assert_eq!(
        vfs.file_path(buffer_id).as_deref(),
        Some(buffer_path.as_path())
    );
    assert!(vfs.file_id(&PathBuf::from("never-registered.g")).is_none());

    println!("vfs holds {} file(s); all lookups agreed", vfs.len());
    Ok(())
}
