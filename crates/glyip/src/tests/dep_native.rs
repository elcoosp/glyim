//! Native run-pass companions for the dependency/manifest surface: a
//! project that declares a path dependency (with a semver constraint)
//! resolves it into `Glyip.lock`, builds through the default LLVM backend
//! and the produced binary executes natively.

use crate::commands::{cmd_build, cmd_new};
use crate::config::{
    BuildOptions, Dependency, DependencyDetail, GlyipToml, NewOptions, RegistryConfig,
};
use std::io::{Read, Write};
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

fn run_git(args: &[&str], cwd: &Path) {
    let status = std::process::Command::new("git")
        .current_dir(cwd)
        .args(args)
        .status()
        .expect("git must be invocable");
    assert!(status.success(), "git {args:?} failed");
}

/// A real local git repository as a dependency: the production
/// `GitCommandFetcher` resolves the branch to a commit, clones it into its
/// cache and the project builds through the default LLVM backend and runs
/// natively.
#[test]
fn git_dependency_project_builds_and_runs_natively() {
    let dir = TempDir::new().expect("temp dir");
    let repo = dir.path().join("gitutil");
    write_dependency_crate(&repo, "gitutil", "0.1.0");
    run_git(&["init", "-q", "-b", "main"], &repo);
    run_git(&["add", "."], &repo);
    run_git(
        &[
            "-c",
            "user.name=glyip-test",
            "-c",
            "user.email=glyip-test@example.invalid",
            "commit",
            "-q",
            "-m",
            "initial",
        ],
        &repo,
    );

    let project = new_binary_project(dir.path(), "git-dep-native");
    add_dependency(
        &project,
        "gitutil",
        Dependency::Detailed(DependencyDetail {
            version: None,
            path: None,
            git: Some(format!(
                "file://{}",
                repo.canonicalize().expect("canonical repo path").display()
            )),
            branch: Some("main".to_string()),
            tag: None,
            rev: None,
        }),
    );

    build_and_run_natively(&project);

    let lock =
        std::fs::read_to_string(project.join("Glyip.lock")).expect("build must write Glyip.lock");
    assert!(
        lock.contains("gitutil"),
        "the lockfile must record the git dependency: {lock}"
    );
    assert!(
        lock.contains("git"),
        "the lockfile must record the git source: {lock}"
    );
}

fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    let manifest =
        format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n");
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    {
        let mut builder = tar::Builder::new(&mut gz);
        let mut header = tar::Header::new_gnu();
        header.set_size(manifest.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "Glyip.toml", manifest.as_bytes())
            .expect("tar manifest entry");
        let source = b"// registry dependency crate\n";
        let mut header = tar::Header::new_gnu();
        header.set_size(source.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "src/lib.g", &source[..])
            .expect("tar source entry");
        builder.finish().expect("finish tar");
    }
    gz.finish().expect("finish gzip")
}

/// A loopback registry serving both the index metadata and the `.crate`
/// archive: `cmd_build` resolves the dependency through the HTTP registry
/// client into `Glyip.lock`, the client downloads and extracts the archive,
/// and the project builds through the default LLVM backend and runs natively.
#[test]
fn registry_dependency_project_builds_and_runs_natively() {
    use sha2::{Digest, Sha256};

    let dir = TempDir::new().expect("temp dir");
    let archive = crate_archive("regutil", "1.0.0");
    let checksum = hex::encode(Sha256::digest(&archive));
    let index = format!(
        "{{\"name\":\"regutil\",\"versions\":[\"1.0.0\"],\"checksums\":{{\"1.0.0\":\"{checksum}\"}},\"dependencies\":{{}}}}"
    );
    let base = spawn_registry_server(vec![
        ("/index/regutil.json".to_string(), index.into_bytes()),
        ("/crates/regutil/regutil-1.0.0.crate".to_string(), archive),
    ]);

    let project = new_binary_project(dir.path(), "registry-dep-native");
    add_dependency(&project, "regutil", Dependency::Simple("1.0.0".to_string()));
    let mut config = GlyipToml::read_from_dir(&project).expect("read project manifest");
    config.registry = Some(RegistryConfig {
        url: Some(base.clone()),
    });
    config
        .write_to_dir(&project)
        .expect("write project manifest");

    build_and_run_natively(&project);

    let lock =
        std::fs::read_to_string(project.join("Glyip.lock")).expect("build must write Glyip.lock");
    assert!(
        lock.contains("regutil") && lock.contains("1.0.0"),
        "the lockfile must record the registry dependency: {lock}"
    );
    assert!(
        lock.contains(&base),
        "the lockfile must record the registry provenance: {lock}"
    );

    #[cfg(feature = "registry")]
    {
        use crate::dep::{HttpRegistryClient, RegistryClient};
        let cache = dir.path().join("registry-cache");
        let client = HttpRegistryClient::new(&base, cache.clone());
        let extracted = client
            .download_crate("regutil", "1.0.0", Some(&checksum), &cache)
            .expect("the registry client must download and extract the crate");
        assert!(
            extracted.join("Glyip.toml").exists(),
            "the downloaded crate must be extracted: {}",
            extracted.display()
        );
    }
}

fn spawn_registry_server(routes: Vec<(String, Vec<u8>)>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback registry");
    let addr = listener.local_addr().expect("registry address");
    let routes: std::collections::HashMap<String, Vec<u8>> = routes.into_iter().collect();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]);
            let path = request
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("");
            let (status, body) = match routes.get(path) {
                Some(body) => ("200 OK", body.clone()),
                None => ("404 Not Found", Vec::new()),
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    format!("http://{addr}")
}
