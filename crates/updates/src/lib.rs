//! Finds the new builds of the application in its GitHub releases, and
//! downloads them. Installing one is left to the application: each system has
//! its own way.
//!
//! Each release carries an `update.json` ([`Manifest`]) beside its files.
//! Every call blocks: run them on a thread of their own.

mod manifest;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use log::debug;
use sha2::{Digest as _, Sha256 as Hasher};
use ureq::Agent;
use ureq::tls::TlsConfig;

pub use manifest::{Arch, Asset, Build, Manifest, Notes, Platform, Sha256};

/// The name of the manifest among the files of a release.
const MANIFEST: &str = "update.json";
/// Long enough for a slow network, short enough not to wait forever: for the
/// connection, then for each read, a download taking as long as it needs.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Far more than any manifest.
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// The builds a user follows. Each is its own application, which only ever
/// updates to a newer build of the same channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// The releases, the latest of which GitHub names `latest`. Prereleases
    /// are never `latest`.
    Stable,
    /// The prerelease `nightly`, replaced by each new one.
    Nightly,
}

/// What is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Installed {
    pub build: Build,
    pub platform: Platform,
    pub arch: Arch,
}

/// A newer build, and the file of the release that this system installs.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub version: String,
    pub build: Build,
    pub notes: Vec<Notes>,
    pub asset: Asset,
}

/// What [`Client::check`] found.
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    UpToDate,
    Available(Update),
}

/// How much of a file was downloaded, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub received: u64,
    pub total: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot reach github: {0}")]
    Network(#[from] ureq::Error),
    /// The release has no manifest, such as one made before updates existed.
    #[error("cannot find the update information of the release")]
    NoManifest,
    #[error("cannot download the update: github answered {0}")]
    Refused(u16),
    #[error("cannot understand the update information: {0}")]
    Unexpected(#[from] serde_json::Error),
    /// The release is newer, but has nothing for this system or processor.
    #[error("cannot find an update for this device")]
    Unsupported,
    /// Its size or its digest is not the one the manifest gives.
    #[error("cannot use the update: the downloaded file is damaged")]
    Damaged,
    #[error("cannot write the update: {0}")]
    Io(#[from] io::Error),
    /// The caller stopped it.
    #[error("cannot finish the download: it was stopped")]
    Stopped,
}

impl Channel {
    /// Where its manifest is, among the releases of `repository`, such as
    /// `https://github.com/VisoraLab/Visora`. GitHub redirects these links to
    /// the file itself, without the limits of its API.
    pub fn manifest_url(self, repository: &str) -> String {
        match self {
            Self::Stable => format!("{repository}/releases/latest/download/{MANIFEST}"),
            Self::Nightly => format!("{repository}/releases/download/nightly/{MANIFEST}"),
        }
    }
}

impl Manifest {
    /// Whether it is newer than `installed`, and its file for it.
    pub fn compare(self, installed: &Installed) -> Result<Check, Error> {
        if self.build <= installed.build {
            return Ok(Check::UpToDate);
        }
        let asset = (self.assets.into_iter())
            .find(|asset| asset.platform == installed.platform && asset.arch == installed.arch)
            .ok_or(Error::Unsupported)?;
        Ok(Check::Available(Update {
            version: self.version,
            build: self.build,
            notes: self.notes,
            asset,
        }))
    }
}

/// Talks to the releases of one repository.
pub struct Client {
    agent: Agent,
    manifest_url: String,
}

impl Client {
    /// `application` names it and its version, such as `Visora/26.12.1`, for
    /// GitHub.
    pub fn new(repository: &str, channel: Channel, application: &str) -> Self {
        Self::with_manifest(channel.manifest_url(repository), application)
    }

    /// Reads the manifest from `manifest_url` instead of a release, such as that
    /// of a server on the machine of the developer, to try a fake update.
    pub fn with_manifest(manifest_url: String, application: &str) -> Self {
        // `ring`, as for OpenSubtitles: it builds anywhere without CMake.
        #[allow(deprecated)]
        let crypto = Arc::new(rustls::crypto::ring::default_provider());
        let tls = (TlsConfig::builder())
            .unversioned_rustls_crypto_provider(crypto)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .timeout_connect(Some(TIMEOUT))
            .timeout_per_read(Some(TIMEOUT))
            .user_agent(application)
            .build();
        Self {
            agent: config.new_agent(),
            manifest_url,
        }
    }

    /// The manifest of the latest build of the channel. Blocks.
    pub fn manifest(&self) -> Result<Manifest, Error> {
        debug!("reading {}", self.manifest_url);
        let mut response = self.agent.get(&self.manifest_url).call()?;
        match response.status().as_u16() {
            200 => {}
            404 => return Err(Error::NoManifest),
            status => return Err(Error::Refused(status)),
        }
        let body = (response.body_mut().with_config())
            .limit(MAX_MANIFEST_BYTES)
            .read_to_vec()?;
        Ok(serde_json::from_slice(&body)?)
    }

    /// Whether the channel has a newer build than `installed`. Blocks.
    pub fn check(&self, installed: &Installed) -> Result<Check, Error> {
        self.manifest()?.compare(installed)
    }

    /// Downloads the file of `update` to `to`, which only exists once the file
    /// is whole and is the one the manifest describes. What an earlier download
    /// left, stopped or cut, is kept beside it and resumed. `progress` is called
    /// as it comes, and stops it with [`ControlFlow::Break`]. Blocks.
    pub fn download(
        &self,
        update: &Update,
        to: &Path,
        mut progress: impl FnMut(Progress) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        let asset = &update.asset;
        let partial = to.with_extension("part");
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)?;
        }
        let written = (|| {
            let mut hasher = Hasher::new();
            let mut received = resume(&partial, asset.size, &mut hasher)?;
            if received < asset.size {
                debug!("downloading {} from byte {received}", asset.url);
                // Decompressing would turn a range of the file into nonsense.
                let mut request = self
                    .agent
                    .get(&asset.url)
                    .header("Accept-Encoding", "identity");
                if received > 0 {
                    request = request.header("Range", format!("bytes={received}-"));
                }
                let mut response = request.call()?;
                let mut file = match response.status().as_u16() {
                    206 if received > 0 => {
                        let range = (response.headers().get("Content-Range"))
                            .and_then(|range| range.to_str().ok());
                        let from = format!("bytes {received}-");
                        if !range.is_some_and(|range| range.starts_with(&from)) {
                            return Err(Error::Damaged);
                        }
                        OpenOptions::new().append(true).open(&partial)?
                    }
                    // The whole file: the server cannot send a part of it.
                    200 => {
                        hasher = Hasher::new();
                        received = 0;
                        File::create(&partial)?
                    }
                    status => return Err(Error::Refused(status)),
                };
                let mut reader = (response.body_mut().with_config())
                    // A little more, to find out that it is too long.
                    .limit(asset.size - received + 1)
                    .reader();
                let mut buffer = vec![0; 64 * 1024];
                loop {
                    let read = reader.read(&mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    received += read as u64;
                    if received > asset.size {
                        return Err(Error::Damaged);
                    }
                    hasher.update(&buffer[..read]);
                    file.write_all(&buffer[..read])?;
                    let total = asset.size;
                    if progress(Progress { received, total }).is_break() {
                        return Err(Error::Stopped);
                    }
                }
                file.sync_all()?;
            }
            if received != asset.size || hasher.finalize().as_slice() != asset.sha256.0 {
                return Err(Error::Damaged);
            }
            Ok(())
        })();
        match written {
            Ok(()) => Ok(fs::rename(&partial, to)?),
            // Resumed, it would be as damaged.
            Err(Error::Damaged) => {
                let _ = fs::remove_file(&partial);
                Err(Error::Damaged)
            }
            // Kept, to resume from there.
            Err(e) => Err(e),
        }
    }
}

/// How many bytes of a file of `size` are already in `partial`, which are
/// given to `hasher`. A file longer than `size` is not the one asked for, and
/// is removed.
fn resume(partial: &Path, size: u64, hasher: &mut Hasher) -> Result<u64, Error> {
    let mut file = match File::open(partial) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e.into()),
    };
    if file.metadata()?.len() > size {
        drop(file);
        fs::remove_file(partial)?;
        return Ok(0);
    }
    let mut buffer = vec![0; 64 * 1024];
    let mut kept = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(kept);
        }
        kept += read as u64;
        hasher.update(&buffer[..read]);
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    use super::*;

    /// Answers each request once with `body`, on a port of its own: no network
    /// is used. Returns its address.
    fn serve(bodies: Vec<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for (body, stream) in bodies.into_iter().zip(listener.incoming()) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        address
    }

    /// Whether [`serve_file`] sends the part of the file asked for.
    #[derive(Clone, Copy)]
    enum Ranges {
        Sent,
        Ignored,
    }

    /// Answers `requests` requests with `body`, or the part of it asked for by
    /// a `Range` header if `ranges` says so. Returns its address, and the first
    /// byte asked for by each request.
    fn serve_file(
        body: Vec<u8>,
        ranges: Ranges,
        requests: usize,
    ) -> (String, mpsc::Receiver<Option<u64>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (sender, asked) = mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().take(requests) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                let mut from = None;
                while reader.read_line(&mut line).unwrap() > 2 {
                    let header = line.to_ascii_lowercase();
                    if let Some(range) = header.trim().strip_prefix("range: bytes=") {
                        from = range.trim_end_matches('-').parse::<u64>().ok();
                    }
                    line.clear();
                }
                let _ = sender.send(from);
                let head = match (ranges, from) {
                    (Ranges::Sent, Some(from)) => format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\n",
                        body.len() - 1,
                        body.len()
                    ),
                    (Ranges::Sent, None) | (Ranges::Ignored, _) => "HTTP/1.1 200 OK\r\n".into(),
                };
                let sent = match (ranges, from) {
                    (Ranges::Sent, Some(from)) => &body[from as usize..],
                    (Ranges::Sent, None) | (Ranges::Ignored, _) => &body[..],
                };
                let head = format!(
                    "{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    sent.len()
                );
                // The client may have stopped reading.
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(sent);
            }
        });
        (address, asked)
    }

    fn installed(build: u64) -> Installed {
        Installed {
            build: Build(build),
            platform: Platform::Android,
            arch: Arch::Aarch64,
        }
    }

    fn manifest(build: u64, assets: &[(Platform, Arch)]) -> Manifest {
        Manifest {
            version: "26.12.2".into(),
            build: Build(build),
            notes: Vec::new(),
            assets: (assets.iter())
                .map(|&(platform, arch)| Asset {
                    platform,
                    arch,
                    url: format!("{platform:?}-{arch:?}"),
                    size: 0,
                    sha256: Sha256([0; 32]),
                })
                .collect(),
        }
    }

    fn update(url: String, bytes: &[u8]) -> Update {
        Update {
            version: "26.12.2".into(),
            build: Build(261202),
            notes: Vec::new(),
            asset: Asset {
                platform: Platform::Android,
                arch: Arch::Aarch64,
                url,
                size: bytes.len() as u64,
                sha256: Sha256(Hasher::digest(bytes).into()),
            },
        }
    }

    #[test]
    fn only_a_greater_build_is_an_update() {
        let assets = [(Platform::Android, Arch::Aarch64)];
        let same = manifest(261201, &assets).compare(&installed(261201));
        assert_eq!(same.unwrap(), Check::UpToDate);
        let older = manifest(261200, &assets).compare(&installed(261201));
        assert_eq!(older.unwrap(), Check::UpToDate);
        let newer = manifest(261202, &assets).compare(&installed(261201));
        assert!(matches!(newer.unwrap(), Check::Available(_)));
    }

    #[test]
    fn the_file_is_that_of_the_system_and_the_processor() {
        let assets = [
            (Platform::Windows, Arch::Aarch64),
            (Platform::Android, Arch::Arm),
            (Platform::Android, Arch::Aarch64),
        ];
        let Check::Available(update) = manifest(2, &assets).compare(&installed(1)).unwrap() else {
            panic!("no update");
        };
        assert_eq!(update.asset.url, "Android-Aarch64");
        let others = [(Platform::Android, Arch::X86_64)];
        let found = manifest(2, &others).compare(&installed(1));
        assert!(matches!(found, Err(Error::Unsupported)));
    }

    #[test]
    fn the_manifest_is_read_from_the_release() {
        let json = br#"{"version": "26.12.2", "build": 261202,
            "notes": [{"section": "Added", "items": ["install updates"]}],
            "assets": []}"#;
        let client = Client::with_manifest(serve(vec![json.to_vec()]), "test");
        let manifest = client.manifest().unwrap();
        assert_eq!(manifest.build, Build(261202));
        assert_eq!(manifest.notes[0].items, ["install updates"]);
    }

    #[test]
    fn a_download_is_kept_only_if_it_is_the_one_described() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("visora.apk");
        let bytes = b"the new build".to_vec();

        let client = Client::with_manifest(String::new(), "test");
        let mut damaged = update(serve(vec![b"the new bui1d".to_vec()]), &bytes);
        let found = client.download(&damaged, &to, |_| ControlFlow::Continue(()));
        assert!(matches!(found, Err(Error::Damaged)));
        assert!(!to.exists() && !to.with_extension("part").exists());

        damaged.asset.size -= 1;
        damaged.asset.url = serve(vec![bytes.clone()]);
        let found = client.download(&damaged, &to, |_| ControlFlow::Continue(()));
        assert!(
            matches!(found, Err(Error::Damaged)),
            "longer than described"
        );
        assert!(!to.exists());

        let whole = update(serve(vec![bytes.clone()]), &bytes);
        let mut last = None;
        let found = client.download(&whole, &to, |progress| {
            last = Some(progress);
            ControlFlow::Continue(())
        });
        found.unwrap();
        assert_eq!(fs::read(&to).unwrap(), bytes);
        assert_eq!(last.map(|progress| progress.received), Some(13));
    }

    #[test]
    fn a_stopped_download_resumes_from_what_it_kept() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("visora.apk");
        let partial = to.with_extension("part");
        // Several reads long, to stop before the end.
        let bytes: Vec<u8> = (0..256 * 1024).map(|i| (i % 251) as u8).collect();
        let client = Client::with_manifest(String::new(), "test");

        let (address, _) = serve_file(bytes.clone(), Ranges::Sent, 1);
        let stopped = client.download(&update(address, &bytes), &to, |_| ControlFlow::Break(()));
        assert!(matches!(stopped, Err(Error::Stopped)));
        let kept = fs::metadata(&partial).unwrap().len();
        assert!(0 < kept && kept < bytes.len() as u64);

        let (address, asked) = serve_file(bytes.clone(), Ranges::Sent, 1);
        let mut first = None;
        let found = client.download(&update(address, &bytes), &to, |progress| {
            first.get_or_insert(progress.received);
            ControlFlow::Continue(())
        });
        found.unwrap();
        assert_eq!(asked.recv().unwrap(), Some(kept));
        assert!(first.unwrap() > kept, "counted from what was kept");
        assert_eq!(fs::read(&to).unwrap(), bytes);
        assert!(!partial.exists());
    }

    #[test]
    fn a_server_that_cannot_send_a_part_sends_the_whole_file() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("visora.apk");
        let bytes = b"the new build".to_vec();
        // Not even the start of the file: only the digest finds that out.
        fs::write(to.with_extension("part"), b"other").unwrap();
        let client = Client::with_manifest(String::new(), "test");

        let (address, asked) = serve_file(bytes.clone(), Ranges::Ignored, 1);
        let found = client.download(&update(address, &bytes), &to, |_| ControlFlow::Continue(()));
        found.unwrap();
        assert_eq!(asked.recv().unwrap(), Some(5));
        assert_eq!(fs::read(&to).unwrap(), bytes);
    }
}
