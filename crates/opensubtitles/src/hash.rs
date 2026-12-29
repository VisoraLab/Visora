//! The hash by which OpenSubtitles knows a video file.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// How much of the start and of the end of the file is read.
const CHUNK: u64 = 64 * 1024;

/// What OpenSubtitles calls the `moviehash`: the size of the file plus the
/// sum of its first and last 64 KiB, read as 64-bit little-endian numbers.
/// Subtitles found by it were made for this very file, so they are in sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MovieHash(u64);

impl MovieHash {
    /// Reads 128 KiB of the file, whatever its size. Blocks.
    ///
    /// `None` for a file smaller than 64 KiB, which OpenSubtitles does not hash.
    pub fn of(path: &Path) -> io::Result<Option<Self>> {
        Self::read(File::open(path)?)
    }

    /// The same, of a file read some other way, such as from another device.
    pub fn read(mut file: impl Read + Seek) -> io::Result<Option<Self>> {
        let size = file.seek(SeekFrom::End(0))?;
        if size < CHUNK {
            return Ok(None);
        }
        let mut sum = size;
        for start in [0, size - CHUNK] {
            file.seek(SeekFrom::Start(start))?;
            let mut chunk = vec![0; CHUNK as usize];
            file.read_exact(&mut chunk)?;
            for word in chunk.as_chunks::<8>().0 {
                sum = sum.wrapping_add(u64::from_le_bytes(*word));
            }
        }
        Ok(Some(Self(sum)))
    }

    #[cfg(test)]
    pub(crate) const fn test(value: u64) -> Self {
        Self(value)
    }
}

/// As the API takes it: 16 hexadecimal digits.
impl fmt::Display for MovieHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash_of(bytes: &[u8]) -> Option<String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("video.mkv");
        std::fs::write(&path, bytes).unwrap();
        MovieHash::of(&path).unwrap().map(|hash| hash.to_string())
    }

    #[test]
    fn size_and_both_ends_little_endian() {
        // Zeros only: the size alone.
        let mut bytes = vec![0; 3 * CHUNK as usize];
        assert_eq!(hash_of(&bytes).as_deref(), Some("0000000000030000"));
        // Little-endian, at the start and at the end, but not in the middle.
        bytes[0] = 1;
        bytes[CHUNK as usize] = 0xff;
        *bytes.last_mut().unwrap() = 0x10;
        assert_eq!(hash_of(&bytes).as_deref(), Some("1000000000030001"));
    }

    #[test]
    fn the_sum_wraps_and_small_files_overlap() {
        // Exactly one chunk: it is read twice, as both ends.
        let mut bytes = vec![0; CHUNK as usize];
        bytes[..8].copy_from_slice(&u64::MAX.to_le_bytes());
        // size + 2 × (2⁶⁴ − 1) wraps to size − 2.
        assert_eq!(hash_of(&bytes).as_deref(), Some("000000000000fffe"));
        assert_eq!(hash_of(&bytes[1..]), None, "too small");
    }
}
