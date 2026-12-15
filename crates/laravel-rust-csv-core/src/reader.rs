use crate::error::check;
use crate::record::{
    Fields, Formatter, Keys, MaterializedBudget, key_bytes, record_bytes, validate_fields, validate_keys,
};
use crate::{Bom, ColumnRef, CsvControl, CsvError, LimitKind, Limits, Record, Result, ResultSet};
use serde::de::DeserializeOwned;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Start,
    Bare,
    Quoted,
    Escaped,
    Closed,
}

struct Input<R> {
    source: R,
    prefix: VecDeque<u8>,
    bom: Option<Bom>,
    initialized: bool,
    position: usize,
    maximum: usize,
}

impl<R: BufRead> Input<R> {
    fn new(source: R, maximum: usize) -> Self {
        Self {
            source,
            prefix: VecDeque::new(),
            bom: None,
            initialized: false,
            position: 0,
            maximum,
        }
    }

    fn initialize(&mut self, keep_bom: bool) -> Result<Option<Bom>> {
        if !self.initialized {
            while self.prefix.len() < 4.min(self.maximum.saturating_add(1)) {
                let Some(&byte) = self.source.fill_buf()?.first() else {
                    break;
                };
                self.source.consume(1);
                self.prefix.push_back(byte);
            }
            self.bom = Bom::try_from_sequence(self.prefix.make_contiguous());
            if !keep_bom && let Some(bom) = self.bom {
                check(LimitKind::InputBytes, self.maximum, bom.len())?;
                self.prefix.drain(..bom.len());
                self.position = bom.len();
            }
            self.initialized = true;
        }
        Ok(self.bom)
    }

    fn peek(&mut self) -> Result<Option<u8>> {
        if let Some(byte) = self.prefix.front() {
            return Ok(Some(*byte));
        }
        Ok(self.source.fill_buf()?.first().copied())
    }

    fn byte(&mut self) -> Result<Option<u8>> {
        let Some(byte) = self.peek()? else { return Ok(None) };
        let position = self.position.saturating_add(1);
        check(LimitKind::InputBytes, self.maximum, position)?;
        if self.prefix.pop_front().is_none() {
            self.source.consume(1);
        }
        self.position = position;
        Ok(Some(byte))
    }
}

/// Byte-stream parser for PHP's `Reader::getRecords`, including physical record offsets.
///
/// `CsvStreamReader::new(std::io::Cursor::new(b"a,b\n"))` parses one two-column row.
pub struct CsvStreamReader<R> {
    input: Input<R>,
    control: CsvControl,
    limits: Limits,
    offset: usize,
    keep_bom: bool,
    done: bool,
}

impl<R: BufRead> CsvStreamReader<R> {
    /// Starts reading with PHP `Reader` controls and bounded Rust defaults.
    pub fn new(source: R) -> Self {
        Self::with_options(source, CsvControl::default(), Limits::default(), false)
    }

    /// Starts reading with PHP `AbstractCsv` controls and BOM policy.
    pub fn with_options(source: R, control: CsvControl, limits: Limits, include_input_bom: bool) -> Self {
        Self {
            input: Input::new(source, limits.max_input_bytes),
            control,
            limits,
            offset: 0,
            keep_bom: include_input_bom,
            done: false,
        }
    }

    /// Detects the stream prefix like PHP's `AbstractCsv::getInputBOM`.
    pub fn input_bom(&mut self) -> Result<Option<Bom>> {
        self.input.initialize(self.keep_bom)
    }

    fn read_record(&mut self) -> Result<Option<Record>> {
        self.input_bom()?;
        if self.input.peek()?.is_none() {
            return Ok(None);
        }
        check(
            LimitKind::Records,
            self.limits.max_records,
            self.offset.saturating_add(1),
        )?;

        let start = self.input.position;
        let mut fields = Vec::new();
        let mut field = Vec::new();
        let mut state = State::Start;
        let delimiter = self.control.delimiter_byte();
        let enclosure = self.control.enclosure_byte();
        let escape = self.control.escape_byte();

        while let Some(byte) = self.input.byte()? {
            check(
                LimitKind::RecordBytes,
                self.limits.max_record_bytes,
                self.input.position - start,
            )?;

            match state {
                State::Quoted if byte == enclosure => state = State::Closed,
                State::Quoted if Some(byte) == escape => {
                    self.push(&mut field, byte)?;
                    state = State::Escaped;
                }
                State::Quoted | State::Escaped => {
                    self.push(&mut field, byte)?;
                    state = State::Quoted;
                }
                State::Closed if byte == enclosure => {
                    self.push(&mut field, byte)?;
                    state = State::Quoted;
                }
                _ if byte == delimiter => {
                    self.finish_field(&mut fields, &mut field)?;
                    check(
                        LimitKind::FieldsPerRecord,
                        self.limits.max_fields_per_record,
                        fields.len().saturating_add(1),
                    )?;
                    state = State::Start;
                }
                _ if byte == b'\n' || byte == b'\r' && matches!(self.input.peek()?, None | Some(b'\n')) => {
                    if byte == b'\r' && self.input.peek()?.is_some() {
                        self.input.byte()?;
                        check(
                            LimitKind::RecordBytes,
                            self.limits.max_record_bytes,
                            self.input.position - start,
                        )?;
                    }
                    break;
                }
                State::Start if byte == enclosure => {
                    field.clear();
                    state = State::Quoted;
                }
                State::Start if byte.is_ascii_whitespace() => self.push(&mut field, byte)?,
                _ => {
                    self.push(&mut field, byte)?;
                    state = State::Bare;
                }
            }
        }

        if state != State::Start || !field.is_empty() || !fields.is_empty() {
            self.finish_field(&mut fields, &mut field)?;
        }

        let record = Record::new(self.offset, fields);
        self.offset = self.offset.saturating_add(1);
        Ok(Some(record))
    }

    fn push(&self, field: &mut Vec<u8>, byte: u8) -> Result<()> {
        check(
            LimitKind::FieldBytes,
            self.limits.max_field_bytes,
            field.len().saturating_add(1),
        )?;
        field.push(byte);
        Ok(())
    }

    fn finish_field(&self, fields: &mut Fields, field: &mut Vec<u8>) -> Result<()> {
        check(
            LimitKind::FieldsPerRecord,
            self.limits.max_fields_per_record,
            fields.len().saturating_add(1),
        )?;
        fields.push(Some(
            String::from_utf8(std::mem::take(field)).map_err(|_| CsvError::Encoding)?,
        ));
        Ok(())
    }
}

impl<R: BufRead> Iterator for CsvStreamReader<R> {
    type Item = Result<Record>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.read_record() {
            Ok(Some(record)) => Some(Ok(record)),
            Ok(None) => {
                self.done = true;
                None
            }
            Err(error) => {
                self.done = true;
                Some(Err(error))
            }
        }
    }
}

type SourceReader<'a> = Box<dyn BufRead + Send + 'a>;

enum Source<'a> {
    Bytes(Arc<[u8]>),
    Path(PathBuf),
    Stream(RefCell<Stream<'a>>),
}

enum Stream<'a> {
    Unread(SourceReader<'a>),
    Prepared(Box<Prepared<'a>>),
    Used,
}

struct Prepared<'a> {
    parser: CsvStreamReader<SourceReader<'a>>,
    prefix: VecDeque<Record>,
    header: Keys,
    header_loaded: bool,
}

/// PHP's `Reader` over replayable bytes or paths, or a single-pass buffered stream.
///
/// `Reader::from_str("id,name\n1,Example\n").header_offset(Some(0))?`
/// configures the first record as the header.
pub struct Reader<'a> {
    source: Source<'a>,
    control: CsvControl,
    limits: Limits,
    header_offset: Option<usize>,
    keep_empty: bool,
    keep_bom: bool,
    output_bom: Option<Bom>,
    formatters: Vec<Formatter>,
}

/// Fallible row iterator equivalent to PHP's `Reader::getRecords`.
pub struct Records<'a> {
    prepared: Prepared<'a>,
    header_offset: Option<usize>,
    keep_empty: bool,
    limits: Limits,
    formatters: &'a [Formatter],
    done: bool,
}

impl Records<'_> {
    /// Returns the associated header from PHP's `Reader::getHeader`.
    pub fn header(&self) -> &[String] {
        &self.prepared.header
    }

    pub(crate) fn shared_header(&self) -> Keys {
        self.prepared.header.clone()
    }

    fn remap(&self, row: Record) -> Result<Record> {
        let keys = &self.prepared.header;
        let width = if keys.is_empty() {
            row.as_slice().len()
        } else {
            keys.len()
        };
        let lengths = row.as_slice().iter().take(width).flatten().map(String::len);
        check(
            LimitKind::MaterializedBytes,
            self.limits.max_materialized_bytes,
            record_bytes(width, lengths),
        )?;
        Ok(row.remap(keys.clone()))
    }
}

impl Iterator for Records<'_> {
    type Item = Result<Record>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        loop {
            let record = match self
                .prepared
                .prefix
                .pop_front()
                .map(Ok)
                .or_else(|| self.prepared.parser.next())?
            {
                Ok(record) => record,
                Err(error) => {
                    self.done = true;
                    return Some(Err(error));
                }
            };
            if Some(record.offset()) == self.header_offset || !self.keep_empty && record.as_slice().is_empty()
            {
                continue;
            }

            let result = self.remap(record).and_then(|record| {
                if self.formatters.is_empty() {
                    return Ok(record);
                }
                let offset = record.offset();
                let fields = self
                    .formatters
                    .iter()
                    .fold(record.into_fields(), |current, formatter| formatter(current));
                validate_fields(&fields, self.limits)?;
                self.remap(Record::new(offset, fields))
            });
            self.done = result.is_err();
            return Some(result);
        }
    }
}

impl Reader<'static> {
    /// Creates a replayable reader like PHP's `Reader::fromString`.
    pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self::new(Source::Bytes(bytes.into()))
    }

    /// Creates a replayable reader like PHP's `Reader::fromString`.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self::from_bytes(text.as_bytes())
    }

    /// Creates a reader like PHP's `Reader::fromPath`, reopening the file per traversal.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        File::open(path.as_ref())?;
        Ok(Self::new(Source::Path(path.as_ref().to_owned())))
    }
}

impl<'a> Reader<'a> {
    fn new(source: Source<'a>) -> Self {
        Self {
            source,
            control: CsvControl::default(),
            limits: Limits::default(),
            header_offset: None,
            keep_empty: false,
            keep_bom: false,
            output_bom: None,
            formatters: Vec::new(),
        }
    }

    /// Consumes a buffered stream like PHP's `Reader::fromStream`.
    ///
    /// The stream is single-pass. `header()` and `input_bom()` can inspect
    /// its prefix before `records()` consumes it.
    pub fn from_reader(reader: impl BufRead + Send + 'a) -> Self {
        Self::new(Source::Stream(RefCell::new(Stream::Unread(Box::new(reader)))))
    }

    fn configure(mut self, apply: impl FnOnce(&mut Self)) -> Self {
        // A stream still at the initial position can be reconfigured after BOM inspection.
        // Once header lookahead consumed records, the original byte stream is no longer available.
        if let Source::Stream(stream) = &mut self.source {
            let state = stream.get_mut();
            if let Stream::Prepared(prepared) = state {
                if prepared.parser.offset == 0 && !prepared.parser.done {
                    let Stream::Prepared(prepared) = std::mem::replace(state, Stream::Used) else {
                        return self;
                    };
                    let input = prepared.parser.input;
                    let prefix = if !prepared.parser.keep_bom && input.initialized {
                        input.bom.map_or_else(Vec::new, |bom| bom.as_bytes().to_vec())
                    } else {
                        Vec::new()
                    };
                    let head = prefix.into_iter().chain(input.prefix).collect::<Vec<_>>();
                    *state = Stream::Unread(Box::new(Cursor::new(head).chain(input.source)));
                } else {
                    *state = Stream::Used;
                }
            }
        }
        apply(&mut self);
        self
    }

    /// Sets PHP's `AbstractCsv::setDelimiter` control.
    pub fn delimiter(self, delimiter: impl AsRef<[u8]>) -> Result<Self> {
        let control = self.control.delimiter(delimiter)?;
        Ok(self.control(control))
    }

    /// Sets PHP's `AbstractCsv::setEnclosure` control.
    pub fn enclosure(self, enclosure: impl AsRef<[u8]>) -> Result<Self> {
        let control = self.control.enclosure(enclosure)?;
        Ok(self.control(control))
    }

    /// Sets PHP's `AbstractCsv::setEscape` control, or disables it with `None`.
    pub fn escape(self, escape: Option<u8>) -> Self {
        let control = self.control.escape(escape);
        self.control(control)
    }

    /// Sets all three PHP `AbstractCsv` controls together.
    pub fn control(self, control: CsvControl) -> Self {
        self.configure(|reader| reader.control = control)
    }

    /// Sets the bounded extension to PHP's `Stream::setMaxLineLen`.
    pub fn limits(self, limits: Limits) -> Self {
        self.configure(|reader| reader.limits = limits)
    }

    /// Configures the header like PHP's `Reader::setHeaderOffset`.
    pub fn header_offset(self, offset: Option<isize>) -> Result<Self> {
        let header_offset = offset
            .map(usize::try_from)
            .transpose()
            .map_err(|_| CsvError::InvalidArgument("CSV header offset must be non-negative"))?;
        Ok(self.configure(|reader| reader.header_offset = header_offset))
    }

    /// Skips empty records like PHP's `Reader::skipEmptyRecords`.
    pub fn skip_empty_records(mut self) -> Self {
        self.keep_empty = false;
        self
    }

    /// Returns empty records like PHP's `Reader::includeEmptyRecords`.
    pub fn include_empty_records(mut self) -> Self {
        self.keep_empty = true;
        self
    }

    /// Strips the input prefix like PHP's `AbstractCsv::skipInputBOM`.
    pub fn skip_input_bom(self) -> Self {
        self.configure(|reader| reader.keep_bom = false)
    }

    /// Keeps the input prefix like PHP's `AbstractCsv::includeInputBOM`.
    pub fn include_input_bom(self) -> Self {
        self.configure(|reader| reader.keep_bom = true)
    }

    /// Prepends a mark on output like PHP's `AbstractCsv::setOutputBOM`.
    pub fn output_bom(mut self, bom: Option<Bom>) -> Self {
        self.output_bom = bom;
        self
    }

    /// Returns the configured mark like PHP's `AbstractCsv::getOutputBOM`.
    pub fn get_output_bom(&self) -> Option<Bom> {
        self.output_bom
    }

    /// Appends a transform like PHP's `AbstractCsv::addFormatter`.
    pub fn add_formatter(
        mut self,
        formatter: impl Fn(Vec<Option<String>>) -> Vec<Option<String>> + Send + Sync + 'static,
    ) -> Self {
        self.formatters.push(Box::new(formatter));
        self
    }

    pub(crate) fn controls(&self) -> CsvControl {
        self.control
    }

    pub(crate) fn includes_empty(&self) -> bool {
        self.keep_empty
    }

    pub(crate) fn includes_bom(&self) -> bool {
        self.keep_bom
    }

    pub(crate) fn bounds(&self) -> Limits {
        self.limits
    }

    fn prepared(&self, input: SourceReader<'a>) -> Prepared<'a> {
        Prepared {
            parser: CsvStreamReader::with_options(input, self.control, self.limits, self.keep_bom),
            prefix: VecDeque::new(),
            header: Keys::default(),
            header_loaded: false,
        }
    }

    fn stream_state(&self, stream: &mut Stream<'a>) -> Result<()> {
        match stream {
            Stream::Unread(_) => {
                let Stream::Unread(input) = std::mem::replace(stream, Stream::Used) else {
                    return Err(CsvError::InvalidArgument("CSV stream was already consumed"));
                };
                *stream = Stream::Prepared(Box::new(self.prepared(input)));
                Ok(())
            }
            Stream::Prepared(_) => Ok(()),
            Stream::Used => Err(CsvError::InvalidArgument("CSV stream was already consumed")),
        }
    }

    pub(crate) fn reopen(&self) -> Result<SourceReader<'a>> {
        match &self.source {
            Source::Bytes(bytes) => Ok(Box::new(Cursor::new(bytes.clone()))),
            Source::Path(path) => Ok(Box::new(BufReader::new(File::open(path)?))),
            Source::Stream(_) => Err(CsvError::InvalidArgument(
                "CSV operation needs a replayable source",
            )),
        }
    }

    fn load_header(&self, prepared: &mut Prepared<'a>, keep_prefix: bool) -> Result<()> {
        if prepared.header_loaded {
            return Ok(());
        }
        if let Some(offset) = self.header_offset {
            let mut budget = MaterializedBudget::new(self.limits);
            loop {
                let row = prepared
                    .parser
                    .next()
                    .transpose()?
                    .ok_or(CsvError::SyntaxError { offset: Some(offset) })?;
                if row.offset() == offset {
                    if row.as_slice().is_empty() {
                        return Err(CsvError::SyntaxError { offset: Some(offset) });
                    }
                    budget.charge_bytes(key_bytes(
                        row.as_slice()
                            .iter()
                            .map(|cell| cell.as_ref().map_or(0, String::len)),
                    ))?;
                    let names: Vec<_> = row
                        .into_fields()
                        .into_iter()
                        .map(Option::unwrap_or_default)
                        .collect();
                    validate_keys(&names, self.limits)?;
                    prepared.header = names.into();
                    break;
                }
                if keep_prefix {
                    let mut row = row;
                    row.compact();
                    budget.charge(&row)?;
                    prepared.prefix.push_back(row);
                }
            }
        }
        prepared.header_loaded = true;
        Ok(())
    }

    /// Detects the input mark like PHP's `AbstractCsv::getInputBOM`.
    pub fn input_bom(&self) -> Result<Option<Bom>> {
        if let Source::Stream(stream) = &self.source {
            let mut state = stream.borrow_mut();
            self.stream_state(&mut state)?;
            if let Stream::Prepared(prepared) = &mut *state {
                return prepared.parser.input_bom();
            }
        }
        self.prepared(self.reopen()?).parser.input_bom()
    }

    /// Returns the original header like PHP's `Reader::getHeader`.
    pub fn header(&self) -> Result<Vec<String>> {
        if let Source::Stream(stream) = &self.source {
            let mut state = stream.borrow_mut();
            self.stream_state(&mut state)?;
            if let Stream::Prepared(prepared) = &mut *state {
                let result = self
                    .load_header(prepared, true)
                    .map(|()| prepared.header.to_vec());
                if result.is_err() {
                    *state = Stream::Used;
                }
                return result;
            }
        }
        let mut prepared = self.prepared(self.reopen()?);
        self.load_header(&mut prepared, false)?;
        Ok(prepared.header.to_vec())
    }

    /// Returns a fallible iterator like PHP's `Reader::getRecords`.
    pub fn records(&self) -> Result<Records<'_>> {
        self.records_with_header(&[])
    }

    /// Overrides the header like PHP's `Reader::getRecords($header)`.
    pub fn records_with_header(&self, header: &[String]) -> Result<Records<'_>> {
        MaterializedBudget::new(self.limits).charge_keys(header)?;
        validate_keys(header, self.limits)?;
        let mut prepared = if let Source::Stream(stream) = &self.source {
            let mut state = stream.borrow_mut();
            self.stream_state(&mut state)?;
            let Stream::Prepared(prepared) = std::mem::replace(&mut *state, Stream::Used) else {
                return Err(CsvError::InvalidArgument("CSV stream was already consumed"));
            };
            *prepared
        } else {
            self.prepared(self.reopen()?)
        };
        self.load_header(&mut prepared, true)?;
        if !header.is_empty() {
            prepared.header = Arc::from(header);
        }

        Ok(Records {
            prepared,
            header_offset: self.header_offset,
            keep_empty: self.keep_empty,
            limits: self.limits,
            formatters: &self.formatters,
            done: false,
        })
    }

    /// Maps records with serde, equivalent to PHP's `Reader::getRecordsAsObject`.
    pub fn deserialize_records<T: DeserializeOwned>(&self) -> Result<impl Iterator<Item = Result<T>> + '_> {
        Ok(self.records()?.map(|record| record?.deserialize()))
    }

    /// Returns the first record like PHP's `Reader::first`.
    pub fn first(&self) -> Result<Option<Record>> {
        self.nth(0)
    }

    /// Returns the last record like PHP's `Reader::last`.
    pub fn last(&self) -> Result<Option<Record>> {
        self.records()?.try_fold(None, |_, record| record.map(Some))
    }

    /// Returns the nth emitted record like PHP's `Reader::nth`.
    pub fn nth(&self, n: usize) -> Result<Option<Record>> {
        for (index, record) in self.records()?.enumerate() {
            let record = record?;
            if index == n {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    /// Returns the first record's value like PHP's `Reader::value`, including negative indexes.
    pub fn value(&self, column: impl Into<ColumnRef>) -> Result<Option<String>> {
        let column = column.into();
        Ok(self.first()?.and_then(|row| column.get(&row).map(str::to_owned)))
    }

    /// Counts emitted records like PHP's `Reader::count`.
    pub fn count(&self) -> Result<usize> {
        self.records()?
            .try_fold(0, |count, record| record.map(|_| count + 1))
    }

    /// Iterates over a column like PHP's `Reader::fetchColumn`.
    pub fn fetch_column(
        &self,
        column: impl Into<ColumnRef>,
    ) -> Result<impl Iterator<Item = Result<(usize, Option<String>)>> + '_> {
        let column = column.into();
        let records = self.records()?;
        column.validate_fetch(records.header())?;
        Ok(records.filter_map(move |row| match row {
            Ok(row) => column
                .get(&row)
                .map(|value| Ok((row.offset(), Some(value.to_owned())))),
            Err(error) => Some(Err(error)),
        }))
    }

    /// Iterates over key/value pairs like PHP's `Reader::fetchPairs`.
    pub fn fetch_pairs(
        &self,
        key: impl Into<ColumnRef>,
        value: impl Into<ColumnRef>,
    ) -> Result<impl Iterator<Item = Result<(String, Option<String>)>> + '_> {
        let (key, value) = (key.into(), value.into());
        let records = self.records()?;
        key.validate_fetch(records.header())?;
        value.validate_fetch(records.header())?;
        Ok(records.filter_map(move |row| match row {
            Ok(row) => key
                .get(&row)
                .map(|k| Ok((k.to_owned(), value.get(&row).map(str::to_owned)))),
            Err(error) => Some(Err(error)),
        }))
    }

    /// Materializes the table like PHP's `ResultSet::from`.
    pub fn result_set(&self) -> Result<ResultSet> {
        self.map_header(&[])
    }

    /// Remaps the table header like PHP's `Reader::mapHeader`.
    pub fn map_header(&self, header: &[String]) -> Result<ResultSet> {
        let records = self.records_with_header(header)?;
        let header = records.shared_header();
        let rows = self.collect_rows(&header, records)?;
        Ok(ResultSet::from_parts(header, rows, self.limits))
    }

    fn collect_rows(
        &self,
        header: &[String],
        records: impl Iterator<Item = Result<Record>>,
    ) -> Result<Vec<Record>> {
        let mut budget = MaterializedBudget::new(self.limits);
        budget.charge_keys(header)?;
        records
            .map(|row| {
                let mut row = row?;
                row.compact();
                budget.charge(&row)?;
                Ok(row)
            })
            .collect()
    }

    /// Selects columns like PHP's `Reader::select`.
    pub fn select(&self, columns: &[ColumnRef]) -> Result<ResultSet> {
        crate::Statement::new().select(columns).process(self)
    }

    /// Removes columns like PHP's `Reader::selectAllExcept`.
    pub fn select_all_except(&self, columns: &[ColumnRef]) -> Result<ResultSet> {
        crate::Statement::new().select_all_except(columns).process(self)
    }

    /// Finds all RFC 7111 fragments like PHP's `Reader::matching`.
    pub fn matching(&self, expression: &str) -> Result<Vec<ResultSet>> {
        crate::FragmentFinder.find_all(expression, self)
    }

    /// Finds the first RFC 7111 fragment like PHP's `Reader::matchingFirst`.
    pub fn matching_first(&self, expression: &str) -> Result<Option<ResultSet>> {
        crate::FragmentFinder.find_first(expression, self)
    }

    /// Requires a matching RFC 7111 fragment like PHP's `Reader::matchingFirstOrFail`.
    pub fn matching_first_or_fail(&self, expression: &str) -> Result<ResultSet> {
        crate::FragmentFinder.find_first_or_fail(expression, self)
    }

    /// Filters records like PHP's `Reader::filter`.
    pub fn filter(&self, predicate: impl Fn(&Record) -> bool) -> Result<ResultSet> {
        let rows = self.records()?;
        let header = rows.shared_header();
        let rows = self.collect_rows(&header, rows.filter(|r| r.as_ref().map_or(true, &predicate)))?;
        Ok(ResultSet::from_parts(header, rows, self.limits))
    }

    /// Takes a positional subset like PHP's `Reader::slice`.
    pub fn slice(&self, offset: isize, length: isize) -> Result<ResultSet> {
        crate::Statement::new()
            .offset(offset)?
            .limit(length)?
            .process(self)
    }

    /// Ranks records like PHP's `Reader::sorted`.
    pub fn sorted(&self, compare: impl FnMut(&Record, &Record) -> std::cmp::Ordering) -> Result<ResultSet> {
        let records = self.records()?;
        let header = records.shared_header();
        let mut rows = Vec::new();
        let mut budget = MaterializedBudget::new(self.limits);
        budget.charge_keys(header.iter())?;
        for row in records {
            check(
                LimitKind::SortRecords,
                self.limits.max_sort_records,
                rows.len() + 1,
            )?;
            let row = row?;
            budget.charge(&row)?;
            rows.push(row);
        }
        rows.sort_by(compare);
        Ok(ResultSet::from_parts(header, rows, self.limits))
    }

    /// Visits records until the callback returns false, like PHP's `Reader::each`.
    pub fn each(&self, mut visit: impl FnMut(&Record) -> bool) -> Result<bool> {
        for row in self.records()? {
            if !visit(&row?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Tests for a matching record like PHP's `Reader::exists`.
    pub fn exists(&self, mut predicate: impl FnMut(&Record) -> bool) -> Result<bool> {
        self.each(|row| !predicate(row)).map(|all| !all)
    }

    /// Folds records like PHP's `Reader::reduce`.
    pub fn reduce<T>(&self, initial: T, mut fold: impl FnMut(T, Record) -> T) -> Result<T> {
        self.records()?
            .try_fold(initial, |value, row| Ok(fold(value, row?)))
    }

    /// Maps records lazily like PHP's `Reader::map`.
    pub fn map<'r, T>(
        &'r self,
        mut transform: impl FnMut(Record) -> T + 'r,
    ) -> Result<impl Iterator<Item = Result<T>> + 'r> {
        Ok(self.records()?.map(move |row| row.map(&mut transform)))
    }

    /// Groups rows into reindexed tables like PHP's `Reader::chunkBy`.
    pub fn chunk_by(&self, size: usize) -> Result<impl Iterator<Item = Result<ResultSet>> + '_> {
        if size == 0 {
            return Err(CsvError::InvalidArgument("CSV chunk size must be positive"));
        }
        let mut records = self.records()?;
        let header = records.shared_header();
        let mut initial_budget = MaterializedBudget::new(self.limits);
        initial_budget.charge_keys(header.iter())?;
        let mut done = false;
        Ok(std::iter::from_fn(move || {
            if done {
                return None;
            }
            let mut rows = Vec::new();
            let mut budget = initial_budget;
            for index in 0..size {
                match records.next() {
                    Some(Ok(row)) => {
                        if let Err(error) = budget.charge(&row) {
                            done = true;
                            return Some(Err(error));
                        }
                        rows.push(Record::new(index, row.into_fields()).with_keys(header.clone()));
                    }
                    Some(Err(error)) => return Some(Err(error)),
                    None => break,
                }
            }
            (!rows.is_empty()).then(|| Ok(ResultSet::from_parts(header.clone(), rows, self.limits)))
        }))
    }

    fn raw_input(&self) -> Result<Input<SourceReader<'a>>> {
        if let Source::Stream(stream) = &self.source {
            let mut state = stream.borrow_mut();
            self.stream_state(&mut state)?;
            if matches!(&*state, Stream::Prepared(prepared) if prepared.parser.offset == 0 && !prepared.parser.done)
            {
                let Stream::Prepared(prepared) = std::mem::replace(&mut *state, Stream::Used) else {
                    return Err(CsvError::InvalidArgument("CSV stream was already consumed"));
                };
                return Ok(prepared.parser.input);
            }
        }
        Ok(Input::new(self.reopen()?, self.limits.max_input_bytes))
    }

    /// Streams raw byte chunks like PHP's `AbstractCsv::chunk` with the configured BOM policy.
    pub fn chunk(&self, size: usize) -> Result<impl Iterator<Item = Result<Vec<u8>>> + '_> {
        if size == 0 {
            return Err(CsvError::InvalidArgument("CSV chunk size must be positive"));
        }
        let mut input = self.raw_input()?;
        input.initialize(self.keep_bom)?;
        let mut output_bom = self.output_bom;
        let mut done = false;
        Ok(std::iter::from_fn(move || {
            if let Some(bom) = output_bom.take() {
                return Some(Ok(bom.as_bytes().to_vec()));
            }
            if done {
                return None;
            }
            let mut bytes = Vec::new();
            for _ in 0..size {
                match input.byte() {
                    Ok(Some(byte)) => bytes.push(byte),
                    Ok(None) => {
                        done = true;
                        break;
                    }
                    Err(error) => {
                        done = true;
                        return Some(Err(error));
                    }
                }
            }
            Some(Ok(bytes))
        }))
    }

    /// Returns raw bytes like PHP's `AbstractCsv::toString`, applying the BOM policy.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.chunk(8192)?.try_fold(Vec::new(), |mut output, bytes| {
            output.extend(bytes?);
            Ok(output)
        })
    }

    /// Returns UTF-8 output like PHP's `AbstractCsv::toString`.
    pub fn to_string_output(&self) -> Result<String> {
        String::from_utf8(self.to_bytes()?).map_err(|_| CsvError::Encoding)
    }
}
