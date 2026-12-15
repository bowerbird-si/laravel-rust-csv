use crate::{CsvError, Result};

/// Single-byte CSV controls, equivalent to PHP's `AbstractCsv` controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CsvControl {
    delimiter: u8,
    enclosure: u8,
    escape: Option<u8>,
}

impl Default for CsvControl {
    fn default() -> Self {
        Self {
            delimiter: b',',
            enclosure: b'"',
            escape: Some(b'\\'),
        }
    }
}

impl CsvControl {
    /// Sets the delimiter like PHP's `AbstractCsv::setDelimiter`.
    pub fn delimiter(mut self, delimiter: impl AsRef<[u8]>) -> Result<Self> {
        let [byte] = delimiter.as_ref() else {
            return Err(CsvError::InvalidArgument("CSV delimiter must be a single byte"));
        };
        self.delimiter = *byte;
        Ok(self)
    }

    /// Sets the enclosure like PHP's `AbstractCsv::setEnclosure`.
    pub fn enclosure(mut self, enclosure: impl AsRef<[u8]>) -> Result<Self> {
        let [byte] = enclosure.as_ref() else {
            return Err(CsvError::InvalidArgument("CSV enclosure must be a single byte"));
        };
        self.enclosure = *byte;
        Ok(self)
    }

    /// Sets PHP's `AbstractCsv::setEscape` control. Use `None` for RFC 4180.
    pub const fn escape(mut self, escape: Option<u8>) -> Self {
        self.escape = escape;
        self
    }

    /// Returns PHP's `AbstractCsv::getDelimiter` byte.
    pub const fn delimiter_byte(self) -> u8 {
        self.delimiter
    }

    /// Returns PHP's `AbstractCsv::getEnclosure` byte.
    pub const fn enclosure_byte(self) -> u8 {
        self.enclosure
    }

    /// Returns PHP's `AbstractCsv::getEscape` byte, if configured.
    pub const fn escape_byte(self) -> Option<u8> {
        self.escape
    }
}
