use crate::{CsvError, Result};

/// Byte-order marks recognized by PHP's `Bom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Bom {
    /// PHP `Bom::Utf8`.
    Utf8,
    /// PHP `Bom::Utf16Be`.
    Utf16Be,
    /// PHP `Bom::Utf16Le`.
    Utf16Le,
    /// PHP `Bom::Utf32Be`.
    Utf32Be,
    /// PHP `Bom::Utf32Le`.
    Utf32Le,
}

impl Bom {
    /// Detects a leading mark like PHP's `Bom::tryFromSequence`.
    pub fn try_from_sequence(bytes: impl AsRef<[u8]>) -> Option<Self> {
        [
            Self::Utf32Le,
            Self::Utf32Be,
            Self::Utf8,
            Self::Utf16Be,
            Self::Utf16Le,
        ]
        .into_iter()
        .find(|bom| bytes.as_ref().starts_with(bom.as_bytes()))
    }

    /// Detects a required mark like PHP's `Bom::fromSequence`.
    pub fn from_sequence(bytes: impl AsRef<[u8]>) -> Result<Self> {
        Self::try_from_sequence(bytes).ok_or(CsvError::Encoding)
    }

    /// Resolves an encoding name like PHP's `Bom::tryFromEncoding`.
    pub fn try_from_encoding(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().replace(['-', '_'], "").as_str() {
            "utf8" => Some(Self::Utf8),
            "utf16" | "utf16be" => Some(Self::Utf16Be),
            "utf16le" => Some(Self::Utf16Le),
            "utf32" | "utf32be" => Some(Self::Utf32Be),
            "utf32le" => Some(Self::Utf32Le),
            _ => None,
        }
    }

    /// Resolves a required encoding like PHP's `Bom::fromEncoding`.
    pub fn from_encoding(label: &str) -> Result<Self> {
        Self::try_from_encoding(label).ok_or(CsvError::Encoding)
    }

    /// Returns the binary string backing PHP's `Bom` enum.
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Utf8 => b"\xef\xbb\xbf",
            Self::Utf16Be => b"\xfe\xff",
            Self::Utf16Le => b"\xff\xfe",
            Self::Utf32Be => b"\0\0\xfe\xff",
            Self::Utf32Le => b"\xff\xfe\0\0",
        }
    }

    /// Returns the byte length like PHP's `Bom::length`.
    pub const fn len(self) -> usize {
        self.as_bytes().len()
    }

    /// Reports whether the PHP `Bom` byte sequence is empty.
    pub const fn is_empty(self) -> bool {
        false
    }

    /// Returns the canonical encoding like PHP's `Bom::encoding`.
    pub const fn encoding(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Be => "UTF-16BE",
            Self::Utf16Le => "UTF-16LE",
            Self::Utf32Be => "UTF-32BE",
            Self::Utf32Le => "UTF-32LE",
        }
    }

    /// Tests for UTF-8 like PHP's `Bom::isUtf8`.
    pub const fn is_utf8(self) -> bool {
        matches!(self, Self::Utf8)
    }

    /// Tests for UTF-16 like PHP's `Bom::isUtf16`.
    pub const fn is_utf16(self) -> bool {
        matches!(self, Self::Utf16Be | Self::Utf16Le)
    }

    /// Tests for UTF-32 like PHP's `Bom::isUtf32`.
    pub const fn is_utf32(self) -> bool {
        matches!(self, Self::Utf32Be | Self::Utf32Le)
    }
}
