use thiserror::Error;

/// Failure category for bounded operations, extending PHP's `Stream::setMaxLineLen`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LimitKind {
    /// Bytes in one field.
    FieldBytes,
    /// Input bytes in one logical record.
    RecordBytes,
    /// Fields in one record.
    FieldsPerRecord,
    /// Logical records, including skipped records.
    Records,
    /// Input bytes, including BOM and line endings.
    InputBytes,
    /// Bytes produced by a buffered conversion.
    OutputBytes,
    /// Bytes in materialized records and their keys.
    MaterializedBytes,
    /// Records buffered for sorting.
    SortRecords,
    /// Regular expression input or compiled representation.
    RegexSizeBytes,
}

/// Structural failure in an operation equivalent to one in PHP's `League\Csv`.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum CsvError {
    /// PHP `InvalidArgument`: the configuration is invalid.
    #[error("{0}")]
    InvalidArgument(&'static str),
    /// PHP `SyntaxError`: the document header is invalid.
    #[error("{}", header_error(*.offset))]
    SyntaxError {
        /// Requested offset for an absent header. Duplicate names have no offset here.
        offset: Option<usize>,
    },
    /// PHP `CannotInsertRecord`: a validator rejected a record.
    #[error("Record validation failed")]
    CannotInsertRecord {
        /// Application-supplied validator name.
        validator: String,
    },
    /// A bound was exceeded, extending PHP's `Stream::setMaxLineLen`.
    #[error("CSV resource limit exceeded ({kind:?}, maximum {limit})")]
    LimitExceeded {
        /// The bound reached.
        kind: LimitKind,
        /// Configured maximum.
        limit: usize,
    },
    /// PHP `FragmentNotFound`: the selection has no matching records.
    #[error("The expression contains an invalid or unsupported selection for the tabular data.")]
    FragmentNotFound,
    /// PHP `CharsetConverter`: an encoding is unknown or data cannot be transcoded.
    #[error("Invalid or unsupported CSV character encoding")]
    Encoding,
    /// PHP `UnavailableStream`: the underlying I/O operation failed.
    #[error("CSV stream I/O failed")]
    Io(#[from] std::io::Error),
    /// PHP `QueryException`: the query is invalid.
    #[error("Invalid CSV query")]
    Query,
    /// PHP `DenormalizationFailed`: a record could not be decoded.
    #[error("CSV record at offset {offset} could not be deserialized")]
    Deserialize {
        /// Original record offset.
        offset: usize,
    },
    /// PHP `HTMLConverter` or `XMLConverter`: markup configuration or data is invalid.
    #[error("Invalid CSV markup name or content")]
    Markup,
}

/// Result for operations equivalent to PHP's `League\Csv` methods.
pub type Result<T> = std::result::Result<T, CsvError>;

pub(crate) fn check(kind: LimitKind, limit: usize, actual: usize) -> Result<()> {
    if actual > limit {
        return Err(CsvError::LimitExceeded { kind, limit });
    }
    Ok(())
}

fn header_error(offset: Option<usize>) -> String {
    match offset {
        Some(offset) => format!("The header record does not exist or is empty at offset: `{offset}`"),
        None => "The header record contains duplicate column names.".to_owned(),
    }
}
