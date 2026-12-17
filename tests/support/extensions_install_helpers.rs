//! World state and fixture builders for the extension install scenarios.

use std::{cell::RefCell, io::Write};

use camino::{Utf8Path, Utf8PathBuf};
use color_eyre::eyre::{Context, Result, eyre};
use flate2::{Compression, write::GzEncoder};
use pg_embedded_setup_unpriv::{
    BootstrapError,
    BootstrapErrorKind,
    extensions::{
        ExtensionName,
        ExtensionRequest,
        InstalledExtension,
        ManifestSource,
        Sha256Hex,
        compile_target,
    },
    observability::Metric,
};
use tar::{EntryType, Header};

use super::extension_metrics::ScenarioMetrics;

/// Version directory the scratch tree is named after.
pub const PG_VERSION: &str = "17.11.0";

/// Regular files the fixture archive carries.
pub const FIXTURE_FILES: [(&str, &[u8]); 3] = [
    ("lib/fixture.so", b"\x7fELF-not-really"),
    (
        "share/extension/fixture.control",
        b"default_version = '1.0'\nmodule_pathname = '$libdir/fixture'\n",
    ),
    (
        "share/extension/fixture--1.0.sql",
        b"CREATE FUNCTION fixture() RETURNS int AS 'MODULE_PATHNAME' LANGUAGE C;\n",
    ),
];

/// State shared by the steps of one scenario.
pub struct ExtensionWorld {
    _temp: tempfile::TempDir,
    pub install_dir: Utf8PathBuf,
    pub cache_dir: Utf8PathBuf,
    pub manifest_path: Utf8PathBuf,
    pub archive_bytes: Vec<u8>,
    /// URL the manifest points at; a loopback server that serves the archive.
    pub archive_url: String,
    pub names: Vec<&'static str>,
    pub result: Option<Result<Vec<InstalledExtension>, BootstrapError>>,
    pub inode_before: Option<u64>,
    /// Recorder installed for a metrics scenario.
    pub metrics: Option<ScenarioMetrics>,
    /// One drain per install, in install order.
    pub install_metrics: Vec<Vec<Metric>>,
}

/// Fixture type shared with the scenario functions.
pub type ExtensionWorldFixture = Result<RefCell<ExtensionWorld>>;

/// Borrows the world or surfaces the fixture error.
///
/// # Errors
///
/// Returns the fixture construction error.
pub fn borrow_world(world: &ExtensionWorldFixture) -> Result<&RefCell<ExtensionWorld>> {
    world
        .as_ref()
        .map_err(|err| eyre!("extension world fixture failed: {err}"))
}

impl ExtensionWorld {
    /// Creates the scratch tree, the fixture archive in the cache and a manifest.
    ///
    /// # Errors
    ///
    /// Returns an error when the temporary tree cannot be created.
    pub fn new() -> Result<Self> {
        let temp = tempfile::tempdir().context("create scratch tempdir")?;
        let root = Utf8PathBuf::from_path_buf(temp.path().to_path_buf())
            .map_err(|path| eyre!("tempdir is not UTF-8: {}", path.display()))?;
        let install_dir = root.join(PG_VERSION);
        for sub in ["bin", "lib", "share/extension"] {
            std::fs::create_dir_all(install_dir.join(sub))?;
        }
        let cache_dir = root.join("ext-cache");
        let archive_bytes = fixture_archive(false)?;
        let archive_url = serve_forever(archive_bytes.clone())?;
        let mut world = Self {
            _temp: temp,
            install_dir,
            archive_url,
            cache_dir,
            manifest_path: root.join("manifest.json"),
            archive_bytes,
            names: vec!["fixture"],
            result: None,
            inode_before: None,
            metrics: None,
            install_metrics: Vec::new(),
        };
        world.publish(None)?;
        Ok(world)
    }

    /// Writes the archive into the cache and a manifest describing it,
    /// optionally recording a different digest than the archive has.
    ///
    /// # Errors
    ///
    /// Returns an error when the files cannot be written.
    pub fn publish(&mut self, digest_override: Option<Sha256Hex>) -> Result<()> {
        let real_digest = Sha256Hex::of_bytes(&self.archive_bytes);
        let is_seeded = digest_override.is_none();
        let recorded = digest_override.unwrap_or_else(|| real_digest.clone());
        let entry_dir = self.cache_dir.join(recorded.as_str());
        std::fs::create_dir_all(&entry_dir)?;
        if is_seeded {
            std::fs::write(entry_dir.join("fixture.tar.gz"), &self.archive_bytes)?;
        }
        let files: Vec<&str> = FIXTURE_FILES.iter().map(|(name, _)| *name).collect();
        let manifest = serde_json::json!({
            "schema_version": 1,
            "release": "v1.0.0",
            "generated_at": "2026-09-05T00:00:00+00:00",
            "extensions": [{
                "name": "fixture",
                "package": "fixture-pkg",
                "version": "1.0.0",
                "source": {
                    "repository": "https://example.invalid/fixture",
                    "tag": "v1.0.0",
                    "commit": "0123456789abcdef0123456789abcdef01234567",
                },
                "artifacts": [{
                    "postgresql": PG_VERSION,
                    "target": compile_target(),
                    "file": "fixture.tar.gz",
                    "url": self.archive_url,
                    "sha256": recorded.as_str(),
                    "size": self.archive_bytes.len(),
                    "files": files,
                }],
            }],
        });
        std::fs::write(&self.manifest_path, manifest.to_string())?;
        Ok(())
    }

    /// Builds the request the scenario installs.
    ///
    /// # Errors
    ///
    /// Returns an error when a name is invalid.
    pub fn request(&self) -> Result<ExtensionRequest> {
        let names = self
            .names
            .iter()
            .map(|name| ExtensionName::new(*name).map_err(|err| eyre!("{err}")))
            .collect::<Result<Vec<_>>>()?;
        Ok(ExtensionRequest {
            names,
            manifest: ManifestSource::Path {
                path: self.manifest_path.clone(),
                sha256: None,
            },
            cache_dir: self.cache_dir.clone(),
        })
    }

    /// Installs a recorder for the rest of the scenario.
    pub fn start_metrics_recorder(&mut self) { self.metrics = Some(ScenarioMetrics::install()); }

    /// Stores what the recorder has collected since the last drain.
    pub fn drain_metrics(&mut self) {
        if let Some(metrics) = &self.metrics {
            self.install_metrics.push(metrics.take());
        }
    }

    /// Removes the cached archive so the next install must download it.
    ///
    /// # Errors
    ///
    /// Returns an error when the entry exists and cannot be removed.
    pub fn clear_cache_entry(&self) -> Result<()> {
        let digest = Sha256Hex::of_bytes(&self.archive_bytes);
        let entry = self.cache_dir.join(digest.as_str()).join("fixture.tar.gz");
        match std::fs::remove_file(entry) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }

    /// Returns the kind of the recorded failure.
    ///
    /// # Errors
    ///
    /// Returns an error when no install ran or it succeeded.
    pub fn failure_kind(&self) -> Result<BootstrapErrorKind> {
        match &self.result {
            Some(Err(err)) => Ok(err.kind()),
            Some(Ok(_)) => Err(eyre!("install succeeded but a failure was expected")),
            None => Err(eyre!("no install has run")),
        }
    }

    /// Returns whether any fixture file exists in the scratch tree.
    #[must_use]
    pub fn tree_has_fixture_files(&self) -> bool {
        FIXTURE_FILES
            .iter()
            .any(|(name, _)| self.install_dir.join(name).exists())
    }

    /// Returns whether the escaping archive's destination exists.
    ///
    /// The escaping entry is `lib/../bin/evil`, which normalizes to `bin/evil`
    /// *inside* the installation tree rather than outside it, so the sandbox
    /// boundary is not what keeps it from being written; the archive
    /// validator is. Checking only the three legitimate fixture paths would
    /// therefore pass whether or not the hostile entry landed, which is the
    /// one thing that scenario exists to establish.
    #[must_use]
    pub fn tree_has_escape_destination(&self) -> bool {
        self.install_dir.join(ESCAPE_DESTINATION).exists()
    }
}

/// Where `lib/../bin/evil` would land if the validator let it through.
pub const ESCAPE_DESTINATION: &str = "bin/evil";

/// Builds the fixture gzip tar, optionally adding an entry that escapes `lib/`.
///
/// # Errors
///
/// Returns an error when the archive cannot be encoded.
pub fn fixture_archive(with_escape: bool) -> Result<Vec<u8>> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, body) in FIXTURE_FILES {
        append_raw(&mut builder, name, body)?;
    }
    if with_escape {
        append_raw(&mut builder, concat!("lib/../", "bin/evil"), b"x")?;
    }
    let encoder = builder.into_inner().context("finish tar")?;
    encoder.finish().context("finish gzip")
}

fn append_raw<W: Write>(builder: &mut tar::Builder<W>, name: &str, body: &[u8]) -> Result<()> {
    let mut header = Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_size(body.len() as u64);
    header.set_mode(0o600);
    let gnu = header
        .as_gnu_mut()
        .ok_or_else(|| eyre!("header is not GNU"))?;
    let bytes = name.as_bytes();
    gnu.name
        .get_mut(..bytes.len())
        .ok_or_else(|| eyre!("name too long for header"))?
        .copy_from_slice(bytes);
    header.set_cksum();
    builder.append(&header, body).context("append entry")?;
    Ok(())
}

/// Returns the inode of a file for identity comparisons.
///
/// # Errors
///
/// Returns an error when the file cannot be inspected.
#[cfg(unix)]
pub fn inode_of(path: &Utf8Path) -> Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(path)?.ino())
}

/// Non-Unix stand-in: a rename-into-place creates a new file, so the
/// creation timestamp changes when the installer rewrites a file.
///
/// # Errors
///
/// Returns an error when the file cannot be inspected or has no creation time.
#[cfg(not(unix))]
pub fn inode_of(path: &Utf8Path) -> Result<u64> {
    let created = std::fs::metadata(path)?.created()?;
    let nanos = created
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| eyre!("creation time before the epoch: {err}"))?
        .as_nanos();
    u64::try_from(nanos).map_err(|_| eyre!("creation time does not fit in u64"))
}

/// Serves `body` to every HTTP request on a loopback port for the life of the
/// process and returns the URL. The server thread is detached; the test
/// process exit reaps it.
///
/// # Errors
///
/// Returns an error when the loopback port cannot be bound.
pub fn serve_forever(body: Vec<u8>) -> Result<String> {
    use std::{io::Read, net::TcpListener};
    let listener = TcpListener::bind("127.0.0.1:0").context("bind loopback")?;
    let port = listener.local_addr().context("local addr")?.port();
    std::thread::spawn(move || {
        for incoming in listener.incoming() {
            let Ok(mut stream) = incoming else {
                return;
            };
            let mut request = [0_u8; 4096];
            if stream.read(&mut request).is_err() {
                continue;
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            // A client that hangs up early is not this fixture's concern.
            let _served = stream
                .write_all(head.as_bytes())
                .and_then(|()| stream.write_all(&body));
        }
    });
    Ok(format!("http://127.0.0.1:{port}/fixture.tar.gz"))
}
