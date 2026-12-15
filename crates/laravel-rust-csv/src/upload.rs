use std::fs::File;
#[cfg(any(unix, windows))]
use std::fs::OpenOptions;
use std::io::{BufReader, Read};
use std::path::Path;

use laravel::http::UploadedFile;

use crate::config::Dialect;
use crate::{CharsetConverter, CsvConfig, CsvControl, CsvError, LimitKind, Limits, Reader, Result};

/// Builds a bounded league/csv-style [`Reader`] for Laravel multipart uploads.
///
/// ```
/// use laravel::http::UploadedFile;
/// use laravel_rust_csv::{CsvUpload, Reader, Result};
///
/// fn read(file: &UploadedFile) -> Result<Reader<'static>> {
///     CsvUpload::new().header_offset(Some(0)).open(file)
/// }
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
#[must_use]
pub struct CsvUpload {
    dialect: Dialect,
    limits: Limits,
    header_offset: Option<usize>,
    include_empty: bool,
    include_bom: bool,
    encoding: Option<String>,
}

impl Default for CsvUpload {
    fn default() -> Self {
        Self {
            dialect: Dialect::default(),
            limits: Limits::strict(),
            header_offset: None,
            include_empty: false,
            include_bom: false,
            encoding: None,
        }
    }
}

impl CsvUpload {
    /// Starts with [`Limits::strict()`] and RFC 4180 controls.
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies the configured controls and upload limits.
    pub fn from_config(mut self, config: &CsvConfig) -> Self {
        self.dialect = config.into();
        self.limits = config.upload_limits;
        self
    }

    /// Sets the limits extending PHP's `Stream::setMaxLineLen`.
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the three PHP `AbstractCsv` control bytes.
    pub fn control(mut self, control: CsvControl) -> Self {
        self.dialect = control.into();
        self
    }

    /// Sets PHP's `AbstractCsv::setDelimiter` byte.
    pub fn delimiter(mut self, delimiter: u8) -> Self {
        self.dialect.delimiter = delimiter;
        self
    }

    /// Sets PHP's `AbstractCsv::setEnclosure` byte.
    pub fn enclosure(mut self, enclosure: u8) -> Self {
        self.dialect.enclosure = enclosure;
        self
    }

    /// Sets PHP's `AbstractCsv::setEscape` byte. Pass `None` for RFC 4180.
    pub fn escape(mut self, escape: Option<u8>) -> Self {
        self.dialect.escape = escape;
        self
    }

    /// Sets PHP's `Reader::setHeaderOffset` using a zero-based record offset.
    pub fn header_offset(mut self, offset: Option<usize>) -> Self {
        self.header_offset = offset;
        self
    }

    /// Skips empty records like PHP's `Reader::skipEmptyRecords`.
    pub fn skip_empty_records(mut self) -> Self {
        self.include_empty = false;
        self
    }

    /// Includes empty records like PHP's `Reader::includeEmptyRecords`.
    pub fn include_empty_records(mut self) -> Self {
        self.include_empty = true;
        self
    }

    /// Includes the input BOM in the first field like PHP's `AbstractCsv::includeInputBOM`.
    ///
    /// For transcoded input, a BOM decoded by the selected encoding is kept as U+FEFF.
    pub fn include_input_bom(mut self) -> Self {
        self.include_bom = true;
        self
    }

    /// Transcodes a bounded document to UTF-8 before parsing, like PHP's `CharsetConverter`.
    ///
    /// By default, a recognized BOM takes precedence over this encoding and is stripped.
    pub fn input_encoding(mut self, encoding: impl Into<String>) -> Self {
        self.encoding = Some(encoding.into());
        self
    }

    /// Opens a Laravel upload for parsing like PHP's `Reader::fromStream`.
    ///
    /// The UTF-8 path is single-pass and owns the opened file descriptor. Transcoding
    /// materializes a bounded source document. The parser applies byte and record limits
    /// to the UTF-8 data as well.
    ///
    /// # Errors
    ///
    /// Rejects invalid controls, oversized uploads, paths that cannot be opened as
    /// regular files, unrepresentable header offsets, and malformed charset data during
    /// transcoding. Other parse and limit errors surface when consuming the reader.
    pub fn open(&self, upload: &UploadedFile) -> Result<Reader<'static>> {
        let limit = self.limits.max_input_bytes;
        let oversized = || CsvError::LimitExceeded {
            kind: LimitKind::InputBytes,
            limit,
        };
        if upload.size() > limit as u64 {
            return Err(oversized());
        }
        let control = self.dialect.control()?;
        let offset = self
            .header_offset
            .map(isize::try_from)
            .transpose()
            .map_err(|_| CsvError::InvalidArgument("CSV header offset is out of range"))?;
        let file = open_upload(upload.path())?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(CsvError::InvalidArgument("CSV upload must be a regular file"));
        }
        if metadata.len() > limit as u64 {
            return Err(oversized());
        }

        // Retain one overflow byte so the parser can distinguish growth from a valid EOF.
        let source = file.take((limit as u64).saturating_add(1));
        let reader = if let Some(encoding) = &self.encoding {
            let converter = CharsetConverter::new(encoding, "UTF-8")?;
            Reader::from_bytes(converter.convert_stream_with_limits(
                source,
                self.limits,
                !self.include_bom,
            )?)
        } else {
            Reader::from_reader(BufReader::new(source))
        };
        let mut reader = reader
            .control(control)
            .limits(self.limits)
            .header_offset(offset)?;
        if self.include_bom {
            reader = reader.include_input_bom();
        }
        if self.include_empty {
            reader = reader.include_empty_records();
        }
        Ok(reader)
    }
}

#[cfg(unix)]
fn open_upload(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

#[cfg(windows)]
fn open_upload(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(any(unix, windows)))]
fn open_upload(_path: &Path) -> std::io::Result<File> {
    Err(std::io::ErrorKind::Unsupported.into())
}
