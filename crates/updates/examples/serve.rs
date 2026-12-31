//! Serves a fake update over HTTP, slowly, as the releases would: that of
//! `just fake-update`, to watch its download and stop it.
//!
//! Usage: `serve <folder> <apk> <port> <rate> [--damaged]`. The APK can also be an
//! installer of Windows. `update.json` comes
//! from `folder`, with the size and the digest of `apk` as it is when asked
//! for, and any APK asked for is `apk`: rebuilding the app while this runs
//! serves the new build. The rate is in bytes per second, such as `500K` or
//! `2M`. `--damaged` changes the last byte of the APK, which the app must
//! refuse. A `Range` header is answered with the part asked for, as GitHub
//! does, for a stopped download to resume.

use std::error::Error;
use std::fs;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime};

use sha2::{Digest as _, Sha256};

/// How often a piece of the file is sent: the rate is reached each second.
const TICK: Duration = Duration::from_millis(100);
const TICKS_PER_SECOND: u64 = 10;
const MANIFEST: &str = "update.json";

/// What the command line asks for.
struct Options {
    folder: PathBuf,
    apk: PathBuf,
    port: u16,
    /// In bytes per second.
    rate: u64,
    damaged: bool,
}

/// The size and the digest of the APK, computed again only when it changes.
#[derive(Default)]
struct Described {
    /// When the APK described was written, and its size.
    of: Option<(SystemTime, u64)>,
    sha256: String,
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = options()?;
    let listener = TcpListener::bind(("127.0.0.1", options.port))?;
    println!(
        "serving {} on http://127.0.0.1:{} at {} bytes/s{}",
        options.apk.display(),
        options.port,
        options.rate,
        if options.damaged { ", damaged" } else { "" }
    );
    let options = &options;
    let described = &Mutex::new(Described::default());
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
                if let Err(e) = answer(stream, options, described) {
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
    let usage = "usage: serve <folder> <apk> <port> <rate> [--damaged]";
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().ok_or(usage)?);
    let apk = PathBuf::from(args.next().ok_or(usage)?);
    let port = args.next().ok_or(usage)?.parse()?;
    let rate = rate(&args.next().ok_or(usage)?).ok_or("cannot read the rate, such as 2M")?;
    let damaged = match args.next().as_deref() {
        None => false,
        Some("--damaged") => true,
        Some(_) => return Err(usage.into()),
    };
    Ok(Options {
        folder,
        apk,
        port,
        rate,
        damaged,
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

/// Sends the file of one request: the manifest at once, the APK at the rate
/// asked for.
fn answer(
    mut stream: TcpStream,
    options: &Options,
    described: &Mutex<Described>,
) -> io::Result<()> {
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
        manifest(options, described).map(|body| (body, None))
    } else if path.ends_with(".apk") || path.ends_with(".exe") {
        apk(options).map(|body| (body, Some(options.rate)))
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

/// `update.json`, whose assets all have the size and the digest of the APK as
/// it is now.
fn manifest(options: &Options, described: &Mutex<Described>) -> io::Result<Vec<u8>> {
    let metadata = fs::metadata(&options.apk)?;
    let of = (metadata.modified()?, metadata.len());
    let mut described = described
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if described.of != Some(of) {
        println!("hashing {}", options.apk.display());
        let digest = Sha256::digest(fs::read(&options.apk)?);
        described.sha256 = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        described.of = Some(of);
    }
    let text = fs::read(options.folder.join(MANIFEST))?;
    let mut manifest: serde_json::Value = serde_json::from_slice(&text)?;
    let assets = (manifest.get_mut("assets"))
        .and_then(|assets| assets.as_array_mut())
        .ok_or_else(|| io::Error::other("the manifest has no assets"))?;
    for asset in assets {
        asset["size"] = of.1.into();
        asset["sha256"] = described.sha256.clone().into();
    }
    Ok(serde_json::to_vec_pretty(&manifest)?)
}

/// The APK, with its last byte changed if it is to be damaged.
fn apk(options: &Options) -> io::Result<Vec<u8>> {
    let mut body = fs::read(&options.apk)?;
    if options.damaged
        && let Some(last) = body.last_mut()
    {
        *last ^= 1;
    }
    Ok(body)
}
