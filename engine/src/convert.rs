//! Turns HEIC photos into JPEG so that they can be decoded (PRD S1). Without a converter they are
//! unsupported: [`AnalyzeError::Unsupported`](crate::analyze::AnalyzeError::Unsupported).
//!
//! To enable it, give the thumbnail cache a converter:
//! [`ThumbCache::with_converter`](crate::thumbs::ThumbCache::with_converter).

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where macOS keeps `sips`. Not looked up in `PATH`.
const SIPS: &str = "/usr/bin/sips";

/// Writes a JPEG copy of a photo.
pub trait Converter: fmt::Debug + Send + Sync {
    /// Reads `input`, which must not be modified, and writes a JPEG to `output`, which does not exist yet.
    /// The caller checks the output, so a partial one may be left behind.
    fn convert_to_jpeg(&self, input: &Path, output: &Path) -> io::Result<()>;
}

/// The image tool that comes with macOS.
#[derive(Debug, Clone)]
pub struct Sips {
    program: PathBuf,
}

impl Sips {
    /// `None` where `sips` is not installed.
    pub fn find() -> Option<Self> {
        let program = PathBuf::from(SIPS);
        program.is_file().then_some(Self { program })
    }
}

impl Converter for Sips {
    fn convert_to_jpeg(&self, input: &Path, output: &Path) -> io::Result<()> {
        // Absolute paths cannot be mistaken for options.
        let result = Command::new(&self.program)
            .args(["-s", "format", "jpeg"])
            .arg(std::path::absolute(input)?)
            .arg("--out")
            .arg(std::path::absolute(output)?)
            .stdin(Stdio::null())
            .output()?;
        if result.status.success() {
            return Ok(());
        }
        let message = String::from_utf8_lossy(&result.stderr);
        Err(io::Error::other(format!(
            "sips failed ({}): {}",
            result.status,
            message.trim()
        )))
    }
}

/// Whether the content is a HEIF container with a HEIC picture or sequence, going by its major brand.
pub(crate) fn is_heif(bytes: &[u8]) -> bool {
    let brands: [&[u8]; 8] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1"];
    bytes.get(4..8) == Some(b"ftyp") && bytes.get(8..12).is_some_and(|brand| brands.contains(&brand))
}
