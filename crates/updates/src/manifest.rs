//! `update.json`, which each release carries beside its files: what it is,
//! what changed, and which file each system installs.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

/// Orders the builds of a channel: the greater, the newer. The `versionCode`
/// of Android: `AAMMNN` for a release, the minutes of its commit for a nightly.
/// Builds of different channels are never compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Build(pub u64);

/// What a release says of itself.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Manifest {
    /// As the user reads it: `26.12.2`, or `26.12.1-1a2b3c4-nightly`.
    pub version: String,
    pub build: Build,
    /// What changed, in the order of the changelog.
    #[serde(default)]
    pub notes: Vec<Notes>,
    pub assets: Vec<Asset>,
}

/// A section of the changelog, such as `Added`, with one line per change.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Notes {
    pub section: String,
    pub items: Vec<String>,
}

/// A file of the release, which one system installs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub platform: Platform,
    pub arch: Arch,
    pub url: String,
    /// In bytes.
    pub size: u64,
    pub sha256: Sha256,
}

/// The system a file is for. One that this build does not know is
/// [`Platform::Other`], so that a newer release can add systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Android,
    Windows,
    #[serde(other)]
    Other,
}

/// The processor a file is for, named as Rust names it (`target_arch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Arch {
    #[serde(rename = "aarch64")]
    Aarch64,
    /// 32-bit ARM.
    #[serde(rename = "arm")]
    Arm,
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(other)]
    Other,
}

/// The digest of a file, written in hexadecimal in the manifest.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Sha256(pub [u8; 32]);

impl Platform {
    /// The one this was built for, `None` for those that do not update themselves.
    pub const CURRENT: Option<Self> = if cfg!(target_os = "android") {
        Some(Self::Android)
    } else if cfg!(target_os = "windows") {
        Some(Self::Windows)
    } else {
        None
    };
}

impl Arch {
    pub const CURRENT: Self = if cfg!(target_arch = "aarch64") {
        Self::Aarch64
    } else if cfg!(target_arch = "arm") {
        Self::Arm
    } else if cfg!(target_arch = "x86_64") {
        Self::X86_64
    } else {
        Self::Other
    };
}

impl Sha256 {
    fn parse(hex: &str) -> Option<Self> {
        let (pairs, []) = hex.as_bytes().as_chunks::<2>() else {
            return None;
        };
        if pairs.len() != 32 {
            return None;
        }
        let digit = |byte: u8| char::from(byte).to_digit(16);
        let mut digest = [0; 32];
        for (byte, &[high, low]) in digest.iter_mut().zip(pairs) {
            *byte = (digit(high)? * 16 + digit(low)?) as u8;
        }
        Some(Self(digest))
    }
}

impl fmt::Debug for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl<'de> Deserialize<'de> for Sha256 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let hex = String::deserialize(deserializer)?;
        Self::parse(&hex).ok_or_else(|| serde::de::Error::custom("not a sha-256 in hexadecimal"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_systems_and_fields_are_kept_apart() {
        // A later release may add a system, a processor or a field: an older
        // build must still read it.
        let json = r#"{
            "version": "27.01",
            "build": 270100,
            "released": "2027-01-05",
            "assets": [
                {"platform": "macos", "arch": "aarch64", "url": "u", "size": 1, "sha256": "00000000000000000000000000000000000000000000000000000000000000ff"},
                {"platform": "android", "arch": "riscv64", "url": "u", "size": 1, "sha256": "00000000000000000000000000000000000000000000000000000000000000ff"}
            ]
        }"#;
        let manifest: Manifest = serde_json::from_str(json).unwrap();
        assert!(manifest.notes.is_empty());
        assert_eq!(manifest.assets[0].platform, Platform::Other);
        assert_eq!(manifest.assets[1].arch, Arch::Other);
        assert_eq!(manifest.assets[1].sha256.0[31], 0xff);
    }

    #[test]
    fn a_digest_is_64_hexadecimal_digits() {
        assert!(Sha256::parse(&"a".repeat(64)).is_some());
        assert!(Sha256::parse(&"a".repeat(63)).is_none());
        assert!(Sha256::parse(&"g".repeat(64)).is_none());
        assert!(Sha256::parse(&format!("+f{}", "a".repeat(62))).is_none());
        assert!(Sha256::parse(&format!("{}é", "a".repeat(62))).is_none());
    }
}
