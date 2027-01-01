//! What a program logs: on its error output, and in a file of the cache, where
//! it can still be read once an installed app, which has no terminal, closed.
//! A debug build, run from a terminal, writes no file.

use std::fs::{self, File};
use std::io::{self, Write};
use std::panic;
use std::path::{Path, PathBuf};

use env_logger::{Builder, Env, Logger, Target};
use log::{Log, Metadata, Record, error, warn};

use crate::launch::Program;
use crate::paths;
use crate::variant::{VARIANT, VERSION, Variant};

/// The most a file holds, in bytes. The one before it is kept too.
const MAX_SIZE: u64 = 1 << 20;

/// Starts to log what `RUST_LOG` asks for, or else `filter`. To be called once,
/// after the profile is known: each has its own files.
pub fn start(program: Program, filter: &str) {
    let builder = || Builder::from_env(Env::default().default_filter_or(filter));
    let console = builder().build();
    if VARIANT == Variant::Debug {
        set(console.filter(), Box::new(console));
        return;
    }
    let name = match program {
        Program::App => "visora.log",
        Program::Server => "visora-server.log",
    };
    match LogFile::open(&paths::cache().join("logs").join(name), MAX_SIZE) {
        Ok(mut file) => {
            // Tells each start apart, and which version it was.
            let _ = writeln!(file, "--- {VERSION}");
            let file = builder().target(Target::Pipe(Box::new(file))).build();
            set(console.filter(), Box::new(Both { console, file }));
        }
        Err(e) => {
            set(console.filter(), Box::new(console));
            warn!("cannot write the logs to a file: {e}");
        }
    }
    let default = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        error!("{info}");
        default(info);
    }));
}

fn set(level: log::LevelFilter, logger: Box<dyn Log>) {
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}

/// The error output, in color in a terminal, and the file.
struct Both {
    console: Logger,
    file: Logger,
}

impl Log for Both {
    fn enabled(&self, metadata: &Metadata) -> bool {
        self.console.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        self.console.log(record);
        self.file.log(record);
    }

    fn flush(&self) {
        self.console.flush();
        self.file.flush();
    }
}

/// A file that never grows over `max` bytes: once full, it takes the place of the
/// one before it, named `.old`, and another begins. Several processes may
/// write to it.
struct LogFile {
    path: PathBuf,
    file: File,
    size: u64,
    max: u64,
}

impl LogFile {
    fn open(path: &Path, max: u64) -> io::Result<Self> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let file = append(path)?;
        Ok(Self {
            size: file.metadata()?.len(),
            path: path.to_owned(),
            file,
            max,
        })
    }

    fn start_over(&mut self) -> io::Result<()> {
        // Another process may hold the old one: what this one holds is then lost.
        if fs::rename(&self.path, self.path.with_extension("old")).is_err() {
            File::create(&self.path)?;
        }
        self.file = append(&self.path)?;
        self.size = self.file.metadata()?.len();
        Ok(())
    }
}

fn append(path: &Path) -> io::Result<File> {
    File::options().create(true).append(true).open(path)
}

impl Write for LogFile {
    /// `bytes` is a whole line.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.size > 0 && self.size + bytes.len() as u64 > self.max {
            self.start_over()?;
        }
        let written = self.file.write(bytes)?;
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_lines_in_two_files_at_most() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("logs").join("app.log");
        let read = |path: &Path| fs::read_to_string(path).unwrap();
        for line in ["one\n", "two\n", "six\n", "ten\n", "end\n"] {
            // Opened again each time, as by another start of the app.
            LogFile::open(&path, 8)
                .unwrap()
                .write_all(line.as_bytes())
                .unwrap();
        }
        assert_eq!(read(&path), "end\n");
        assert_eq!(read(&path.with_extension("old")), "six\nten\n");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    }
}
