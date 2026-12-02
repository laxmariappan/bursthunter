//! The fingerprints of a photo: what it looks like, roughly ([`PerceptualHash`]) and cell by cell
//! ([`Signature`]), and which bytes it holds ([`ContentHash`]). All are written and serialised as lower-case hex
//! and parse back from it.

use std::fmt;
use std::io::{self, Read, Write};
use std::str::FromStr;

use image::GrayImage;
use image::imageops::{self, FilterType};
use image_hasher::{HashAlg, HasherConfig};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Why text is not a hash.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{text:?} is not a hash of {digits} hex digits")]
pub struct ParseHashError {
    text: String,
    digits: usize,
}

/// 64-bit gradient hash (dHash, 8x8) of how a photo looks (PRD F4). Similar pictures differ in few bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PerceptualHash(u64);

impl PerceptualHash {
    /// Number of differing bits, 0 to 64.
    pub fn distance(self, other: Self) -> u32 {
        (self.0 ^ other.0).count_ones()
    }

    /// Number of set bits.
    pub(crate) fn ones(self) -> u32 {
        self.0.count_ones()
    }

    pub(crate) fn of(image: &GrayImage) -> Self {
        let hash = HasherConfig::with_bytes_type::<[u8; 8]>()
            .hash_alg(HashAlg::Gradient)
            .hash_size(8, 8)
            .to_hasher()
            .hash_image(image);
        let mut bytes = [0; 8];
        bytes.copy_from_slice(hash.as_bytes());
        Self(u64::from_be_bytes(bytes))
    }
}

/// SHA-256 of a file's bytes: equal for exact copies, and the key of cached thumbnails (PRD F11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    pub(crate) fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// Hashes everything `reader` yields, passing it on to `sink`.
    pub(crate) fn copying(reader: &mut impl Read, sink: &mut impl Write) -> io::Result<Self> {
        let mut digest = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = match reader.read(&mut buffer) {
                Ok(0) => return Ok(Self(digest.finalize().into())),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            digest.update(&buffer[..read]);
            sink.write_all(&buffer[..read])?;
        }
    }
}

/// Cells along each side of a [`Signature`].
const SIDE: u32 = 32;
const CELLS: usize = (SIDE * SIDE) as usize;
/// Most a cell may differ between two copies of a picture, in gray levels out of 255. Shrinking and
/// recompressing move cells by a few levels; something that moved in the picture moves them by far more.
const CELL_TOLERANCE: u8 = 12;
/// Most the cells of two copies may differ on average.
const MEAN_TOLERANCE: u32 = 3;

/// The gray levels of a picture shrunk to 32 by 32 cells: the closer second look that tells a copy of a
/// photo from another photo of the same place, which a [`PerceptualHash`] cannot.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Signature([u8; CELLS]);

impl Signature {
    /// Whether the two could be copies of one picture: no cell, and not the average, differs by much.
    pub fn matches(&self, other: &Self) -> bool {
        let mut total = 0;
        self.0.iter().zip(&other.0).all(|(a, b)| {
            let difference = a.abs_diff(*b);
            total += u32::from(difference);
            difference <= CELL_TOLERANCE
        }) && total <= MEAN_TOLERANCE * SIDE * SIDE
    }

    pub(crate) fn of(image: &GrayImage) -> Self {
        let small = imageops::resize(image, SIDE, SIDE, FilterType::Triangle);
        let mut cells = [0; CELLS];
        cells.copy_from_slice(small.as_raw());
        Self(cells)
    }
}

fn parse_hex<const N: usize>(text: &str) -> Result<[u8; N], ParseHashError> {
    let error = || ParseHashError {
        text: text.to_owned(),
        digits: 2 * N,
    };
    let digits = text.as_bytes();
    if digits.len() != 2 * N {
        return Err(error());
    }
    let value = |digit: u8| char::from(digit).to_digit(16).ok_or_else(error);
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        // Two hex digits are at most 255.
        *byte = (value(pair[0])? * 16 + value(pair[1])?) as u8;
    }
    Ok(bytes)
}

impl fmt::Display for PerceptualHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl FromStr for PerceptualHash {
    type Err = ParseHashError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_hex(text).map(|bytes| Self(u64::from_be_bytes(bytes)))
    }
}

impl FromStr for ContentHash {
    type Err = ParseHashError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_hex(text).map(Self)
    }
}

impl TryFrom<String> for PerceptualHash {
    type Error = ParseHashError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl TryFrom<String> for ContentHash {
    type Error = ParseHashError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<PerceptualHash> for String {
    fn from(hash: PerceptualHash) -> Self {
        hash.to_string()
    }
}

impl From<ContentHash> for String {
    fn from(hash: ContentHash) -> Self {
        hash.to_string()
    }
}

impl fmt::Display for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // All 2048 digits would drown whatever is being printed.
        let digest = ContentHash::of(&self.0).to_string();
        write!(f, "Signature({}..)", &digest[..8])
    }
}

impl FromStr for Signature {
    type Err = ParseHashError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_hex(text).map(Self)
    }
}

impl TryFrom<String> for Signature {
    type Error = ParseHashError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Signature> for String {
    fn from(signature: Signature) -> Self {
        signature.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(level: u8) -> Signature {
        Signature([level; CELLS])
    }

    #[test]
    fn signatures_match_within_both_tolerances() {
        assert!(flat(100).matches(&flat(103)));
        assert!(!flat(100).matches(&flat(104)));
        // One cell may differ by more than the average may.
        let mut one = flat(100);
        one.0[500] = 112;
        assert!(flat(100).matches(&one) && one.matches(&flat(100)));
        one.0[500] = 113;
        assert!(!flat(100).matches(&one) && !one.matches(&flat(100)));
    }

    #[test]
    fn a_signature_survives_being_written_as_text() {
        let mut signature = flat(7);
        signature.0[0] = 255;
        let text = signature.to_string();
        assert_eq!(text.len(), 2048);
        assert_eq!(text.parse::<Signature>(), Ok(signature));
        assert!("07".parse::<Signature>().is_err());
    }
}
