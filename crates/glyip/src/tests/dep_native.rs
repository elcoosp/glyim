//! Native run-pass companions for the dependency/manifest surface: a
//! project that declares a path dependency (with a semver constraint)
//! resolves it into `Glyip.lock`, builds through the default LLVM backend
//! and the produced binary executes natively.

use crate::commands::{cmd_build, cmd_new};
use crate::config::{BuildOptions, Dependency, DependencyDetail, GlyipToml, NewOptions};
use std::path::Path;
use tempfile::TempDir;

fn write_dependency_crate(dir: &Path, name: &str, version: &str) {
    std::fs::create_dir_all(dir.join("src")).expect("dependency src dir");
    std::fs::write(
        dir.join("Glyip.toml"),
        format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n"),
    )
    .expect("dependency manifest");
    std::fs::write(dir.join("src/lib.g"), "// dependency crate\n").expect("dependency source");
}

fn add_dependency(project: &Path, name: &str, dep: Dependency) {
    let mut config = GlyipToml::read_from_dir(project).expect("read project manifest");
    config.dependencies.insert(name.to_string(), dep);
    config
        .write_to_dir(project)
        .expect("write project manifest");
}

fn path_dep(path: &str, version: Option<&str>) -> Dependency {
    Dependency::Detailed(DependencyDetail {
        version: version.map(str::to_string),
        path: Some(std::path::PathBuf::from(path)),
        git: None,
        branch: None,
        tag: None,
        rev: None,
    })
}

fn new_binary_project(dir: &Path, name: &str) -> std::path::PathBuf {
    let project = cmd_new(name, &NewOptions::default(), Some(dir))
        .expect("new project")
        .path;
    std::fs::write(
        project.join("src/main.g"),
        "fn main() -> i32 {\n    42\n}\n",
    )
    .expect("write main");
    project
}

fn build_and_run_natively(project: &Path) {
    let result =
        cmd_build(project, &BuildOptions::default()).expect("the default LLVM build must succeed");
    assert!(
        result.output.exists(),
        "build must write the native executable at {}",
        result.output.display()
    );
    let status = std::process::Command::new(&result.output)
        .status()
        .expect("execute the built binary");
    assert_eq!(status.code(), Some(42), "the native binary must exit 42");
}

#[test]
fn path_dependency_project_builds_and_runs_natively() {
    let dir = TempDir::new().expect("temp dir");
    let project = new_binary_project(dir.path(), "path-dep-native");
    write_dependency_crate(&project.join("libs/util"), "util", "0.2.0");
    add_dependency(&project, "util", path_dep("libs/util", None));

    build_and_run_natively(&project);

    let lock =
        std::fs::read_to_string(project.join("Glyip.lock")).expect("build must write Glyip.lock");
    assert!(
        lock.contains("util") && lock.contains("0.2.0"),
        "the lockfile must record the resolved path dependency: {lock}"
    );
}

#[test]
fn semver_constrained_path_dependency_resolves_and_runs() {
    let dir = TempDir::new().expect("temp dir");
    let project = new_binary_project(dir.path(), "semver-dep-native");
    let libs = project.join("libs");
    write_dependency_crate(&libs.join("util"), "util", "0.2.0");
    std::fs::create_dir_all(libs.join("other/src")).expect("other src");
    let util_path = libs.join("util");
    std::fs::write(
        libs.join("other/Glyip.toml"),
        format!(
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nutil = {{ version = \"0.2.0\", path = \"{}\" }}\n",
            util_path.display()
        ),
    )
    .expect("other manifest");
    std::fs::write(libs.join("other/src/lib.g"), "// other\n").expect("other source");

    add_dependency(
        &project,
        "util",
        path_dep("libs/util", Some(">=0.2.0, <0.3.0")),
    );
    add_dependency(&project, "other", path_dep("libs/other", None));

    build_and_run_natively(&project);

    let lock =
        std::fs::read_to_string(project.join("Glyip.lock")).expect("build must write Glyip.lock");
    assert!(
        lock.contains("0.2.0"),
        "the lockfile must record the semver-resolved version: {lock}"
    );
}
