//! Dependency resolution for Glyim projects.
//!
//! Resolves a project's dependency graph from a `Glyip.toml` and optional
//! index, performs cycle detection, and produces a `Lockfile`. Supports
//! fetching crate metadata from remote registries via the [`RegistryClient`]
//! trait.

use sha2::{Digest, Sha256};

use crate::config::GlyipToml;
use crate::error::{GlyipError, GlyipResult};
use crate::lockfile::{CrateSource, LockedCrate, Lockfile};
use rustc_hash::{FxHashMap, FxHashSet};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{debug, info};

/// Largest registry index response accepted (bytes).
#[cfg(feature = "registry")]
const MAX_REGISTRY_INDEX_BYTES: u64 = 16 * 1024 * 1024;

/// Largest `.crate` tarball accepted (compressed bytes).
#[cfg(feature = "registry")]
const MAX_CRATE_TARBALL_BYTES: u64 = 64 * 1024 * 1024;

/// Largest decompressed stream accepted while extracting a `.crate` tarball
/// (bounds a gzip bomb).
#[cfg(feature = "registry")]
const MAX_CRATE_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;

/// Reject crate names that could escape a cache directory or URL path when
/// interpolated into a path (`../x`, `a/b`, absolute paths). A registry
/// dependency name becomes part of `<cache>/registry/<name>/<name>-<ver>.crate`
/// and of the fetch URL, so it is untrusted input.
fn validate_crate_name(name: &str) -> GlyipResult<()> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid {
        Ok(())
    } else {
        Err(GlyipError::RegistryError(format!(
            "invalid crate name '{name}': must be 1..=64 ASCII letters, digits, '-' or '_'"
        )))
    }
}

/// Reject a version string that could traverse out of a cache directory.
fn validate_version_component(version: &str) -> GlyipResult<()> {
    let valid = !version.is_empty()
        && version.len() <= 128
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_'))
        && !version.contains("..");
    if valid {
        Ok(())
    } else {
        Err(GlyipError::RegistryError(format!(
            "invalid crate version '{version}'"
        )))
    }
}

/// A dependency declared by a published crate version in the index.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexDependency {
    /// Dependent crate name.
    pub name: String,
    /// Version requirement (semver-like), if any.
    #[serde(default)]
    pub version_req: Option<String>,
}

/// An entry in the crate index — metadata about a published crate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IndexEntry {
    /// Crate name.
    pub name: String,
    /// Available versions (semver-like strings, newest first).
    pub versions: Vec<String>,
    /// Checksums keyed by version.
    #[serde(default)]
    pub checksums: FxHashMap<String, String>,
    /// Dependencies keyed by version: each published version lists its own
    /// dependencies. `#[serde(default)]` keeps this backward-compatible with
    /// existing `.json` index files on disk (they deserialize with an empty
    /// map — no migration needed).
    #[serde(default)]
    pub dependencies: FxHashMap<String, Vec<IndexDependency>>,
}

/// A virtual crate index for dependency resolution.
#[derive(Debug, Clone, Default)]
pub struct CrateIndex {
    entries: FxHashMap<String, IndexEntry>,
}

impl CrateIndex {
    /// Create a new empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert an entry into the index.
    pub fn insert(&mut self, entry: IndexEntry) {
        self.entries.insert(entry.name.clone(), entry);
    }

    /// Look up a crate by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&IndexEntry> {
        self.entries.get(name)
    }

    /// Resolve the best matching version for a version requirement.
    ///
    /// Real `SemVer` 2.0 matching (de-stubbing plan §21.5) via the `semver`
    /// crate, replacing the old naive prefix-match (`starts_with(req)`):
    /// supports caret (`^1.2.3`), tilde (`~1.2.3`), wildcard (`1.2.*`),
    /// comparison operators (`>=`, `<`, `>`, `<=`, `=`), and exact
    /// `1.2.3`. When the requirement is an unparseable string (e.g. `"99"`),
    /// the historical fallback of resolving to the highest available version
    /// is preserved for graceful degradation rather than a hard error.
    pub fn resolve_version(&self, name: &str, version_req: Option<&str>) -> GlyipResult<String> {
        let entry = self
            .entries
            .get(name)
            .ok_or_else(|| GlyipError::DependencyNotFound {
                name: name.to_string(),
                version: version_req.map(String::from),
            })?;

        if entry.versions.is_empty() {
            return Err(GlyipError::DependencyNotFound {
                name: name.to_string(),
                version: version_req.map(String::from),
            });
        }

        // Real SemVer 2.0 matching (plan §21.5) instead of naive prefix matching.
        select_best_version(&entry.versions, version_req).ok_or_else(|| {
            GlyipError::DependencyNotFound {
                name: name.to_string(),
                version: version_req.map(String::from),
            }
        })
    }

    /// Number of entries in the index.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Load index entries from a directory of JSON files.
    ///
    /// Each file should be named `<crate-name>.json` and contain a serialised
    /// [`IndexEntry`]. Non-JSON files are silently ignored. If the directory
    /// does not exist, returns an empty index.
    pub fn load_from_dir(dir: &Path) -> GlyipResult<Self> {
        let mut index = Self::new();
        if !dir.exists() {
            return Ok(index);
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "json") {
                let content = fs::read_to_string(&path)?;
                let index_entry: IndexEntry = serde_json::from_str(&content).map_err(|e| {
                    GlyipError::CacheCorrupted(format!(
                        "invalid index entry in {}: {}",
                        path.display(),
                        e
                    ))
                })?;
                validate_crate_name(&index_entry.name).map_err(|e| {
                    GlyipError::CacheCorrupted(format!(
                        "invalid index entry in {}: {e}",
                        path.display()
                    ))
                })?;
                index.insert(index_entry);
            }
        }
        Ok(index)
    }

    /// Save all index entries to a directory as JSON files.
    ///
    /// Each entry is written to `<crate-name>.json`. The directory is created
    /// if it does not exist.
    pub fn save_to_dir(&self, dir: &Path) -> GlyipResult<()> {
        fs::create_dir_all(dir)?;
        for (name, entry) in &self.entries {
            validate_crate_name(name)?;
            let path = dir.join(format!("{name}.json"));
            let content = serde_json::to_string_pretty(entry).map_err(|e| {
                GlyipError::CacheCorrupted(format!("serialize index entry '{name}': {e}"))
            })?;
            fs::write(path, content)?;
        }
        Ok(())
    }
}

/// Select the highest version from `versions` satisfying `version_req`.
///
/// supports caret (`^1.2.3`), tilde (`~1.2.3`), wildcard (`1.2.*`, `*`),
/// comparison operators (`>=`, `<`, `>`, `<=`, `=`), and exact `1.2.3`. The
/// version list order is irrelevant — matches are sorted and the highest
/// satisfying version is returned.
///
/// Behavior for an *unparseable* requirement (e.g. `"99"`) preserves the
/// historical fallback of resolving to the highest available version, so
/// malformed requirements degrade gracefully rather than hard-erroring.
fn select_best_version(versions: &[String], version_req: Option<&str>) -> Option<String> {
    if versions.is_empty() {
        return None;
    }
    let Some(req) = version_req else {
        // No requirement: latest. Deterministic regardless of input order —
        // parse every version, sort by SemVer precedence, and take the highest
        // (plan §4.3: the "pick latest" default must not depend on the index
        // JSON's listing order).
        let mut parsed: Vec<Version> = versions
            .iter()
            .filter_map(|v| Version::parse(v).ok())
            .collect();
        parsed.sort();
        return parsed.last().map(std::string::ToString::to_string);
    };
    // Real SemVer 2.0 matching. A requirement that fails to parse, or parses
    // but matches no available version, yields `None` only when truly absent —
    // here we return `None` so the caller surfaces a `DependencyNotFound`
    // (silent "latest" fallback for a typo'd/mismatched requirement would be
    // the wrong, stub-era behavior).
    let req = VersionReq::parse(req).ok()?;
    let mut matching: Vec<Version> = versions
        .iter()
        .filter_map(|v| Version::parse(v).ok())
        .filter(|v| req.matches(v))
        .collect();
    matching.sort();
    matching.last().map(std::string::ToString::to_string)
}

/// Trait for fetching crate metadata and source from a remote registry.
///
/// Implementations can use HTTP, a local cache, or a mock for testing.
/// The default build ships without a registry client; one is constructed
/// only when the `registry` feature is enabled.
pub trait RegistryClient {
    /// T192-PATCHED [GLYIP-6]: expose the resolved registry base URL for
    /// lockfile provenance. Default impl returns the public index so
    /// mocks and less-specific impls keep working unchanged.
    fn base_url_display(&self) -> String {
        "https://index.glyim.dev".to_string()
    }

    /// Fetch the index entry for a crate from the registry.
    fn fetch_index(&self, name: &str) -> GlyipResult<IndexEntry>;

    /// Download a crate's source tarball and extract it to `dest`.
    ///
    /// Returns the path to the extracted source directory.
    ///
    /// `expected_checksum` is the sha256 hex recorded in the lockfile (or
    /// registry index entry). Implementations MUST verify it; a missing
    /// checksum is treated as an error (plan P0-3 — "refusing download").
    fn download_crate(
        &self,
        name: &str,
        version: &str,
        expected_checksum: Option<&str>,
        dest: &Path,
    ) -> GlyipResult<PathBuf>;
}

/// Verify a downloaded crate tarball's sha256 against the expected hex.
///
/// P0-3 (production-readiness plan §5). Returns an error if the checksum is
/// missing (nothing to verify against — refuse the download rather than
/// trust arbitrary bytes) or mismatched (tampered / corrupt tarball).
///
/// Centralised so the *callers* of `RegistryClient::download_crate` and the
/// tests all agree on the semantics.
pub(crate) fn verify_checksum(
    bytes: &[u8],
    expected: Option<&str>,
    name: &str,
    version: &str,
) -> GlyipResult<()> {
    let Some(hex) = expected else {
        return Err(GlyipError::RegistryError(format!(
            "registry entry for {name}@{version} has no checksum; refusing download"
        )));
    };
    let got = Sha256::digest(bytes);
    // `Sha256::digest` returns a `GenericArray<u8, ...>`; format the bytes
    // manually (LowerHex is not implemented for it).
    let got_hex: String = got.iter().fold(String::with_capacity(64), |mut acc, b| {
        use std::fmt::Write;
        let _ = write!(acc, "{b:02x}");
        acc
    });
    if got_hex != hex {
        return Err(GlyipError::RegistryError(format!(
            "checksum mismatch for {name}@{version}: expected {hex}, got {got_hex}"
        )));
    }
    Ok(())
}

/// HTTP-based registry client that fetches from a remote crate index.
///
/// Uses the `reqwest` blocking client for HTTP requests and supports
/// gzip-compressed `.crate` tarballs (the standard format).
#[cfg(feature = "registry")]
#[derive(Debug)]
pub struct HttpRegistryClient {
    base_url: String,
    client: reqwest::blocking::Client,
    cache_dir: PathBuf,
}

#[cfg(feature = "registry")]
impl HttpRegistryClient {
    /// Create a new HTTP registry client.
    ///
    /// `base_url` is the registry root (e.g. `https://index.glyim.dev`).
    /// `cache_dir` is where downloaded crates are stored.
    #[must_use]
    pub fn new(base_url: &str, cache_dir: PathBuf) -> Self {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client,
            cache_dir,
        }
    }

    /// Return the cache directory path.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }
    /// T192-PATCHED [GLYIP-6]: expose the resolved base URL so the
    /// lockfile records real provenance (custom or local indexes were
    /// being silently rewritten to the public URL).
    #[must_use]
    pub fn base_url_display(&self) -> String {
        self.base_url.clone()
    }
}

#[cfg(feature = "registry")]
impl RegistryClient for HttpRegistryClient {
    fn base_url_display(&self) -> String {
        self.base_url.clone()
    }

    fn fetch_index(&self, name: &str) -> GlyipResult<IndexEntry> {
        validate_crate_name(name)?;
        let url = format!("{}/index/{}.json", self.base_url, name);
        debug!("Fetching index for '{}' from {}", name, url);

        let response = self
            .client
            .get(&url)
            .send()
            .map_err(|e| GlyipError::RegistryError(format!("fetch index '{name}': {e}")))?;

        if !response.status().is_success() {
            return Err(GlyipError::RegistryError(format!(
                "registry returned {} for '{}'",
                response.status(),
                name
            )));
        }

        let body = read_capped(
            response,
            MAX_REGISTRY_INDEX_BYTES,
            &format!("registry index for '{name}'"),
        )?;
        let entry: IndexEntry = serde_json::from_slice(&body)
            .map_err(|e| GlyipError::RegistryError(format!("parse index '{name}': {e}")))?;

        info!(
            "Fetched index for '{}' with {} versions",
            name,
            entry.versions.len()
        );
        Ok(entry)
    }

    fn download_crate(
        &self,
        name: &str,
        version: &str,
        expected_checksum: Option<&str>,
        dest: &Path,
    ) -> GlyipResult<PathBuf> {
        validate_crate_name(name)?;
        validate_version_component(version)?;
        let url = format!(
            "{}/crates/{}/{}-{}.crate",
            self.base_url, name, name, version
        );
        debug!("Downloading '{}' v{} from {}", name, version, url);

        let response =
            self.client.get(&url).send().map_err(|e| {
                GlyipError::RegistryError(format!("download '{name}' v{version}: {e}"))
            })?;

        if !response.status().is_success() {
            return Err(GlyipError::RegistryError(format!(
                "registry returned {} for '{}' v{}",
                response.status(),
                name,
                version
            )));
        }

        let bytes = read_capped(
            response,
            MAX_CRATE_TARBALL_BYTES,
            &format!("crate tarball '{name}' v{version}"),
        )?;

        // P0-3 (production-readiness plan §5): verify the sha256 before
        // trusting the tarball. The plan's own test is "tamper a .crate
        // file → build must hard-fail on checksum" — this is that gate.
        verify_checksum(&bytes, expected_checksum, name, version)?;

        // Persist the tarball to cache.
        std::fs::create_dir_all(dest)?;
        let tarball_path = dest.join(format!("{name}-{version}.crate"));
        std::fs::write(&tarball_path, &bytes)?;

        // Extract the gzip + tar archive.
        let extract_dir = dest.join(format!("{name}-{version}"));
        std::fs::create_dir_all(&extract_dir)?;
        extract_crate_archive(
            name,
            version,
            &bytes,
            &extract_dir,
            MAX_CRATE_UNPACKED_BYTES,
        )?;

        info!("Downloaded and extracted '{}' v{}", name, version);
        Ok(extract_dir)
    }
}

/// Read at most `max` bytes from `reader`, refusing an oversized stream
/// before it can grow without bound.
#[cfg(feature = "registry")]
fn read_capped<R: std::io::Read>(reader: R, max: u64, what: &str) -> GlyipResult<Vec<u8>> {
    use std::io::Read as _;
    let mut body = Vec::new();
    reader
        .take(max.saturating_add(1))
        .read_to_end(&mut body)
        .map_err(|e| GlyipError::RegistryError(format!("read {what}: {e}")))?;
    if body.len() as u64 > max {
        return Err(GlyipError::RegistryError(format!(
            "{what} exceeds the {max}-byte limit"
        )));
    }
    Ok(body)
}

/// Decompress and unpack a `.crate` archive under the decompression bomb cap
/// and per-entry path/type policy.
#[cfg(feature = "registry")]
fn extract_crate_archive(
    name: &str,
    version: &str,
    bytes: &[u8],
    extract_dir: &Path,
    max_unpacked: u64,
) -> GlyipResult<()> {
    use std::io::Read as _;
    use std::path::Component;

    // Decompress under a hard byte cap first (bounds a gzip bomb), then
    // walk the tar from memory with per-entry path/type checks.
    let mut unpacked = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(max_unpacked.saturating_add(1))
        .read_to_end(&mut unpacked)
        .map_err(|e| GlyipError::RegistryError(format!("extract '{name}' v{version}: {e}")))?;
    if unpacked.len() as u64 > max_unpacked {
        return Err(GlyipError::RegistryError(format!(
            "crate '{name}' v{version} decompresses beyond the {max_unpacked}-byte limit"
        )));
    }
    let mut archive = tar::Archive::new(&unpacked[..]);
    for entry in archive
        .entries()
        .map_err(|e| GlyipError::RegistryError(format!("extract '{name}' v{version}: {e}")))?
    {
        let mut entry = entry
            .map_err(|e| GlyipError::RegistryError(format!("extract '{name}' v{version}: {e}")))?;
        let path = entry
            .path()
            .map_err(|e| GlyipError::RegistryError(format!("extract '{name}' v{version}: {e}")))?
            .into_owned();
        if path.is_absolute()
            || path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(GlyipError::RegistryError(format!(
                "extract '{name}' v{version}: archive path '{}' escapes the extraction directory",
                path.display()
            )));
        }
        if !matches!(
            entry.header().entry_type(),
            tar::EntryType::Regular | tar::EntryType::Directory
        ) {
            return Err(GlyipError::RegistryError(format!(
                "extract '{name}' v{version}: archive entry '{}' is not a regular file or directory",
                path.display()
            )));
        }
        let unpacked = entry
            .unpack_in(extract_dir)
            .map_err(|e| GlyipError::RegistryError(format!("extract '{name}' v{version}: {e}")))?;
        if !unpacked {
            return Err(GlyipError::RegistryError(format!(
                "extract '{name}' v{version}: archive entry '{}' was refused by the extractor",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Build the transitive sub-dependency list for a resolved index version.
///
/// Reads `entry.dependencies[version]` (a `Vec<IndexDependency>`), mapping
/// each to `(name, version_req, path)` where path is always `None` for
/// registry-indexed crates (their deps are resolved through the index too).
fn sub_deps_from_index(
    entry: &IndexEntry,
    version: &str,
) -> Vec<(String, Option<String>, Option<PathBuf>)> {
    entry
        .dependencies
        .get(version)
        .map(|deps| {
            deps.iter()
                .map(|d| (d.name.clone(), d.version_req.clone(), None))
                .collect()
        })
        .unwrap_or_default()
}

/// Resolves the full dependency graph for a project.
pub struct DependencyResolver {
    index: CrateIndex,
    registry_client: Option<Box<dyn RegistryClient>>,
    git_fetcher: Option<Box<dyn GitFetcher>>,
}

impl std::fmt::Debug for DependencyResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DependencyResolver")
            .field("index", &self.index)
            .field("has_registry_client", &self.registry_client.is_some())
            .field("has_git_fetcher", &self.git_fetcher.is_some())
            .finish()
    }
}

impl DependencyResolver {
    /// Create a new resolver with the given crate index.
    #[must_use]
    pub fn new(index: CrateIndex) -> Self {
        Self {
            index,
            registry_client: None,
            git_fetcher: None,
        }
    }

    /// Create a resolver with an empty index (for path-only dependencies).
    #[must_use]
    pub fn new_no_index() -> Self {
        Self {
            index: CrateIndex::new(),
            registry_client: None,
            git_fetcher: None,
        }
    }

    /// Attach a registry client for remote dependency resolution.
    ///
    /// When a dependency is not found in the local [`CrateIndex`], the
    /// resolver will attempt to fetch its metadata from the registry.
    #[must_use]
    pub fn with_registry_client(mut self, client: Box<dyn RegistryClient>) -> Self {
        self.registry_client = Some(client);
        self
    }

    /// Attach a git fetcher for git-dependency resolution (plan §23.2).
    ///
    /// When omitted, a default [`GitCommandFetcher`] (shelling out to the
    /// system `git`) is used. Tests inject a mock to avoid network access.
    #[must_use]
    pub fn with_git_fetcher(mut self, fetcher: Box<dyn GitFetcher>) -> Self {
        self.git_fetcher = Some(fetcher);
        self
    }

    /// Resolve all dependencies from a `GlyipToml` and produce a `Lockfile`.
    ///
    /// For dependencies not found in the local index, falls back to the
    /// Performs a breadth-first traversal that also resolves each resolved
    /// crate's own dependencies (transitive resolution), not just the root
    /// project's direct dependencies.
    pub fn resolve(&self, config: &GlyipToml, project_dir: &Path) -> GlyipResult<Lockfile> {
        let mut lockfile = Lockfile::new();
        let mut visited: FxHashSet<String> = FxHashSet::default();
        // Queue element: (name, version_req, path (if path dep), base dir to
        // resolve this dep's own path deps relative to). `base` is `None` for
        // deps declared relative to the project root (or registry deps), and
        // `Some(dir)` when the dep was itself pulled in by a path dependency
        // (so its nested path deps resolve relative to that crate's dir).
        let mut visit_stack: VecDeque<(String, Option<String>, Option<PathBuf>, Option<PathBuf>)> =
            VecDeque::new();
        // Every version requirement seen for each crate name, across the whole
        // graph (direct + transitive). Used for plan §23.2 semver conflict
        // detection: a crate required with mutually-incompatible requirements
        // must error rather than silently resolve to the first one.
        // Each entry is `(requester, requirement)` so the conflict diagnostic can
        // name every dependent that introduced a requirement (plan §4.3).
        let mut collected_reqs: FxHashMap<String, Vec<(String, String)>> = FxHashMap::default();

        // Seed the stack with direct dependencies. The requester for a direct
        // dependency is the project's own package.
        let root_requester = config.package.name.clone();
        for (name, dep) in config.all_dependencies() {
            let version = dep.version().map(String::from);
            let path = dep.path().map(PathBuf::from);
            if let Some(ref v) = version {
                collected_reqs
                    .entry(name.clone())
                    .or_default()
                    .push((root_requester.clone(), v.clone()));
            }
            visit_stack.push_back((name.clone(), version, path, None));
        }

        // Process dependencies breadth-first, enqueuing each resolved crate's
        // own (transitive) dependencies.
        while let Some((name, version_req, path, base)) = visit_stack.pop_front() {
            validate_crate_name(&name)?;
            // P2-F1: the visited set must distinguish *path* deps with the
            // same crate name. Before this, `foo = { path = "a" }` and
            // `bar = { path = "b" }` where `a/Glyip.toml` and `b/Glyip.toml`
            // both declare `[package] name = "foo"` would collide: the second
            // one's key (`foo(git)`) matched the first, was treated as
            // already-visited, and its dependencies were silently never
            // enqueued. The lockfile then had a `foo` entry with `bar`'s
            // transitive deps missing — an incomplete lockfile with no error.
            //
            // Fix: include the resolved path in the key when present. Same
            // crate name + same path still dedupes (correct: re-visiting the
            // same directory is a real cycle / diamond); same name + different
            // paths no longer collides.
            let key = if let Some(ref p) = path {
                format!("{}@{}(path)", name, p.display())
            } else if let Some(ref v) = version_req {
                format!("{name}-{v}(git)")
            } else {
                format!("{name}(git)")
            };

            if visited.contains(&key) {
                continue;
            }
            visited.insert(key.clone());

            // Git dependency (plan §23.2): route to the git resolver.
            let git_spec = config
                .dependencies
                .get(&name)
                .and_then(super::config::Dependency::git_spec)
                .or_else(|| {
                    config
                        .dev_dependencies
                        .get(&name)
                        .and_then(super::config::Dependency::git_spec)
                });

            let (locked, sub_deps) = if let Some(spec) = git_spec {
                let url = config
                    .dependencies
                    .get(&name)
                    .and_then(|d| d.git())
                    .or_else(|| config.dev_dependencies.get(&name).and_then(|d| d.git()))
                    .unwrap_or("")
                    .to_string();
                let fetched = self.fetch_git_dep(&name, &url, &spec)?;
                (fetched, Vec::new())
            } else if path.is_some() {
                // Absolute directory for a path dependency: if it's relative and we
                // were reached from a path dep, join against that crate's dir;
                // otherwise against the project root.
                let abs_path = path.as_ref().map(|p| {
                    if p.is_absolute() {
                        p.clone()
                    } else if let Some(ref b) = base {
                        b.join(p)
                    } else {
                        project_dir.join(p)
                    }
                });
                if let Some(ref abs) = abs_path {
                    self.resolve_path_dep(&name, abs, project_dir)?
                } else {
                    unreachable!("path.is_some() but abs_path is None")
                }
            } else {
                // Index / registry dependency.
                self.resolve_registry_dep(&name, version_req.as_deref())?
            };

            lockfile.add_crate(locked);

            // Enqueue transitive dependencies discovered for the crate we just
            // resolved. A path sub-dependency carries its own (relative) path
            // and must resolve its own nested path deps against this crate's
            // directory, so pass that as the new `base`.
            for (dep_name, dep_version_req, dep_path) in sub_deps {
                if let Some(ref v) = dep_version_req {
                    collected_reqs
                        .entry(dep_name.clone())
                        .or_default()
                        .push((name.clone(), v.clone()));
                }
                let dep_base = if dep_path.is_some() {
                    path.clone()
                } else {
                    None
                };
                visit_stack.push_back((dep_name, dep_version_req, dep_path, dep_base));
            }
        }

        // Cycle detection on the resolved graph.
        self.detect_cycles(&lockfile)?;

        // Plan §23.2: semver conflict detection. For every crate name that was
        // required with multiple distinct version requirements across the
        // graph, the single version we locked must satisfy ALL of them; if it
        // does not, the requirements are mutually unsatisfiable.
        self.check_version_conflicts(&lockfile, &collected_reqs)?;

        Ok(lockfile)
    }

    /// Verify that each locked crate satisfies every version requirement
    /// gathered for it across the dependency graph (plan §23.2 / §4.3).
    fn check_version_conflicts(
        &self,
        lockfile: &Lockfile,
        collected_reqs: &FxHashMap<String, Vec<(String, String)>>,
    ) -> GlyipResult<()> {
        for (name, edges) in collected_reqs {
            // Deduplicate requirements before checking, but keep every
            // (requester, requirement) edge so the diagnostic can name all
            // dependents that disagree (plan §4.3).
            let unique_reqs: Vec<&String> = {
                let mut seen: Vec<&String> = Vec::new();
                for (_, req) in edges {
                    if !seen.contains(&req) {
                        seen.push(req);
                    }
                }
                seen
            };
            if unique_reqs.len() < 2 {
                continue;
            }
            // Find the version actually locked for this crate name.
            let locked_version = lockfile
                .crates()
                .find(|c| c.name == *name)
                .map(|c| c.version.clone());
            let satisfied = if let Some(ref v) = locked_version {
                match Version::parse(v) {
                    Ok(parsed) => unique_reqs
                        .iter()
                        .all(|req| VersionReq::parse(req).is_ok_and(|r| r.matches(&parsed))),
                    Err(_) => false,
                }
            } else {
                false
            };
            if !satisfied {
                return Err(GlyipError::DependencyConflict {
                    name: name.clone(),
                    requirements: unique_reqs.into_iter().cloned().collect(),
                    requesters: edges.clone(),
                    resolved: locked_version,
                });
            }
        }
        Ok(())
    }

    /// Resolve a dependency from the local index or remote registry.
    ///
    /// Returns the [`LockedCrate`] plus the list of its own dependencies
    /// `(name, version_req, path)` so the caller can enqueue them for
    /// transitive resolution.
    /// P2-F2: the base URL to record in a `CrateSource::Registry` entry.
    ///
    /// Prefers the attached `RegistryClient`'s `base_url_display()` so the
    /// lockfile records the *actual* registry the crate was resolved
    /// against (e.g. a corporate mirror, or a test mock). Falls back to
    /// the public index only if no client is present — but that case is
    /// unreachable in `resolve_registry_dep` today, since the same function
    /// returns `DependencyNotFound` before reaching the lockfile-write
    /// branch when `registry_client.is_none()`. The fallback is defensive
    /// so a future caller cannot accidentally write an empty URL.
    ///
    /// Before this fix, the URL was hardcoded to `"https://index.glyim.dev"`
    /// at the `CrateSource::Registry` construction site, so a user
    /// resolving against a custom registry got a correct *download* (the
    /// client used its own `self.base_url`) but a wrong *lockfile
    /// provenance* entry — anyone reading the lockfile would see the
    /// public index, not where the crate actually came from.
    fn current_registry_base_url(&self) -> String {
        self.registry_client.as_ref().map_or_else(
            || "https://index.glyim.dev".to_string(),
            |c| c.base_url_display(),
        )
    }

    fn resolve_registry_dep(
        &self,
        name: &str,
        version_req: Option<&str>,
    ) -> GlyipResult<(LockedCrate, Vec<(String, Option<String>, Option<PathBuf>)>)> {
        // Try the local index first.
        match self.index.resolve_version(name, version_req) {
            Ok(version) => {
                let entry = self.index.get(name).ok_or_else(|| {
                    GlyipError::DependencyNotFound {
                        name: name.to_string(),
                        version: version_req.map(String::from),
                    }
                })?;
                let checksum = entry.checksums.get(&version).cloned().unwrap_or_default();
                let sub_deps = sub_deps_from_index(entry, &version);
                let locked = LockedCrate {
                    name: name.to_string(),
                    version: version.clone(),
                    source: CrateSource::Registry {
                        // T192-PATCHED [GLYIP-6]: use the client's actual
                        // base URL rather than hardcoding the public index
                        // — a custom or local index would otherwise get
                        // the wrong provenance in the lockfile.
                        url: self
                            .registry_client
                            .as_ref().map_or_else(|| "local-index".to_string(), |c| c.base_url_display()),
                        checksum,
                    },
                    dependencies: sub_deps
                        .iter()
                        .map(|(n, v, _)| (n.clone(), v.clone().unwrap_or_default()))
                        .collect(),
                };
                Ok((locked, sub_deps))
            }
            Err(_) if self.registry_client.is_some() => {
                // Fall back to the registry client.
                let Some(client) = self.registry_client.as_ref() else {
                    return Err(GlyipError::DependencyNotFound {
                        name: name.to_string(),
                        version: version_req.map(String::from),
                    });
                };
                debug!(
                    "Dependency '{}' not in local index, fetching from registry",
                    name
                );
                let entry = client.fetch_index(name)?;

                let version = if let Some(req) = version_req {
                    // T135-PATCHED: no fallback to `versions.first()`.
                    // The previous `.or_else(|| entry.versions.first()
                    // .cloned())` silently locked `foo = "0.9"` at
                    // whatever came first in the registry index (say
                    // `2.0.0`), producing confusing downstream
                    // "mutually unsatisfiable" errors. The local-index
                    // path already errors on unsatisfiable reqs; this
                    // now matches.
                    select_best_version(&entry.versions, Some(req))
                        .ok_or_else(|| GlyipError::DependencyNotFound {
                            name: name.to_string(),
                            version: version_req.map(String::from),
                        })?
                } else {
                    // No requirement: pick the highest available version
                    // deterministically (plan §4.3) rather than relying on the
                    // JSON listing order.
                    select_best_version(&entry.versions, None).ok_or_else(|| {
                        GlyipError::DependencyNotFound {
                            name: name.to_string(),
                            version: None,
                        }
                    })?
                };

                let checksum = entry.checksums.get(&version).cloned().unwrap_or_default();
                let sub_deps = sub_deps_from_index(&entry, &version);

                debug!("Resolved '{}' v{} from remote registry", name, version);

                let locked = LockedCrate {
                    name: name.to_string(),
                    version,
                    source: CrateSource::Registry {
                        // P2-F2: record the actual registry the client
                        // resolved against, not a hardcoded public-index
                        // URL. See `current_registry_base_url`.
                        url: self.current_registry_base_url(),
                        checksum,
                    },
                    dependencies: sub_deps
                        .iter()
                        .map(|(n, v, _)| (n.clone(), v.clone().unwrap_or_default()))
                        .collect(),
                };
                Ok((locked, sub_deps))
            }
            Err(_) if self.registry_client.is_none() => Err(GlyipError::DependencyNotFound {
                name: name.to_string(),
                version: version_req.map(|v| {
                    format!(
                        "{v} (hint: no registry client configured — build glyip with `--features registry` or provide a local index entry for '{name}')"
                    )
                }),
            }),
            Err(e) => Err(e),
        }
    }

    /// Resolve a path-based dependency.
    ///
    /// Returns the [`LockedCrate`] plus the sub-project's own dependencies
    /// `(name, version_req, path)` (read from its `Glyip.toml`) so the caller
    /// can enqueue them for transitive resolution.
    /// Resolve a single path dependency.
    ///
    /// P2-F1: `project_dir` is the lockfile-writing root. The `path` field
    /// stored in `CrateSource::Path` is written **relative to `project_dir`**
    /// when the dependency lives inside the project tree, so a committed
    /// `Glyip.lock` is portable across machines (previously it embedded
    /// absolute paths from whatever machine generated it, breaking
    /// collaborators and CI). Paths *outside* the project tree stay
    /// absolute — they are necessarily unportable, and rewriting them would
    /// fabricate a relative path that does not resolve from the project
    /// directory.
    fn resolve_path_dep(
        &self,
        name: &str,
        path: &Path,
        project_dir: &Path,
    ) -> GlyipResult<(LockedCrate, Vec<(String, Option<String>, Option<PathBuf>)>)> {
        let config = GlyipToml::read_from_dir(path).unwrap_or_else(|_| GlyipToml {
            package: crate::config::PackageConfig {
                name: name.to_string(),
                version: "0.1.0".to_string(),
                edition: "2024".to_string(),
                authors: Vec::new(),
                description: None,
                bin: None,
                lib: None,
            },
            dependencies: BTreeMap::new(),
            dev_dependencies: BTreeMap::new(),
            registry: None,
        });

        let mut sub_deps: Vec<(String, Option<String>, Option<PathBuf>)> = Vec::new();
        for (dep_name, dep) in config.all_dependencies() {
            sub_deps.push((
                dep_name.clone(),
                dep.version().map(String::from),
                dep.path().map(PathBuf::from),
            ));
        }

        // P2-F1: store the path relative to the project root when possible.
        // `path` is already the fully-resolved absolute path (the caller
        // joined it with `project_dir` or an ancestor crate's base dir), so
        // stripping the project prefix yields the portable form. Empty
        // relative path (dep *is* the project root — impossible in practice,
        // but strip_prefix returns `""` for equal paths on all targets)
        // falls back to the absolute form so we never emit an empty string.
        let stored_path = path
            .strip_prefix(project_dir)
            .ok()
            .filter(|rel| !rel.as_os_str().is_empty())
            .map_or_else(
                || path.to_string_lossy().into_owned(),
                |rel| rel.to_string_lossy().into_owned(),
            );

        let locked = LockedCrate {
            name: name.to_string(),
            version: config.package.version.clone(),
            source: CrateSource::Path { path: stored_path },
            dependencies: sub_deps
                .iter()
                .map(|(n, v, _)| (n.clone(), v.clone().unwrap_or_default()))
                .collect(),
        };
        Ok((locked, sub_deps))
    }

    /// Resolve a git dependency (plan §23.2):
    ///
    /// 1. Resolve the [`GitSpec`] to a concrete commit via the [`GitFetcher`].
    /// 2. Fetch/checkout the source into the shared git cache keyed by the
    ///    repository URL, so repeated resolves reuse the clone.
    /// 3. Read the checked-out `Glyip.toml` for the real version and the
    ///    crate's own (transitive) dependencies.
    /// 4. Produce a [`LockedCrate`] with `CrateSource::Git` recording the URL
    ///    and resolved commit.
    fn fetch_git_dep(
        &self,
        name: &str,
        url: &str,
        spec: &crate::config::GitSpec,
    ) -> GlyipResult<LockedCrate> {
        let owned_fetcher: Box<dyn GitFetcher> =
            Box::new(GitCommandFetcher::new(global_git_cache_dir()));
        let fetcher: &dyn GitFetcher = self
            .git_fetcher
            .as_ref()
            .map_or(owned_fetcher.as_ref(), std::convert::AsRef::as_ref);

        let rev = fetcher.resolve_rev(url, spec)?;

        // Cache checkout keyed by a stable hash of the URL so two deps pointing
        // at the same repo share one clone.
        let repo_dir = global_git_cache_dir().join(repo_cache_name(url));
        std::fs::create_dir_all(&repo_dir)?;
        let checkout = fetcher.fetch(url, &rev, &repo_dir)?;

        let config = GlyipToml::read_from_dir(&checkout).unwrap_or_else(|_| GlyipToml {
            package: crate::config::PackageConfig {
                name: name.to_string(),
                version: rev.clone(),
                edition: "2024".to_string(),
                authors: Vec::new(),
                description: None,
                bin: None,
                lib: None,
            },
            dependencies: BTreeMap::new(),
            dev_dependencies: BTreeMap::new(),
            registry: None,
        });

        let mut sub_deps: Vec<(String, Option<String>, Option<PathBuf>)> = Vec::new();
        for (dep_name, dep) in config.all_dependencies() {
            sub_deps.push((
                dep_name.clone(),
                dep.version().map(String::from),
                dep.path().map(PathBuf::from),
            ));
        }

        let (branch, tag) = match spec {
            crate::config::GitSpec::Branch(b) => (Some(b.clone()), None),
            crate::config::GitSpec::Tag(t) => (None, Some(t.clone())),
            _ => (None, None),
        };

        let locked = LockedCrate {
            name: name.to_string(),
            version: config.package.version.clone(),
            source: CrateSource::Git {
                url: url.to_string(),
                rev: Some(rev),
                branch,
                tag,
            },
            dependencies: sub_deps
                .iter()
                .map(|(n, v, _)| (n.clone(), v.clone().unwrap_or_default()))
                .collect(),
        };
        Ok(locked)
    }

    /// Download a crate's source code from the registry.
    ///
    /// Returns the path to the extracted source directory.
    pub fn download_crate(&self, locked: &LockedCrate, cache_dir: &Path) -> GlyipResult<PathBuf> {
        if let Some(ref client) = self.registry_client
            && let CrateSource::Registry { checksum, .. } = &locked.source
        {
            validate_crate_name(&locked.name)?;
            validate_version_component(&locked.version)?;
            // P0-3: pass the locked checksum through so the client can
            // verify the tarball. Empty string means the index entry had
            // no checksum — treated as None, which `verify_checksum`
            // rejects ("no checksum; refusing download").
            let expected = if checksum.is_empty() {
                None
            } else {
                Some(checksum.as_str())
            };
            let dest = cache_dir.join("registry").join(&locked.name);
            return client.download_crate(&locked.name, &locked.version, expected, &dest);
        }
        Err(GlyipError::RegistryError(format!(
            "no registry client available to download '{}'",
            locked.name
        )))
    }

    /// Detect dependency cycles by checking for back-edges.
    pub fn detect_cycles(&self, lockfile: &Lockfile) -> GlyipResult<()> {
        // Build an adjacency list using owned Strings.
        let mut graph: FxHashMap<String, Vec<String>> = FxHashMap::default();
        for locked in lockfile.crates() {
            let deps: Vec<String> = locked.dependencies.keys().cloned().collect();
            graph.insert(locked.name.clone(), deps);
        }

        // DFS-based cycle detection using owned names.
        let mut white: FxHashSet<String> = graph.keys().cloned().collect();
        let mut gray: FxHashSet<String> = FxHashSet::default();
        let mut black: FxHashSet<String> = FxHashSet::default();
        let mut path: Vec<String> = Vec::new();

        let nodes: Vec<String> = graph.keys().cloned().collect();
        for node in nodes {
            if white.contains(&node) {
                Self::dfs_cycle(&node, &graph, &mut white, &mut gray, &mut black, &mut path)?;
            }
        }
        Ok(())
    }

    fn dfs_cycle(
        node: &str,
        graph: &FxHashMap<String, Vec<String>>,
        white: &mut FxHashSet<String>,
        gray: &mut FxHashSet<String>,
        black: &mut FxHashSet<String>,
        path: &mut Vec<String>,
    ) -> GlyipResult<()> {
        white.remove(node);
        gray.insert(node.to_string());
        path.push(node.to_string());

        if let Some(neighbors) = graph.get(node) {
            for neighbor in neighbors {
                if gray.contains(neighbor) {
                    let cycle_start = path.iter().position(|n| n == neighbor).unwrap_or(0);
                    let cycle: Vec<String> = path[cycle_start..]
                        .iter()
                        .chain(std::iter::once(neighbor))
                        .cloned()
                        .collect();
                    return Err(GlyipError::DependencyCycle(cycle));
                }
                if white.contains(neighbor) {
                    Self::dfs_cycle(neighbor, graph, white, gray, black, path)?;
                }
            }
        }

        path.pop();
        gray.remove(node);
        black.insert(node.to_string());
        Ok(())
    }
}

/// Trait for fetching git repositories and resolving refs to commits.
///
/// Plan §23.2: abstracted so tests can inject a mock that returns
/// deterministic commits and checkouts without touching the network. The
/// production implementation ([`GitCommandFetcher`]) shells out to the system
/// `git`.
pub trait GitFetcher {
    /// Resolve a [`GitSpec`] to a concrete commit hash (or ref) for `url`.
    fn resolve_rev(&self, url: &str, spec: &crate::config::GitSpec) -> GlyipResult<String>;

    /// Ensure `url`@`rev` is checked out into `dest`, returning the checkout
    /// directory. Reuses an existing clone when present.
    fn fetch(&self, url: &str, rev: &str, dest: &Path) -> GlyipResult<PathBuf>;
}

/// Returns the shared git cache directory.
///
/// Honours `GLYIM_GIT_CACHE` if set, otherwise `$HOME/.cache/glyip/git`
/// (falling back to a temp dir if `$HOME` is unavailable).
fn global_git_cache_dir() -> PathBuf {
    if let Ok(p) = std::env::var("GLYIM_GIT_CACHE") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME")
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
    PathBuf::from(home).join(".cache").join("glyip").join("git")
}

/// Derive a filesystem-safe directory name for a git URL (stable hash).
///
/// P2-F1: previously used `std::collections::hash_map::DefaultHasher`,
/// whose output is not stable across Rust versions (the docs explicitly
/// disclaim stability) and whose seed is randomized in some configurations.
/// That meant the "shared git cache" could silently miss — the same URL
/// hashed to a different directory after a toolchain bump, re-cloning the
/// repo each time. SHA-256 of the URL is deterministic, stable, and
/// collision-resistant. First 16 bytes = 32 hex chars, well under the
/// 255-byte filesystem limit.
fn repo_cache_name(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let digest = hasher.finalize();
    let mut name = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(name, "{b:02x}");
    }
    name
}

/// Production [`GitFetcher`] that drives the system `git` binary.
#[derive(Debug, Clone)]
pub struct GitCommandFetcher {
    /// Shared cache root for cloned repositories.
    pub cache_dir: PathBuf,
}

impl GitCommandFetcher {
    /// Create a fetcher with an explicit cache directory.
    #[must_use]
    pub fn new(cache_dir: PathBuf) -> Self {
        Self { cache_dir }
    }

    fn git(&self, args: &[&str], cwd: Option<&Path>) -> GlyipResult<std::process::Output> {
        let mut cmd = std::process::Command::new("git");
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let output = cmd
            .args(args)
            .output()
            .map_err(|e| GlyipError::RegistryError(format!("failed to invoke git: {e}")))?;
        if !output.status.success() {
            return Err(GlyipError::RegistryError(format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        Ok(output)
    }
}

impl GitFetcher for GitCommandFetcher {
    fn resolve_rev(&self, url: &str, spec: &crate::config::GitSpec) -> GlyipResult<String> {
        let refspec = match spec {
            crate::config::GitSpec::Branch(b) => format!("refs/heads/{b}"),
            crate::config::GitSpec::Tag(t) => format!("refs/tags/{t}"),
            // For an exact rev or default branch, resolve after clone.
            crate::config::GitSpec::Rev(_) | crate::config::GitSpec::DefaultBranch => {
                return Ok(match spec {
                    crate::config::GitSpec::Rev(r) => r.clone(),
                    _ => "HEAD".to_string(),
                });
            }
        };
        // `git ls-remote` resolves the ref to a commit without cloning.
        let output = self.git(&["ls-remote", url, &refspec], None)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let first_line = stdout.lines().next().ok_or_else(|| {
            GlyipError::RegistryError(format!("git ls-remote {url} returned no refs"))
        })?;
        let commit = first_line.split_whitespace().next().ok_or_else(|| {
            GlyipError::RegistryError(format!("malformed ls-remote output: {first_line}"))
        })?;
        Ok(commit.to_string())
    }

    fn fetch(&self, url: &str, rev: &str, dest: &Path) -> GlyipResult<PathBuf> {
        let clone_target = dest.join(repo_cache_name(url));
        let existing = clone_target.join(".git").exists();

        if existing {
            // P2-F4: shallow fetch of the *specific* revision. `--depth 1
            // origin <rev>` transfers only the objects needed to reach that
            // commit, versus the previous `fetch --all` which pulled every
            // branch/tag/commit since the last sync. Fall back to full fetch
            // when the server refuses a shallow SHA fetch (a few self-hosted
            // servers require `uploadpack.allowReachableSHA1InWant`).
            let shallow = self.git(&shallow_fetch_args(rev), Some(&clone_target));
            if shallow.is_err() {
                tracing::warn!(
                    url = url,
                    rev = rev,
                    "shallow fetch refused by remote; falling back to full fetch --all (P2-F4)"
                );
                self.git(&["fetch", "--all"], Some(&clone_target))?;
            }
        } else {
            std::fs::create_dir_all(&clone_target)?;
            let dest_str = clone_target
                .to_str()
                .ok_or_else(|| {
                    GlyipError::RegistryError("git cache path is not valid UTF-8".to_string())
                })?
                .to_string();

            // P2-F4: shallow clone first. `--depth 1` fetches only the tip
            // of the default branch, dropping the entire repository history.
            // Then fetch the specific `rev` (if it is not the tip) at depth
            // 1. This turns a typical "clone a crate at tag v1.0.0" from
            // "transfer every commit since the project started" into
            // "transfer the one tree at v1.0.0".
            let shallow = self.git(&shallow_clone_args(url, &dest_str), None);
            if shallow.is_err() {
                tracing::warn!(
                    url = url,
                    "shallow clone refused by remote; falling back to full clone (P2-F4)"
                );
                // A failed shallow clone may leave a partial directory.
                std::fs::remove_dir_all(&clone_target).ok();
                std::fs::create_dir_all(&clone_target)?;
                self.git(&full_clone_args(url, &dest_str), None)?;
            } else {
                // Best-effort depth-1 fetch of the target rev when it is not
                // the default-branch tip (e.g. a tag or non-default branch).
                // Failure is non-fatal: if the server refuses, the checkout
                // below fails loudly with a `git checkout` error rather than
                // pretending success.
                let _ = self.git(&shallow_fetch_args(rev), Some(&clone_target));
            }
        }

        // Resolve a symbolic rev (e.g. HEAD or a branch name) to a concrete commit.
        let resolved = if rev == "HEAD" {
            let out = self.git(&["rev-parse", "HEAD"], Some(&clone_target))?;
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            rev.to_string()
        };
        self.git(&["checkout", &resolved], Some(&clone_target))?;
        Ok(clone_target)
    }
}

/// P2-F4: the `git clone` argument vector for a shallow clone.
///
/// Extracted from `fetch()` so a unit test can assert the `--depth 1` flag
/// is present without shelling out to a real `git` binary. Shallow-first
/// was added because the previous full clone transferred the entire
/// repository history for a crate pinned at a single tag.
pub(crate) fn shallow_clone_args<'a>(url: &'a str, dest: &'a str) -> Vec<&'a str> {
    vec!["clone", "--no-checkout", "--depth", "1", url, dest]
}

/// P2-F4: fallback `git clone` arguments (full history). Used when the
/// server refuses a shallow clone — some self-hosted git servers disable
/// shallow support entirely.
pub(crate) fn full_clone_args<'a>(url: &'a str, dest: &'a str) -> Vec<&'a str> {
    vec!["clone", "--no-checkout", url, dest]
}

/// P2-F4: the `git fetch` argument vector for a shallow fetch of a single
/// revision.
pub(crate) fn shallow_fetch_args(rev: &str) -> Vec<&str> {
    vec!["fetch", "--depth", "1", "origin", rev]
}

#[cfg(test)]
mod checksum_tests {
    use super::*;

    fn hex_of(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .fold(String::with_capacity(64), |mut acc, b| {
                use std::fmt::Write;
                let _ = write!(acc, "{b:02x}");
                acc
            })
    }

    #[test]
    fn valid_checksum_passes() {
        let bytes = b"hello, world";
        let hex = hex_of(bytes);
        verify_checksum(bytes, Some(&hex), "foo", "1.0.0").expect("test setup");
    }

    #[test]
    fn tampered_tarball_rejects() {
        // Simulate tampering: the bytes do not match the expected hash.
        let bytes = b"tampered contents";
        let hex = hex_of(b"the original contents");
        let err = verify_checksum(bytes, Some(&hex), "foo", "1.0.0").unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("checksum mismatch"), "got: {msg}");
        assert!(msg.contains("foo@1.0.0"), "got: {msg}");
    }

    #[test]
    fn missing_checksum_rejects() {
        let err = verify_checksum(b"anything", None, "foo", "1.0.0").unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("no checksum"), "got: {msg}");
        assert!(msg.contains("refusing download"), "got: {msg}");
    }
}

#[cfg(test)]
mod validation_tests {
    use super::*;

    #[test]
    fn crate_name_validation_enforces_length_and_charset() {
        validate_crate_name("good-name_1").expect("test setup");
        validate_crate_name(&"a".repeat(64)).expect("test setup");
        for bad in [
            "",
            &"a".repeat(65),
            "../escape",
            "a/b",
            "a\\b",
            "white space",
            "crate.g",
        ] {
            let err = validate_crate_name(bad).unwrap_err();
            assert!(
                format!("{err}").contains("invalid crate name"),
                "expected crate-name rejection for {bad:?}, got: {err}"
            );
        }
    }

    #[test]
    fn version_component_validation_rejects_traversal() {
        validate_version_component("1.0.0-alpha.1+build.5").expect("test setup");
        for bad in [
            "",
            "../escape",
            "1.0/escape",
            "1.0\\escape",
            "1.0.0 x",
            "1.0..0",
            &"1".repeat(129),
        ] {
            let err = validate_version_component(bad).unwrap_err();
            assert!(
                format!("{err}").contains("invalid crate version"),
                "expected version rejection for {bad:?}, got: {err}"
            );
        }
    }
}

#[cfg(test)]
#[cfg(feature = "registry")]
mod archive_tests {
    use super::*;

    fn gzip(data: &[u8]) -> Vec<u8> {
        use std::io::Write as _;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(data).expect("test setup");
        enc.finish().expect("test setup")
    }

    fn tar_entry(name: &str, data: &[u8], entry_type: tar::EntryType) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        let name_bytes = name.as_bytes();
        header.as_gnu_mut().expect("test setup").name[..name_bytes.len()]
            .copy_from_slice(name_bytes);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(entry_type);
        if entry_type == tar::EntryType::Symlink {
            header.set_link_name("target.g").expect("test setup");
        }
        header.set_cksum();
        builder.append(&header, data).expect("test setup");
        builder.into_inner().expect("test setup")
    }

    fn extract(bytes: &[u8], max_unpacked: u64) -> (GlyipResult<()>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("test setup");
        let dest = tmp.path().join("extract");
        std::fs::create_dir_all(&dest).expect("test setup");
        let result = extract_crate_archive("evil", "1.0.0", bytes, &dest, max_unpacked);
        (result, tmp)
    }

    #[test]
    fn read_capped_refuses_oversized_stream() {
        let err = read_capped(&[0u8; 1024][..], 512, "test stream").unwrap_err();
        assert!(
            format!("{err}").contains("exceeds the 512-byte limit"),
            "got: {err}"
        );
        let ok = read_capped(&[0u8; 512][..], 512, "test stream").expect("test setup");
        assert_eq!(ok.len(), 512);
    }

    #[test]
    fn tar_parent_traversal_is_rejected() {
        let archive = gzip(&tar_entry("../escape.g", b"x", tar::EntryType::Regular));
        let (result, tmp) = extract(&archive, 1024 * 1024);
        let err = result.unwrap_err();
        assert!(
            format!("{err}").contains("escapes the extraction directory"),
            "got: {err}"
        );
        assert!(!tmp.path().join("escape.g").exists());
    }

    #[test]
    fn tar_absolute_path_is_rejected() {
        let archive = gzip(&tar_entry("/etc/passwd", b"x", tar::EntryType::Regular));
        let (result, _tmp) = extract(&archive, 1024 * 1024);
        let err = result.unwrap_err();
        assert!(
            format!("{err}").contains("escapes the extraction directory"),
            "got: {err}"
        );
    }

    #[test]
    fn tar_symlink_entry_is_rejected() {
        let archive = gzip(&tar_entry("link.g", b"", tar::EntryType::Symlink));
        let (result, _tmp) = extract(&archive, 1024 * 1024);
        let err = result.unwrap_err();
        assert!(
            format!("{err}").contains("not a regular file or directory"),
            "got: {err}"
        );
    }

    #[test]
    fn gzip_bomb_beyond_decompression_cap_is_rejected() {
        let archive = gzip(&tar_entry(
            "big.bin",
            &vec![0u8; 8192],
            tar::EntryType::Regular,
        ));
        let (result, _tmp) = extract(&archive, 1024);
        let err = result.unwrap_err();
        assert!(
            format!("{err}").contains("decompresses beyond the 1024-byte limit"),
            "got: {err}"
        );
    }

    #[test]
    fn well_formed_archive_still_extracts() {
        let archive = gzip(&tar_entry(
            "pkg/src/lib.g",
            b"fn main() {}",
            tar::EntryType::Regular,
        ));
        let (result, tmp) = extract(&archive, 1024 * 1024);
        result.expect("test setup");
        assert!(
            tmp.path().join("extract/pkg/src/lib.g").is_file(),
            "regular nested entry must unpack"
        );
    }
}
