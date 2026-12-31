//! The error type.

use alloc::string::String;
use core::fmt;

use crate::options::Limit;

/// Why a file could not be loaded. Loading never panics; every failure is one of these.
///
/// `offset` is the byte offset in the input where the problem was found, when known. `path` is
/// the JSON path of the value being read, such as `layers[2].shapes[0].it[1].c.k`, or empty at
/// the top level. For a file in a container (`.tgs`, dotLottie), a [`Error::Container`] offset
/// counts bytes of the container, and every other offset bytes of the JSON taken out of it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The input is not valid JSON (or nests deeper than the JSON reader allows).
    Syntax {
        /// Byte offset.
        offset: usize,
        /// JSON path.
        path: String,
        /// What is wrong.
        message: String,
    },
    /// The input is JSON but not a usable Lottie animation: a required field is missing, a
    /// value has the wrong type, or a number is out of range (infinite, a non-positive frame
    /// rate, an out point before the in point…).
    Invalid {
        /// Byte offset, when known.
        offset: Option<usize>,
        /// JSON path.
        path: String,
        /// What is wrong.
        message: String,
    },
    /// The container around the JSON (gzip for `.tgs`, zip for dotLottie) is damaged or uses
    /// something Lottier does not read.
    Container {
        /// Byte offset in the container.
        offset: usize,
        /// What is wrong.
        message: String,
    },
    /// The input exceeds one of the [`LoadOptions`](crate::LoadOptions) limits.
    LimitExceeded {
        /// Which limit.
        limit: Limit,
        /// Its configured maximum.
        max: u64,
        /// Byte offset, when known.
        offset: Option<usize>,
        /// JSON path.
        path: String,
    },
}

impl Error {
    /// The byte offset in the input, when known.
    pub fn offset(&self) -> Option<usize> {
        match self {
            Self::Syntax { offset, .. } | Self::Container { offset, .. } => Some(*offset),
            Self::Invalid { offset, .. } | Self::LimitExceeded { offset, .. } => *offset,
        }
    }

    /// The JSON path of the value being read.
    pub fn path(&self) -> &str {
        match self {
            Self::Syntax { path, .. }
            | Self::Invalid { path, .. }
            | Self::LimitExceeded { path, .. } => path,
            Self::Container { .. } => "",
        }
    }

    pub(crate) fn set_offset(&mut self, at: usize) {
        match self {
            Self::Syntax { offset, .. } | Self::Container { offset, .. } => *offset = at,
            Self::Invalid { offset, .. } | Self::LimitExceeded { offset, .. } => {
                *offset = Some(at);
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { message, .. } => write!(f, "invalid JSON: {message}")?,
            Self::Invalid { message, .. } => write!(f, "invalid Lottie file: {message}")?,
            Self::Container { message, .. } => write!(f, "invalid container: {message}")?,
            Self::LimitExceeded { limit, max, .. } => {
                write!(f, "file exceeds the limit of {max} {limit}")?;
            }
        }
        if let Some(offset) = self.offset() {
            write!(f, " at byte {offset}")?;
        }
        let path = self.path();
        if !path.is_empty() {
            write!(f, " ({path})")?;
        }
        Ok(())
    }
}

impl core::error::Error for Error {}
