use crate::error::check;
use crate::record::{
    Fields, Formatter, Keys, MaterializedBudget, Validator, key_bytes, record_bytes, validate_fields,
    validate_keys,
};
use crate::{ColumnConsistency, CsvError, LimitKind, Limits, Reader, Record, Result};
use std::collections::BTreeMap;

/// Bounded in-memory table equivalent to PHP's `Buffer`.
pub struct Buffer {
    header: Keys,
    rows: BTreeMap<usize, (Record, usize)>,
    limits: Limits,
    next_offset: usize,
    bytes: usize,
    formatters: Vec<Formatter>,
    validators: Vec<(String, Validator)>,
    consistency: Option<ColumnConsistency>,
}

impl Buffer {
    /// Creates a table with optional named columns like PHP's `Buffer::__construct`.
    pub fn new(header: Vec<String>) -> Result<Self> {
        Self::with_limits(header, Limits::default())
    }

    /// Creates a bounded PHP-equivalent `Buffer`.
    pub fn with_limits(header: Vec<String>, limits: Limits) -> Result<Self> {
        Self::with_shared_header(header.into(), limits)
    }

    fn with_shared_header(header: Keys, limits: Limits) -> Result<Self> {
        let bytes = key_bytes(header.iter().map(String::len));
        MaterializedBudget::new(limits).charge_bytes(bytes)?;
        validate_keys(&header, limits)?;
        Ok(Self {
            header,
            rows: BTreeMap::new(),
            limits,
            next_offset: 0,
            bytes,
            formatters: Vec::new(),
            validators: Vec::new(),
            consistency: None,
        })
    }

    /// Copies a reader into the table like PHP's `Buffer::from`.
    pub fn from_reader(reader: &Reader<'_>) -> Result<Self> {
        let records = reader.records()?;
        let mut buffer = Self::with_shared_header(records.shared_header(), reader.bounds())?;
        for row in records {
            let mut row = row?;
            check(
                LimitKind::Records,
                buffer.limits.max_records,
                buffer.rows.len() + 1,
            )?;
            validate_fields(row.as_slice(), buffer.limits)?;
            row.compact();
            let bytes = row.retained_bytes();
            let total = buffer.bytes.saturating_add(bytes);
            check(
                LimitKind::MaterializedBytes,
                buffer.limits.max_materialized_bytes,
                total,
            )?;
            buffer.next_offset = row
                .offset()
                .checked_add(1)
                .ok_or(CsvError::InvalidArgument("CSV buffer offset overflow"))?;
            buffer.rows.insert(row.offset(), (row, bytes));
            buffer.bytes = total;
        }
        Ok(buffer)
    }

    /// Appends a transform like PHP's `Buffer::addFormatter`.
    pub fn add_formatter(
        mut self,
        formatter: impl Fn(Vec<Option<String>>) -> Vec<Option<String>> + Send + Sync + 'static,
    ) -> Self {
        self.formatters.push(Box::new(formatter));
        self
    }

    /// Adds or replaces a named validator like PHP's `Buffer::addValidator`.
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

    fn prepare(&mut self, fields: Fields) -> Result<(Fields, usize)> {
        let mut fields = self.formatters.iter().fold(fields, |row, format| format(row));
        compact_fields(&mut fields);
        let bytes = buffered_bytes(&fields, self.limits)?;
        if !self.header.is_empty() && fields.len() != self.header.len() {
            return Err(CsvError::CannotInsertRecord {
                validator: "header_width".to_owned(),
            });
        }
        for (name, validate) in &mut self.validators {
            if !validate(&fields) {
                return Err(CsvError::CannotInsertRecord {
                    validator: name.clone(),
                });
            }
        }
        Ok((fields, bytes))
    }

    fn validate_width(validator: &mut Option<ColumnConsistency>, fields: &[Option<String>]) -> Result<()> {
        if let Some(check) = validator
            && !check.validate(fields)
        {
            return Err(CsvError::CannotInsertRecord {
                validator: "column_consistency".to_owned(),
            });
        }
        Ok(())
    }

    /// Appends a row like PHP's `Buffer::insert` and returns its offset.
    pub fn insert(&mut self, fields: Vec<Option<String>>) -> Result<usize> {
        check(LimitKind::Records, self.limits.max_records, self.rows.len() + 1)?;
        let offset = self.next_offset;
        let next_offset = offset
            .checked_add(1)
            .ok_or(CsvError::InvalidArgument("CSV buffer offset overflow"))?;
        let (fields, bytes) = self.prepare(fields)?;
        let total = self.bytes.saturating_add(bytes);
        check(
            LimitKind::MaterializedBytes,
            self.limits.max_materialized_bytes,
            total,
        )?;
        Self::validate_width(&mut self.consistency, &fields)?;
        self.rows.insert(
            offset,
            (Record::new(offset, fields).with_keys(self.header.clone()), bytes),
        );
        self.bytes = total;
        self.next_offset = next_offset;
        Ok(offset)
    }

    /// Updates the rows matching a predicate like PHP's `Buffer::update`.
    ///
    /// For positional tables the supplied fields replace the leading cells.
    /// For named tables extra fields are discarded and missing values become null.
    pub fn update(
        &mut self,
        mut predicate: impl FnMut(&Record) -> bool,
        mut fields: Vec<Option<String>>,
    ) -> Result<usize> {
        if fields.is_empty() {
            return Err(CsvError::CannotInsertRecord {
                validator: "buffer_update".to_owned(),
            });
        }
        if !self.header.is_empty() {
            fields.resize(self.header.len(), None);
        }
        validate_fields(&fields, self.limits)?;
        let offsets: Vec<_> = self
            .rows
            .values()
            .filter(|(row, _)| predicate(row))
            .map(|(row, _)| row.offset())
            .collect();
        let replaced_bytes = offsets.iter().map(|offset| self.rows[offset].1).sum::<usize>();
        let mut total = self.bytes - replaced_bytes;
        let mut consistency = self.consistency.clone();
        let mut replacements = Vec::new();
        let mut staged = MaterializedBudget::new(self.limits);
        for offset in offsets {
            let previous = self.rows[&offset].0.as_slice();
            let tail = previous.get(fields.len()..).unwrap_or_default();
            let merged_bytes = record_bytes(
                fields.len() + tail.len(),
                fields.iter().chain(tail).flatten().map(String::len),
            );
            // Check the cloned input against the remaining staging budget. Commit only
            // the formatted replacement's size once it has passed validation.
            let mut candidate = staged;
            candidate.charge_bytes(merged_bytes)?;
            let mut merged = fields.clone();
            merged.extend_from_slice(tail);
            let (fields, bytes) = self.prepare(merged)?;
            staged.charge_bytes(bytes)?;
            total = total.saturating_add(bytes);
            check(
                LimitKind::MaterializedBytes,
                self.limits.max_materialized_bytes,
                total,
            )?;
            Self::validate_width(&mut consistency, &fields)?;
            let row = Record::new(offset, fields).with_keys(self.header.clone());
            replacements.push((offset, (row, bytes)));
        }
        let count = replacements.len();
        self.rows.extend(replacements);
        self.consistency = consistency;
        self.bytes = total;
        Ok(count)
    }

    /// Deletes selected rows like PHP's `Buffer::delete`.
    pub fn delete(&mut self, mut predicate: impl FnMut(&Record) -> bool) -> usize {
        let previous = self.rows.len();
        self.rows.retain(|_, (row, bytes)| {
            if predicate(row) {
                self.bytes -= *bytes;
                false
            } else {
                true
            }
        });
        previous - self.rows.len()
    }

    /// Clears the table like PHP's `Buffer::truncate`.
    pub fn truncate(&mut self) {
        self.rows.clear();
        self.next_offset = 0;
        self.bytes = key_bytes(self.header.iter().map(String::len));
    }

    /// Returns column names like PHP's `Buffer::getHeader`.
    pub fn header(&self) -> &[String] {
        &self.header
    }

    /// Iterates over rows like PHP's `Buffer::getRecords`.
    pub fn records(&self) -> impl Iterator<Item = &Record> {
        self.rows.values().map(|(row, _)| row)
    }

    /// Counts rows like PHP's `Buffer::recordCount`.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Checks for no rows like PHP's `Buffer::isEmpty`.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

fn compact_fields(fields: &mut Fields) {
    fields.shrink_to_fit();
    for field in fields.iter_mut().flatten() {
        field.shrink_to_fit();
    }
}

fn buffered_bytes(fields: &Fields, limits: Limits) -> Result<usize> {
    validate_fields(fields, limits)?;
    Ok(record_bytes(
        fields.capacity(),
        fields.iter().flatten().map(String::capacity),
    ))
}
