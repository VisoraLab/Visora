//! Serves a fake update over HTTP, slowly, as the releases would: that of
//! `just fake-update`, to watch its download and stop it.
//!
//! Usage: `serve <folder> <apk> <installer> <port> <rate> [--damaged] [--short-notes]`.
//! `update.json` comes from `folder`, with the size and the digest of the APK, or of
//! the installer of Windows, as they are when asked for: rebuilding the app while
//! this runs serves the new build. One that was not built is replaced by a file that
//! downloads but cannot be installed. The rate is in bytes per second, such as
//! `500K` or `2M`. `--damaged` changes the last byte of the files, which the app must
//! refuse. `--short-notes` keeps only the first lines of the notes, for a popup with
//! nothing to scroll. A `Range` header is answered with the part asked for, as GitHub
//! does, for a stopped download to resume.

use std::error::Error;
use std::fs;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime};

use sha2::{Digest as _, Sha256};

/// How often a piece of the file is sent: the rate is reached each second.
const TICK: Duration = Duration::from_millis(100);
const TICKS_PER_SECOND: u64 = 10;
const MANIFEST: &str = "update.json";

/// How many lines of the notes `--short-notes` keeps, in all sections together.
const SHORT_NOTES: usize = 5;

/// What is served in place of a file that was not built, long enough to watch.
const STAND_IN: &[u8] = &[0; 16 * 1024 * 1024];

/// What the command line asks for.
struct Options {
    folder: PathBuf,
    apk: Served,
    installer: Served,
    port: u16,
    /// In bytes per second.
    rate: u64,
    damaged: bool,
    short_notes: bool,
}

/// A file to install, which may be built again, or for the first time, meanwhile.
struct Served {
    path: PathBuf,
    described: Mutex<Option<Described>>,
}

/// The size and the digest of a file, computed again only when it changes.
#[derive(Clone)]
struct Described {
    /// When the file described was written, if it was built, and its size.
    of: Option<(SystemTime, u64)>,
    size: usize,
    sha256: String,
}

impl Served {
    fn new(path: String) -> Self {
        Self {
            path: path.into(),
            described: Mutex::new(None),
        }
    }

    fn read(&self) -> io::Result<Vec<u8>> {
        match fs::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(STAND_IN.to_vec()),
            read => read,
        }
    }

    fn describe(&self) -> io::Result<Described> {
        let of = match fs::metadata(&self.path) {
            Ok(metadata) => Some((metadata.modified()?, metadata.len())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let mut described = (self.described.lock()).unwrap_or_else(|e| e.into_inner());
        if let Some(described) = described.as_ref().filter(|described| described.of == of) {
            return Ok(described.clone());
        }
        println!("hashing {}", self.path.display());
        let body = self.read()?;
        let digest = Sha256::digest(&body);
        let new = Described {
            of,
            size: body.len(),
            sha256: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
        };
        Ok(described.insert(new).clone())
    }
}

impl Options {
    /// The file that `path` of a request, or the link of an asset, is for.
    fn served(&self, path: &str) -> Option<&Served> {
        match Path::new(path).extension()?.to_str()? {
            "apk" => Some(&self.apk),
            "exe" => Some(&self.installer),
            _ => None,
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = options()?;
    let listener = TcpListener::bind(("127.0.0.1", options.port))?;
    println!(
        "serving on http://127.0.0.1:{} at {} bytes/s{}",
        options.port,
        options.rate,
        if options.damaged { ", damaged" } else { "" }
    );
    for served in [&options.apk, &options.installer] {
        let path = served.path.display();
        match served.path.exists() {
            true => println!("  {path}"),
            false => println!("  {path}: not built, its update cannot be installed"),
        }
    }
    let options = &options;
    thread::scope(|scope| {
        for stream in listener.incoming() {
            let stream = match stream {
                Ok(stream) => stream,
                Err(e) => {
                    eprintln!("cannot accept a connection: {e}");
                    continue;
                }
            };
            scope.spawn(move || {
                if let Err(e) = answer(stream, options) {
                    // The app stopping a download closes the connection.
                    eprintln!("cannot answer: {e}");
                }
            });
        }
    });
    Ok(())
}

/// Reads the command line.
fn options() -> Result<Options, Box<dyn Error>> {
    let usage = "usage: serve <folder> <apk> <installer> <port> <rate> [--damaged] [--short-notes]";
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().ok_or(usage)?);
    let apk = Served::new(args.next().ok_or(usage)?);
    let installer = Served::new(args.next().ok_or(usage)?);
    let port = args.next().ok_or(usage)?.parse()?;
    let rate = rate(&args.next().ok_or(usage)?).ok_or("cannot read the rate, such as 2M")?;
    let (mut damaged, mut short_notes) = (false, false);
    for option in args {
        match option.as_str() {
            "--damaged" => damaged = true,
            "--short-notes" => short_notes = true,
            _ => return Err(usage.into()),
        }
    }
    Ok(Options {
        folder,
        apk,
        installer,
        port,
        rate,
        damaged,
        short_notes,
    })
}

/// `500`, `500K` or `2M`, in bytes, never 0.
fn rate(text: &str) -> Option<u64> {
    let (number, unit) = match text.strip_suffix(['K', 'k']) {
        Some(number) => (number, 1024),
        None => match text.strip_suffix(['M', 'm']) {
            Some(number) => (number, 1024 * 1024),
            None => (text, 1),
        },
    };
    let rate = number.parse::<u64>().ok()?.checked_mul(unit)?;
    (rate > 0).then_some(rate)
}

/// Sends the file of one request: the manifest at once, the others at the rate
/// asked for.
fn answer(mut stream: TcpStream, options: &Options) -> io::Result<()> {
    let mut reader = BufReader::new(&stream);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    // Of the headers, only the first byte asked for matters.
    let mut line = String::new();
    let mut from = None;
    while reader.read_line(&mut line)? > 2 {
        let header = line.to_ascii_lowercase();
        if let Some(range) = header.trim().strip_prefix("range: bytes=") {
            from = range.trim_end_matches('-').parse::<usize>().ok();
        }
        line.clear();
    }
    let mut words = request.split_whitespace();
    let path = match (words.next(), words.next()) {
        (Some("GET"), Some(path)) => path.trim_start_matches('/'),
        _ => "",
    };
    let body = if path == MANIFEST {
        manifest(options).map(|body| (body, None))
    } else if let Some(served) = options.served(path) {
        body(served, options.damaged).map(|body| (body, Some(options.rate)))
    } else {
        Err(io::ErrorKind::NotFound.into())
    };
    let (body, rate) = match body {
        Ok(body) => body,
        Err(e) => {
            println!("404 {}: {e}", request.trim_end());
            return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        }
    };
    let (status, sent) = match from {
        Some(from) if rate.is_some() && from < body.len() => (
            format!(
                "206 Partial Content\r\nContent-Range: bytes {from}-{}/{}",
                body.len() - 1,
                body.len()
            ),
            &body[from..],
        ),
        Some(_) | None => ("200 OK".to_owned(), &body[..]),
    };
    println!("{} {}", &status[..3], request.trim_end());
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        sent.len()
    );
    stream.write_all(head.as_bytes())?;
    let Some(rate) = rate else {
        return stream.write_all(sent);
    };
    let piece = (rate / TICKS_PER_SECOND).max(1) as usize;
    for chunk in sent.chunks(piece) {
        stream.write_all(chunk)?;
        thread::sleep(TICK);
    }
    Ok(())
}

/// `update.json`, whose assets have the size and the digest of their file as it is
/// now.
fn manifest(options: &Options) -> io::Result<Vec<u8>> {
    let text = fs::read(options.folder.join(MANIFEST))?;
    let mut manifest: serde_json::Value = serde_json::from_slice(&text)?;
    let assets = (manifest.get_mut("assets"))
        .and_then(|assets| assets.as_array_mut())
        .ok_or_else(|| io::Error::other("the manifest has no assets"))?;
    for asset in assets {
        let served = (asset["url"].as_str())
            .and_then(|url| options.served(url))
            .ok_or_else(|| io::Error::other("an asset is neither an APK nor an installer"))?;
        let described = served.describe()?;
        asset["size"] = described.size.into();
        asset["sha256"] = described.sha256.into();
    }
    if options.short_notes {
        shorten(&mut manifest["notes"]);
    }
    Ok(serde_json::to_vec_pretty(&manifest)?)
}

/// Keeps the first [`SHORT_NOTES`] lines, and the sections that still have some.
fn shorten(notes: &mut serde_json::Value) {
    let Some(sections) = notes.as_array_mut() else {
        return;
    };
    let mut left = SHORT_NOTES;
    sections.retain_mut(|section| {
        let Some(items) = section["items"].as_array_mut() else {
            return false;
        };
        items.truncate(left);
        left -= items.len();
        !items.is_empty()
    });
}

/// The file to install, with its last byte changed if it is to be damaged.
fn body(served: &Served, damaged: bool) -> io::Result<Vec<u8>> {
    let mut body = served.read()?;
    if damaged && let Some(last) = body.last_mut() {
        *last ^= 1;
    }
    Ok(body)
}
