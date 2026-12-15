/// Resource bounds extending PHP's `Stream::setMaxLineLen` and `Statement`.
///
/// For untrusted uploads, use `Limits::strict()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Maximum bytes per decoded CSV field.
    pub max_field_bytes: usize,
    /// Maximum bytes per logical CSV record.
    pub max_record_bytes: usize,
    /// Maximum columns per logical CSV record.
    pub max_fields_per_record: usize,
    /// Maximum logical CSV records.
    pub max_records: usize,
    /// Maximum bytes read from the CSV source.
    pub max_input_bytes: usize,
    /// Maximum bytes produced by one buffered conversion.
    pub max_output_bytes: usize,
    /// Maximum bytes held in materialized records and their keys.
    pub max_materialized_bytes: usize,
    /// Maximum CSV records buffered by Statement sorting.
    pub max_sort_records: usize,
    /// Maximum bytes per Statement regular expression.
    pub max_regex_size_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_field_bytes: 1 << 20,
            max_record_bytes: 4 << 20,
            max_fields_per_record: 4096,
            max_records: 1_000_000,
            max_input_bytes: 64 << 20,
            max_output_bytes: 64 << 20,
            max_materialized_bytes: 64 << 20,
            max_sort_records: 100_000,
            max_regex_size_bytes: 256 << 10,
        }
    }
}

impl Limits {
    /// Tighter upload bounds for PHP-equivalent `Reader::getRecords`.
    pub const fn strict() -> Self {
        Self {
            max_field_bytes: 64 << 10,
            max_record_bytes: 256 << 10,
            max_fields_per_record: 256,
            max_records: 50_000,
            max_input_bytes: 10 << 20,
            max_output_bytes: 10 << 20,
            max_materialized_bytes: 10 << 20,
            max_sort_records: 50_000,
            max_regex_size_bytes: 64 << 10,
        }
    }

    /// Disables bounds for trusted data, like PHP's default CSV reader.
    pub const fn unlimited() -> Self {
        Self {
            max_field_bytes: usize::MAX,
            max_record_bytes: usize::MAX,
            max_fields_per_record: usize::MAX,
            max_records: usize::MAX,
            max_input_bytes: usize::MAX,
            max_output_bytes: usize::MAX,
            max_materialized_bytes: usize::MAX,
            max_sort_records: usize::MAX,
            max_regex_size_bytes: usize::MAX,
        }
    }

    /// Sets the maximum bytes per decoded CSV field, extending PHP's `Stream::setMaxLineLen`.
    pub const fn with_max_field_bytes(mut self, maximum: usize) -> Self {
        self.max_field_bytes = maximum;
        self
    }

    /// Sets the maximum bytes per logical CSV record, extending PHP's `Stream::setMaxLineLen`.
    pub const fn with_max_record_bytes(mut self, maximum: usize) -> Self {
        self.max_record_bytes = maximum;
        self
    }

    /// Sets the maximum columns per logical CSV record, extending PHP's `Stream::setMaxLineLen`.
    pub const fn with_max_fields_per_record(mut self, maximum: usize) -> Self {
        self.max_fields_per_record = maximum;
        self
    }

    /// Sets the maximum logical CSV records, extending PHP's `Stream::setMaxLineLen`.
    pub const fn with_max_records(mut self, maximum: usize) -> Self {
        self.max_records = maximum;
        self
    }

    /// Sets the maximum bytes read from the CSV source, extending PHP's `Stream::setMaxLineLen`.
    pub const fn with_max_input_bytes(mut self, maximum: usize) -> Self {
        self.max_input_bytes = maximum;
        self
    }

    /// Sets the byte budget for buffered conversion output, extending PHP's CSV APIs.
    pub const fn with_max_output_bytes(mut self, maximum: usize) -> Self {
        self.max_output_bytes = maximum;
        self
    }

    /// Sets the byte budget for materialized records and keys, extending PHP's CSV APIs.
    pub const fn with_max_materialized_bytes(mut self, maximum: usize) -> Self {
        self.max_materialized_bytes = maximum;
        self
    }

    /// Sets the maximum CSV records buffered by Statement sorting, extending PHP's `Stream::setMaxLineLen`.
    pub const fn with_max_sort_records(mut self, maximum: usize) -> Self {
        self.max_sort_records = maximum;
        self
    }

    /// Sets the maximum bytes per Statement regular expression, extending PHP's `Stream::setMaxLineLen`.
    pub const fn with_max_regex_size_bytes(mut self, maximum: usize) -> Self {
        self.max_regex_size_bytes = maximum;
        self
    }
}
