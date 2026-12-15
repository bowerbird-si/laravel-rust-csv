use crate::record::{Formatter, Validator};
use crate::{Bom, CsvControl, CsvError, Result};
use std::io::Write;

const NON_NUMERIC_DOT: &str =
    "League\\Csv\\Quoting::NonNumeric cannot be used with \".\" as delimiter or enclosure.";
const ESCAPE_REQUIRED: &str =
    "League\\Csv\\Quoting::EscapeOnly cannot be used with an empty escape character.";

/// PHP `Quoting` strategies for CSV output.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Quoting {
    /// PHP `Quoting::Minimal`: enclose only fields requiring quoting.
    #[default]
    Minimal,
    /// PHP `Quoting::All`: enclose every field.
    All,
    /// PHP `Quoting::None`: write raw field contents.
    None,
    /// PHP `Quoting::NonNumeric`: enclose nonnumeric fields.
    NonNumeric,
    /// PHP `Quoting::EscapeOnly`: emit escaped delimiters and line breaks.
    EscapeOnly,
}

/// Stateful row-width validator equivalent to PHP's `ColumnConsistency`.
#[derive(Debug, Clone)]
pub struct ColumnConsistency(Option<usize>);

impl ColumnConsistency {
    /// Learns the width from the first record, like PHP's `ColumnConsistency(-1)`.
    pub const fn auto() -> Self {
        Self(None)
    }

    /// Requires a fixed width, like PHP's `ColumnConsistency($columns)`.
    pub const fn fixed(columns: usize) -> Self {
        Self(Some(columns))
    }

    /// Checks the width like PHP's `ColumnConsistency::__invoke`.
    pub fn validate(&mut self, fields: &[Option<String>]) -> bool {
        *self.0.get_or_insert(fields.len()) == fields.len()
    }
}

/// Streaming CSV output equivalent to PHP's `Writer`.
///
/// For an in-memory document, use `Writer::new(Vec::new())`.
pub struct Writer<W> {
    output: W,
    control: CsvControl,
    quoting: Quoting,
    bom: Option<Bom>,
    end_of_line: String,
    flush_threshold: Option<usize>,
    since_flush: usize,
    started: bool,
    failed: bool,
    formatters: Vec<Formatter>,
    validators: Vec<(String, Validator)>,
    consistency: Option<ColumnConsistency>,
}

impl<W: Write> Writer<W> {
    /// Writes CSV to a sink, equivalent to PHP's `Writer::fromStream`.
    pub fn new(output: W) -> Self {
        Self {
            output,
            control: CsvControl::default(),
            quoting: Quoting::default(),
            bom: None,
            end_of_line: "\n".to_owned(),
            flush_threshold: None,
            since_flush: 0,
            started: false,
            failed: false,
            formatters: Vec::new(),
            validators: Vec::new(),
            consistency: None,
        }
    }

    /// Sets PHP's `AbstractCsv::setDelimiter` control.
    pub fn delimiter(mut self, delimiter: impl AsRef<[u8]>) -> Result<Self> {
        self.control = self.control.delimiter(delimiter)?;
        self.validate_quoting()?;
        Ok(self)
    }

    /// Sets PHP's `AbstractCsv::setEnclosure` control.
    pub fn enclosure(mut self, enclosure: impl AsRef<[u8]>) -> Result<Self> {
        self.control = self.control.enclosure(enclosure)?;
        self.validate_quoting()?;
        Ok(self)
    }

    /// Sets PHP's `AbstractCsv::setEscape` control, or disables it with `None`.
    pub fn escape(mut self, escape: Option<u8>) -> Result<Self> {
        self.control = self.control.escape(escape);
        self.validate_quoting()?;
        Ok(self)
    }

    /// Sets all three PHP `AbstractCsv` controls together.
    pub fn control(mut self, control: CsvControl) -> Result<Self> {
        self.control = control;
        self.validate_quoting()?;
        Ok(self)
    }

    /// Selects the strategy like PHP's `Writer::setQuoting`.
    pub fn quoting(mut self, quoting: Quoting) -> Result<Self> {
        self.quoting = quoting;
        self.validate_quoting()?;
        Ok(self)
    }

    fn validate_quoting(&self) -> Result<()> {
        if self.quoting == Quoting::NonNumeric
            && [self.control.delimiter_byte(), self.control.enclosure_byte()].contains(&b'.')
        {
            return Err(CsvError::InvalidArgument(NON_NUMERIC_DOT));
        }
        if self.quoting == Quoting::EscapeOnly && self.control.escape_byte().is_none() {
            return Err(CsvError::InvalidArgument(ESCAPE_REQUIRED));
        }
        Ok(())
    }

    /// Sets a mark before writing, like PHP's `AbstractCsv::setOutputBOM`.
    pub fn output_bom(mut self, bom: Option<Bom>) -> Result<Self> {
        if self.started {
            return Err(CsvError::InvalidArgument(
                "Set the output BOM before writing records",
            ));
        }
        self.bom = bom;
        Ok(self)
    }

    /// Sets the line ending like PHP's `Writer::setEndOfLine`.
    pub fn end_of_line(mut self, newline: impl Into<String>) -> Self {
        self.end_of_line = newline.into();
        self
    }

    /// Flushes every given number of records like PHP's `Writer::setFlushThreshold`.
    pub fn flush_threshold(mut self, threshold: Option<usize>) -> Result<Self> {
        if threshold == Some(0) {
            return Err(CsvError::InvalidArgument(
                "League\\Csv\\Writer::setFlushThreshold() expects threshold to be null or a valid integer greater or equal to 1",
            ));
        }
        self.flush_threshold = threshold;
        self.since_flush = 0;
        Ok(self)
    }

    /// Appends a transform like PHP's `AbstractCsv::addFormatter`.
    pub fn add_formatter(
        mut self,
        formatter: impl Fn(Vec<Option<String>>) -> Vec<Option<String>> + Send + Sync + 'static,
    ) -> Self {
        self.formatters.push(Box::new(formatter));
        self
    }

    /// Adds or replaces a named validator like PHP's `Writer::addValidator`.
    pub fn add_validator(
        mut self,
        name: impl Into<String>,
        validator: impl FnMut(&[Option<String>]) -> bool + Send + Sync + 'static,
    ) -> Self {
        let name = name.into();
        if let Some((_, existing)) = self.validators.iter_mut().find(|(key, _)| key == &name) {
            *existing = Box::new(validator);
        } else {
            self.validators.push((name, Box::new(validator)));
        }
        self
    }

    /// Installs PHP's `ColumnConsistency` width validator.
    pub fn column_consistency(mut self, validator: ColumnConsistency) -> Self {
        self.consistency = Some(validator);
        self
    }

    /// Writes one formatted, validated row like PHP's `Writer::insertOne`.
    ///
    /// The returned byte count excludes the output BOM.
    pub fn insert_one(&mut self, row: impl AsRef<[Option<String>]>) -> Result<usize> {
        if self.failed {
            return Err(CsvError::InvalidArgument(
                "CSV writer cannot continue after an I/O failure",
            ));
        }
        let formatted;
        let mut row = row.as_ref();
        if !self.formatters.is_empty() {
            formatted = self
                .formatters
                .iter()
                .fold(row.to_vec(), |fields, formatter| formatter(fields));
            row = &formatted;
        }
        for (name, validate) in &mut self.validators {
            if !validate(row) {
                return Err(CsvError::CannotInsertRecord {
                    validator: name.clone(),
                });
            }
        }
        if let Some(consistency) = &mut self.consistency
            && !consistency.validate(row)
        {
            return Err(CsvError::CannotInsertRecord {
                validator: "column_consistency".to_owned(),
            });
        }

        let mut encoded = Vec::new();
        for (index, field) in row.iter().enumerate() {
            if index != 0 {
                encoded.push(self.control.delimiter_byte());
            }
            self.encode_field(field.as_deref().unwrap_or_default(), &mut encoded)?;
        }
        encoded.extend_from_slice(self.end_of_line.as_bytes());
        self.write_bom()?;
        self.write_bytes(&encoded)?;
        if let Some(threshold) = self.flush_threshold {
            self.since_flush += 1;
            if self.since_flush >= threshold {
                self.flush()?;
            }
        }
        Ok(encoded.len())
    }

    /// Writes an iterable of records like PHP's `Writer::insertAll`.
    pub fn insert_all<I, T>(&mut self, rows: I) -> Result<usize>
    where
        I: IntoIterator<Item = T>,
        T: AsRef<[Option<String>]>,
    {
        let mut bytes = 0usize;
        for row in rows {
            bytes = bytes.saturating_add(self.insert_one(row)?);
        }
        self.flush()?;
        Ok(bytes)
    }

    /// Flushes buffered output as in PHP's `Writer::insertAll`.
    pub fn flush(&mut self) -> Result<()> {
        if self.failed {
            return Err(CsvError::InvalidArgument(
                "CSV writer cannot continue after an I/O failure",
            ));
        }
        let result = self.output.flush();
        self.failed = result.is_err();
        self.since_flush = 0;
        Ok(result?)
    }

    /// Finishes and returns the sink behind PHP's `Writer::fromStream`.
    pub fn into_inner(mut self) -> Result<W> {
        self.write_bom()?;
        self.flush()?;
        Ok(self.output)
    }

    fn write_bom(&mut self) -> Result<()> {
        if !self.started {
            self.started = true;
            if let Some(bom) = self.bom {
                self.write_bytes(bom.as_bytes())?;
            }
        }
        Ok(())
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<()> {
        let result = self.output.write_all(bytes);
        self.failed = result.is_err();
        Ok(result?)
    }

    fn encode_field(&self, field: &str, output: &mut Vec<u8>) -> Result<()> {
        let delimiter = self.control.delimiter_byte();
        let enclosure = self.control.enclosure_byte();
        let escape = self.control.escape_byte();
        if self.quoting == Quoting::EscapeOnly {
            let escape = escape.ok_or(CsvError::InvalidArgument(ESCAPE_REQUIRED))?;
            for byte in field.bytes() {
                match byte {
                    b'\n' => output.extend([escape, b'n']),
                    b'\r' => output.extend([escape, b'r']),
                    b if b == delimiter || b == escape => output.extend([escape, b]),
                    b => output.push(b),
                }
            }
            return Ok(());
        }
        let quote = match self.quoting {
            Quoting::Minimal => field
                .bytes()
                .any(|b| b == delimiter || b == enclosure || Some(b) == escape || b"\n\r\t ".contains(&b)),
            Quoting::All => true,
            Quoting::None | Quoting::EscapeOnly => false,
            Quoting::NonNumeric => {
                let numeric = field.trim_matches(' ').parse::<f64>().is_ok()
                    && field.bytes().any(|b| b.is_ascii_digit())
                    && !field.bytes().any(|b| b"\0\t\n\r\x0b\x0c".contains(&b));
                !numeric
            }
        };
        if !quote {
            output.extend_from_slice(field.as_bytes());
            return Ok(());
        }

        output.push(enclosure);
        let mut previous_escape = false;
        for byte in field.bytes() {
            if byte == enclosure && !previous_escape {
                output.push(byte);
            }
            output.push(byte);
            previous_escape = self.quoting == Quoting::Minimal && Some(byte) == escape;
        }
        output.push(enclosure);
        Ok(())
    }
}

impl Writer<Vec<u8>> {
    /// Copies the document like PHP's `AbstractCsv::toString`, including any output BOM.
    pub fn to_bytes(&self) -> Vec<u8> {
        if !self.started
            && let Some(bom) = self.bom
        {
            return [bom.as_bytes(), self.output.as_slice()].concat();
        }
        self.output.clone()
    }

    /// Returns UTF-8 output like PHP's `AbstractCsv::toString`.
    pub fn to_string(&self) -> Result<String> {
        String::from_utf8(self.to_bytes()).map_err(|_| CsvError::Encoding)
    }
}
