//! Serves the files of a folder over HTTP, slowly, as the releases would: the
//! fake update of `just fake-update`, to watch its download and stop it.
//!
//! Usage: `serve <folder> <port> <rate> [--damaged]`, the rate in bytes per
//! second, such as `500K` or `2M`. `--damaged` changes the last byte of each
//! APK, which the app must refuse.

use std::error::Error;
use std::fs;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

/// How often a piece of the file is sent: the rate is reached each second.
const TICK: Duration = Duration::from_millis(100);
const TICKS_PER_SECOND: u64 = 10;

/// What the command line asks for.
struct Options {
    folder: PathBuf,
    port: u16,
    /// In bytes per second.
    rate: u64,
    damaged: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = options()?;
    let listener = TcpListener::bind(("127.0.0.1", options.port))?;
    let rate = options.rate;
    println!(
        "serving {} on http://127.0.0.1:{} at {rate} bytes/s{}",
        options.folder.display(),
        options.port,
        if options.damaged { ", damaged" } else { "" }
    );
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
    let usage = "usage: serve <folder> <port> <rate> [--damaged]";
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().ok_or(usage)?);
    let port = args.next().ok_or(usage)?.parse()?;
    let rate = rate(&args.next().ok_or(usage)?).ok_or("cannot read the rate, such as 2M")?;
    let damaged = match args.next().as_deref() {
        None => false,
        Some("--damaged") => true,
        Some(_) => return Err(usage.into()),
    };
    Ok(Options {
        folder,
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

/// Sends the file of one request, at the rate asked for.
fn answer(mut stream: TcpStream, options: &Options) -> io::Result<()> {
    let mut reader = BufReader::new(&stream);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    // The headers, which say nothing that matters here.
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }
    let Some(body) = file(&request, &options.folder, options.damaged) else {
        println!("404 {}", request.trim_end());
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
    };
    println!("200 {}", request.trim_end());
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    let piece = (options.rate / TICKS_PER_SECOND).max(1) as usize;
    for chunk in body.chunks(piece) {
        stream.write_all(chunk)?;
        thread::sleep(TICK);
    }
    Ok(())
}

/// The file a request line such as `GET /update.json HTTP/1.1` asks for, if it
/// is right in `folder`.
fn file(request: &str, folder: &Path, damaged: bool) -> Option<Vec<u8>> {
    let mut words = request.split_whitespace();
    let ("GET", Some(path)) = (words.next()?, words.next()?.strip_prefix('/')) else {
        return None;
    };
    // Nothing outside the folder.
    if path.is_empty() || path.contains(['/', '\\']) || path.starts_with('.') {
        return None;
    }
    let mut body = fs::read(folder.join(path)).ok()?;
    if damaged
        && path.ends_with(".apk")
        && let Some(last) = body.last_mut()
    {
        *last ^= 1;
    }
    Some(body)
}
