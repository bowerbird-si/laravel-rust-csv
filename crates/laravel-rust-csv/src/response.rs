use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use laravel::http::{
    ClientGone, HeaderMap, HeaderValue, IntoResponse, Response, Sender, StatusCode, Streamed,
};

use crate::config::Dialect;
use crate::{Bom, CsvConfig, CsvControl, CsvError, EscapeFormula, HttpHeaders, Quoting, Result, Writer};

const CONTENT_TYPE: &str = "text/csv; charset=utf-8";
const DEFAULT_CHUNK_BYTES: usize = 16 * 1024;

type Row = Vec<Option<String>>;
type Formatter = Box<dyn Fn(Row) -> Row + Send + Sync>;
type Validator = Box<dyn FnMut(&[Option<String>]) -> bool + Send + Sync>;

struct Export {
    filename: String,
    headers: HeaderMap,
    dialect: Dialect,
    quoting: Quoting,
    end_of_line: String,
    bom: Option<Bom>,
    escape_formulas: bool,
    formula_escaper: EscapeFormula,
    formatters: Vec<Formatter>,
    validators: Vec<(String, Validator)>,
}

impl Export {
    fn new(filename: String) -> Result<Self> {
        let headers = download_headers(&filename, CONTENT_TYPE)?;
        Ok(Self {
            filename,
            headers,
            dialect: Dialect::default(),
            quoting: Quoting::default(),
            end_of_line: "\n".to_owned(),
            bom: None,
            escape_formulas: true,
            formula_escaper: EscapeFormula::strict(),
            formatters: Vec::new(),
            validators: Vec::new(),
        })
    }

    fn writer<W: Write>(self, output: W) -> Result<(Writer<W>, HeaderMap)> {
        if self.escape_formulas {
            if self.dialect.escape.is_some() {
                return Err(CsvError::InvalidArgument(
                    "Formula-escaped CSV exports require RFC 4180 escaping (escape = None)",
                ));
            }
            if matches!(self.quoting, Quoting::None | Quoting::EscapeOnly) {
                return Err(CsvError::InvalidArgument(
                    "Formula-escaped CSV exports cannot use Quoting::None or Quoting::EscapeOnly",
                ));
            }
        }
        let mut writer = Writer::new(output)
            .control(self.dialect.control()?)?
            .quoting(self.quoting)?
            .end_of_line(self.end_of_line)
            .output_bom(self.bom)?;
        for format in self.formatters {
            writer = writer.add_formatter(format);
        }
        if self.escape_formulas {
            let escaper = self.formula_escaper;
            writer = writer.add_formatter(move |row| escaper.escape_record(row));
        }
        for (name, validate) in self.validators {
            writer = writer.add_validator(name, validate);
        }
        Ok((writer, self.headers))
    }
}

fn download_headers(filename: &str, content_type: &str) -> Result<HeaderMap> {
    let values = HttpHeaders::for_file_download(filename, content_type)?;
    if values.is_empty() {
        return Err(CsvError::InvalidArgument(
            "CSV download filename must not be empty",
        ));
    }
    let mut headers = HeaderMap::new();
    for (name, value) in values {
        let value = HeaderValue::try_from(value)
            .map_err(|_| CsvError::InvalidArgument("Invalid CSV download header value"))?;
        headers.insert(name, value);
    }
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    Ok(headers)
}

fn row(fields: impl IntoIterator<Item = impl AsRef<str>>) -> Row {
    fields
        .into_iter()
        .map(|field| Some(field.as_ref().to_owned()))
        .collect()
}

fn failed_response() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "CSV export failed").into_response()
}

// Keep buffered and streamed export options identical, including their validation.
macro_rules! export_options {
    () => {
        /// Applies the configured CSV controls, output BOM, and formula escaping setting.
        pub fn from_config(mut self, config: &CsvConfig) -> Self {
            self.export.dialect = config.into();
            self.export.bom = config.output_bom;
            self.export.escape_formulas = config.escape_formulas;
            self
        }

        /// Sets the content type passed to PHP's `HttpHeaders::forFileDownload`.
        ///
        /// # Errors
        ///
        /// Rejects invalid HTTP header values before any records are written.
        pub fn content_type(mut self, content_type: impl Into<String>) -> Result<Self> {
            self.export.headers = download_headers(&self.export.filename, &content_type.into())?;
            Ok(self)
        }

        /// Sets the three PHP `AbstractCsv` control bytes.
        pub fn control(mut self, control: CsvControl) -> Self {
            self.export.dialect = control.into();
            self
        }

        /// Sets PHP's `AbstractCsv::setDelimiter` byte.
        pub fn delimiter(mut self, delimiter: u8) -> Self {
            self.export.dialect.delimiter = delimiter;
            self
        }

        /// Sets PHP's `AbstractCsv::setEnclosure` byte.
        pub fn enclosure(mut self, enclosure: u8) -> Self {
            self.export.dialect.enclosure = enclosure;
            self
        }

        /// Sets PHP's `AbstractCsv::setEscape` byte. Pass `None` for RFC 4180.
        pub fn escape(mut self, escape: Option<u8>) -> Self {
            self.export.dialect.escape = escape;
            self
        }

        /// Selects PHP's `Writer::setQuoting` strategy.
        ///
        /// Keep the default CSV controls and quoting for spreadsheet exports of untrusted data.
        pub fn quoting(mut self, quoting: Quoting) -> Self {
            self.export.quoting = quoting;
            self
        }

        /// Sets PHP's `Writer::setEndOfLine` sequence, such as `"\r\n"`.
        pub fn end_of_line(mut self, end_of_line: impl Into<String>) -> Self {
            self.export.end_of_line = end_of_line.into();
            self
        }

        /// Prepends a mark like PHP's `AbstractCsv::setOutputBOM`. The CSV rows remain UTF-8.
        pub fn output_bom(mut self, bom: Option<Bom>) -> Self {
            self.export.bom = bom;
            self
        }

        /// Enables or disables the final PHP-style `EscapeFormula` formatter.
        ///
        /// Enabled by default. Set to `false` only for data that can be exported as-is.
        pub fn escape_formulas(mut self, enabled: bool) -> Self {
            self.export.escape_formulas = enabled;
            self
        }

        /// Selects the final `EscapeFormula` formatter used when escaping is enabled.
        pub fn formula_escaper(mut self, escaper: EscapeFormula) -> Self {
            self.export.formula_escaper = escaper;
            self
        }

        /// Appends a transform like PHP's `AbstractCsv::addFormatter`, before formula escaping.
        pub fn add_formatter(mut self, format: impl Fn(Row) -> Row + Send + Sync + 'static) -> Self {
            self.export.formatters.push(Box::new(format));
            self
        }

        /// Adds or replaces a named validator like PHP's `Writer::addValidator`.
        ///
        /// Validators see the fields after formatting and formula escaping.
        pub fn add_validator(
            mut self,
            name: impl Into<String>,
            validate: impl FnMut(&[Option<String>]) -> bool + Send + Sync + 'static,
        ) -> Self {
            self.export
                .validators
                .push((name.into(), Box::new(validate)));
            self
        }
    };
}

/// A buffered Laravel response equivalent to PHP's `AbstractCsv::download`.
///
/// ```
/// use laravel_rust_csv::CsvDownload;
///
/// let download = CsvDownload::new("report.csv")?
///     .header(["item", "count"])
///     .record(["folder", "2"])
///     .build()?;
/// assert!(download.status().is_success());
/// # Ok::<(), laravel_rust_csv::CsvError>(())
/// ```
#[non_exhaustive]
#[must_use]
pub struct CsvDownload {
    export: Export,
    rows: Vec<Row>,
}

impl CsvDownload {
    /// Starts a download with RFC 4180 controls and strict formula escaping.
    ///
    /// # Errors
    ///
    /// Rejects filenames that PHP-style download headers cannot represent safely.
    pub fn new(filename: impl Into<String>) -> Result<Self> {
        Ok(Self {
            export: Export::new(filename.into())?,
            rows: Vec::new(),
        })
    }

    export_options!();

    /// Appends a header row like PHP's `Writer::insertOne`.
    pub fn header(self, fields: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        self.record(fields)
    }

    /// Appends a data row like PHP's `Writer::insertOne`.
    pub fn record(mut self, fields: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        self.rows.push(row(fields));
        self
    }

    /// Appends data rows like PHP's `Writer::insertAll`.
    pub fn records(
        mut self,
        records: impl IntoIterator<Item = impl IntoIterator<Item = impl AsRef<str>>>,
    ) -> Self {
        self.rows.extend(records.into_iter().map(row));
        self
    }

    /// Encodes the CSV and returns a Laravel download response.
    ///
    /// # Errors
    ///
    /// Returns CSV control, quoting, or record validation errors.
    pub fn build(self) -> Result<Response> {
        let (mut writer, headers) = self.export.writer(Vec::new())?;
        writer.insert_all(self.rows)?;
        Ok((headers, writer.into_inner()?).into_response())
    }
}

impl IntoResponse for CsvDownload {
    fn into_response(self) -> Response {
        self.build().unwrap_or_else(|_| failed_response())
    }
}

/// Configures the streamed form of PHP's `AbstractCsv::download`.
///
/// ```
/// use laravel_rust_csv::CsvStreamBuilder;
///
/// let download = CsvStreamBuilder::new("report.csv")?.stream(|mut writer| async move {
///     writer.write_record(["item", "count"]).await?;
///     writer.write_record(["folder", "2"]).await
/// });
/// # Ok::<(), laravel_rust_csv::CsvError>(())
/// ```
#[non_exhaustive]
#[must_use]
pub struct CsvStreamBuilder {
    export: Export,
    chunk_bytes: usize,
}

impl CsvStreamBuilder {
    /// Starts a stream with RFC 4180 controls and strict formula escaping.
    ///
    /// # Errors
    ///
    /// Rejects filenames that PHP-style download headers cannot represent safely.
    pub fn new(filename: impl Into<String>) -> Result<Self> {
        Ok(Self {
            export: Export::new(filename.into())?,
            chunk_bytes: DEFAULT_CHUNK_BYTES,
        })
    }

    export_options!();

    /// Sets the flush size, clamped to 1 KiB through 64 KiB. Defaults to 16 KiB.
    ///
    /// The writer stages one encoded record at a time and splits it across chunks if needed.
    pub fn chunk_bytes(mut self, bytes: usize) -> Self {
        self.chunk_bytes = bytes.clamp(1024, 64 * 1024);
        self
    }

    /// Creates a download that generates records in the request's context.
    ///
    /// Returning successfully flushes the last chunk automatically. Propagate writer
    /// errors with `?` so Laravel can signal an incomplete response to the client.
    /// The output BOM is emitted with the first accepted record.
    pub fn stream<F, Fut>(self, produce: F) -> CsvStream
    where
        F: FnOnce(CsvStreamWriter) -> Fut + Send + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        let buffer = StreamBuffer::default();
        let response = self.export.writer(buffer.clone()).map(|(writer, headers)| {
            let chunk_bytes = self.chunk_bytes;
            let response = Streamed::channel(move |sender| async move {
                let output = CsvStreamWriter {
                    writer,
                    buffer: buffer.clone(),
                    sender: sender.clone(),
                    chunk_bytes,
                };
                let result = produce(output).await;
                // The core writer stages bytes only after a record is validated and encoded.
                buffer.send(&sender, chunk_bytes, true).await?;
                result.map_err(stream_error)?;
                if buffer.lock().rejected {
                    return Err(laravel::abort_with(500, "CSV stream failed"));
                }
                Ok(())
            });
            (response, headers)
        });
        CsvStream { response }
    }
}

/// Streams CSV records through Laravel's `Streamed` response.
///
/// Build one with [`CsvStreamBuilder::stream`] and return it from a route.
#[must_use]
pub struct CsvStream {
    response: Result<(Streamed, HeaderMap)>,
}

impl IntoResponse for CsvStream {
    fn into_response(self) -> Response {
        match self.response {
            Ok((response, headers)) => (headers, response).into_response(),
            Err(_) => failed_response(),
        }
    }
}

/// The producer-side writer for [`CsvStream`], equivalent to PHP's `Writer::insertOne`.
///
/// Call `writer.write_record(["item", "count"]).await?` inside the producer.
pub struct CsvStreamWriter {
    writer: Writer<StreamBuffer>,
    buffer: StreamBuffer,
    sender: Sender,
    chunk_bytes: usize,
}

impl CsvStreamWriter {
    /// Formats, validates, and writes a CSV record, waiting for channel capacity as needed.
    ///
    /// # Errors
    ///
    /// Returns a CSV validation or encoding error, or an I/O error if the client disconnects.
    pub async fn write_record<I, S>(&mut self, record: I) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if self.buffer.lock().rejected {
            return Err(CsvError::InvalidArgument("CSV stream writer has failed"));
        }
        if let Err(error) = self.writer.insert_one(row(record)) {
            self.buffer.lock().rejected = true;
            return Err(error);
        }
        self.buffer
            .send(&self.sender, self.chunk_bytes, false)
            .await
            .map_err(disconnected)
    }

    /// Flushes the last chunk explicitly. A successful producer return also flushes it.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if the client disconnects.
    pub async fn finish(self) -> Result<()> {
        self.buffer
            .send(&self.sender, self.chunk_bytes, true)
            .await
            .map_err(disconnected)
    }
}

fn disconnected(_error: laravel::Error) -> CsvError {
    io::Error::new(io::ErrorKind::BrokenPipe, ClientGone).into()
}

fn stream_error(error: CsvError) -> laravel::Error {
    if let CsvError::Io(error) = error
        && error.get_ref().is_some_and(|source| source.is::<ClientGone>())
    {
        return laravel::Error::new(499, ClientGone);
    }
    laravel::abort_with(500, "CSV stream failed")
}

#[derive(Clone, Default)]
struct StreamBuffer(Arc<Mutex<PendingBytes>>);

#[derive(Default)]
struct PendingBytes {
    bytes: Vec<u8>,
    sent: usize,
    rejected: bool,
}

impl StreamBuffer {
    fn lock(&self) -> std::sync::MutexGuard<'_, PendingBytes> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    async fn send(&self, sender: &Sender, chunk_bytes: usize, flush: bool) -> laravel::Result<()> {
        loop {
            let chunk = {
                let mut pending = self.lock();
                let remaining = &pending.bytes[pending.sent..];
                if remaining.is_empty() || (!flush && remaining.len() < chunk_bytes) {
                    let sent = std::mem::take(&mut pending.sent);
                    pending.bytes.drain(..sent);
                    // Do not retain capacity from an unusually large encoded record.
                    pending.bytes.shrink_to(chunk_bytes);
                    return Ok(());
                }
                remaining[..remaining.len().min(chunk_bytes)].to_vec()
            };
            let sent = chunk.len();
            sender.send(chunk).await?;
            self.lock().sent += sent;
        }
    }
}

impl Write for StreamBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.lock().bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
