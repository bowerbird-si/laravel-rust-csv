use std::str::FromStr;

use laravel::config::{Env, Section};

use crate::{Bom, CsvControl, CsvError, Limits};

/// Invalid settings in the Laravel CSV section.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
#[error("{0}")]
pub struct ConfigError(&'static str);

/// Laravel configuration for league/csv controls, export defaults, and upload limits.
///
/// ```
/// use laravel_rust_csv::CsvConfig;
///
/// let mut csv = CsvConfig::default();
/// csv.delimiter = b';';
/// csv.validate()?;
/// # Ok::<(), laravel_rust_csv::ConfigError>(())
/// ```
#[derive(Debug, Clone, Section)]
#[non_exhaustive]
pub struct CsvConfig {
    /// PHP's `AbstractCsv::setDelimiter` byte (`CSV_DELIMITER`, default comma).
    #[env(with = read_delimiter, default = b',')]
    pub delimiter: u8,
    /// PHP's `AbstractCsv::setEnclosure` byte (`CSV_ENCLOSURE`, default double quote).
    #[env(with = read_enclosure, default = b'"')]
    pub enclosure: u8,
    /// PHP's `AbstractCsv::setEscape` byte (`CSV_ESCAPE`, empty or unset for RFC 4180).
    #[env(with = read_escape)]
    pub escape: Option<u8>,
    /// Apply PHP's `EscapeFormula` with leading-whitespace protection (`CSV_ESCAPE_FORMULAS`).
    #[env("CSV_ESCAPE_FORMULAS", default = true)]
    pub escape_formulas: bool,
    /// PHP's `AbstractCsv::setOutputBOM` mark, named by encoding (`CSV_OUTPUT_BOM`).
    #[env(with = read_bom)]
    pub output_bom: Option<Bom>,
    /// Limits extending PHP's `Stream::setMaxLineLen`. Defaults to [`Limits::strict()`].
    ///
    /// The environment can set `CSV_MAX_UPLOAD_BYTES`, `CSV_MAX_RECORDS`,
    /// `CSV_MAX_RECORD_BYTES`, `CSV_MAX_FIELD_BYTES`, `CSV_MAX_FIELDS_PER_RECORD`,
    /// `CSV_MAX_OUTPUT_BYTES`, and `CSV_MAX_MATERIALIZED_BYTES`.
    #[env(with = read_limits, default = Limits::strict())]
    pub upload_limits: Limits,
    #[env(with = read_env_error)]
    env_error: Option<ConfigError>,
}

impl CsvConfig {
    /// Validates the effective CSV controls and upload limits.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed environment values, conflicting controls, or any zero
    /// limit. For example, setting `CSV_MAX_RECORDS=0` fails validation.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(error) = &self.env_error {
            return Err(error.clone());
        }
        Dialect::from(self).validate()?;
        if self.escape_formulas {
            Dialect::from(self).validate_protected(self.output_bom)?;
        }
        let limits = self.upload_limits;
        for (limit, message) in [
            (limits.max_input_bytes, "CSV_MAX_UPLOAD_BYTES must be positive"),
            (limits.max_output_bytes, "CSV_MAX_OUTPUT_BYTES must be positive"),
            (
                limits.max_materialized_bytes,
                "CSV_MAX_MATERIALIZED_BYTES must be positive",
            ),
            (limits.max_records, "CSV_MAX_RECORDS must be positive"),
            (limits.max_record_bytes, "CSV_MAX_RECORD_BYTES must be positive"),
            (limits.max_field_bytes, "CSV_MAX_FIELD_BYTES must be positive"),
            (
                limits.max_fields_per_record,
                "CSV_MAX_FIELDS_PER_RECORD must be positive",
            ),
            (limits.max_sort_records, "CSV upload sort limit must be positive"),
            (
                limits.max_regex_size_bytes,
                "CSV upload regex limit must be positive",
            ),
        ] {
            if limit == 0 {
                return Err(ConfigError(message));
            }
        }
        Ok(())
    }
}

struct AsciiByte(u8);

impl FromStr for AsciiByte {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.as_bytes() {
            [byte] if byte.is_ascii() => Ok(Self(*byte)),
            _ => Err("expected one ASCII byte"),
        }
    }
}

fn read_delimiter(env: &Env) -> Option<u8> {
    env.get::<AsciiByte>("CSV_DELIMITER").map(|byte| byte.0)
}

fn read_enclosure(env: &Env) -> Option<u8> {
    env.get::<AsciiByte>("CSV_ENCLOSURE").map(|byte| byte.0)
}

fn read_escape(env: &Env) -> Option<u8> {
    env.get::<AsciiByte>("CSV_ESCAPE").map(|byte| byte.0)
}

struct OutputBom(Bom);

impl FromStr for OutputBom {
    type Err = CsvError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Bom::from_encoding(value).map(Self)
    }
}

fn read_bom(env: &Env) -> Option<Bom> {
    env.get::<OutputBom>("CSV_OUTPUT_BOM").map(|bom| bom.0)
}

fn read_limits(env: &Env) -> Option<Limits> {
    let mut limits = Limits::strict();
    for (name, limit) in [
        ("CSV_MAX_UPLOAD_BYTES", &mut limits.max_input_bytes),
        ("CSV_MAX_OUTPUT_BYTES", &mut limits.max_output_bytes),
        ("CSV_MAX_MATERIALIZED_BYTES", &mut limits.max_materialized_bytes),
        ("CSV_MAX_RECORDS", &mut limits.max_records),
        ("CSV_MAX_RECORD_BYTES", &mut limits.max_record_bytes),
        ("CSV_MAX_FIELD_BYTES", &mut limits.max_field_bytes),
        ("CSV_MAX_FIELDS_PER_RECORD", &mut limits.max_fields_per_record),
    ] {
        if let Some(value) = env.get(name) {
            *limit = value;
        }
    }
    Some(limits)
}

// The Section derive records malformed values on Env while reading the public fields.
// Keep the first CSV error with the section as well, so standalone validation fails closed.
fn read_env_error(env: &Env) -> Option<ConfigError> {
    env.validate().err()?;
    for (invalid, message) in [
        (
            invalid::<AsciiByte>(env, "CSV_DELIMITER"),
            "CSV_DELIMITER must be a single ASCII byte",
        ),
        (
            invalid::<AsciiByte>(env, "CSV_ENCLOSURE"),
            "CSV_ENCLOSURE must be a single ASCII byte",
        ),
        (
            invalid::<AsciiByte>(env, "CSV_ESCAPE"),
            "CSV_ESCAPE must be a single ASCII byte or empty",
        ),
        (
            invalid::<bool>(env, "CSV_ESCAPE_FORMULAS"),
            "CSV_ESCAPE_FORMULAS must be a boolean",
        ),
        (
            invalid::<OutputBom>(env, "CSV_OUTPUT_BOM"),
            "CSV_OUTPUT_BOM must name a Unicode BOM",
        ),
        (
            invalid::<usize>(env, "CSV_MAX_UPLOAD_BYTES"),
            "CSV_MAX_UPLOAD_BYTES must be an integer",
        ),
        (
            invalid::<usize>(env, "CSV_MAX_OUTPUT_BYTES"),
            "CSV_MAX_OUTPUT_BYTES must be an integer",
        ),
        (
            invalid::<usize>(env, "CSV_MAX_MATERIALIZED_BYTES"),
            "CSV_MAX_MATERIALIZED_BYTES must be an integer",
        ),
        (
            invalid::<usize>(env, "CSV_MAX_RECORDS"),
            "CSV_MAX_RECORDS must be an integer",
        ),
        (
            invalid::<usize>(env, "CSV_MAX_RECORD_BYTES"),
            "CSV_MAX_RECORD_BYTES must be an integer",
        ),
        (
            invalid::<usize>(env, "CSV_MAX_FIELD_BYTES"),
            "CSV_MAX_FIELD_BYTES must be an integer",
        ),
        (
            invalid::<usize>(env, "CSV_MAX_FIELDS_PER_RECORD"),
            "CSV_MAX_FIELDS_PER_RECORD must be an integer",
        ),
    ] {
        if invalid {
            return Some(ConfigError(message));
        }
    }
    None
}

fn invalid<T>(env: &Env, key: &str) -> bool
where
    T: FromStr,
    T::Err: std::fmt::Display,
{
    env.get::<String>(key).is_some() && env.get::<T>(key).is_none()
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Dialect {
    pub delimiter: u8,
    pub enclosure: u8,
    pub escape: Option<u8>,
}

impl Default for Dialect {
    fn default() -> Self {
        Self::from(CsvControl::default().escape(None))
    }
}

impl From<CsvControl> for Dialect {
    fn from(control: CsvControl) -> Self {
        Self {
            delimiter: control.delimiter_byte(),
            enclosure: control.enclosure_byte(),
            escape: control.escape_byte(),
        }
    }
}

impl From<&CsvConfig> for Dialect {
    fn from(config: &CsvConfig) -> Self {
        Self {
            delimiter: config.delimiter,
            enclosure: config.enclosure,
            escape: config.escape,
        }
    }
}

impl Dialect {
    fn validate(self) -> Result<(), ConfigError> {
        for (byte, message) in [
            (
                Some(self.delimiter),
                "CSV_DELIMITER must be a printable ASCII byte or tab",
            ),
            (
                Some(self.enclosure),
                "CSV_ENCLOSURE must be a printable ASCII byte or tab",
            ),
            (self.escape, "CSV_ESCAPE must be a printable ASCII byte or tab"),
        ] {
            if byte.is_some_and(|byte| !matches!(byte, b'\t' | b' '..=b'~')) {
                return Err(ConfigError(message));
            }
        }
        if self.delimiter == self.enclosure
            || self.escape == Some(self.delimiter)
            || self.escape == Some(self.enclosure)
        {
            return Err(ConfigError(
                "CSV delimiter, enclosure, and escape must be distinct",
            ));
        }
        Ok(())
    }

    pub fn validate_protected(self, bom: Option<Bom>) -> Result<(), ConfigError> {
        if self.escape.is_some() {
            return Err(ConfigError(
                "CSV_ESCAPE must be unset when CSV_ESCAPE_FORMULAS is enabled",
            ));
        }
        if self.enclosure != b'"' || !matches!(self.delimiter, b',' | b';' | b'\t') {
            return Err(ConfigError(
                "Formula-escaped CSV exports require double quotes and a comma, semicolon, or tab delimiter",
            ));
        }
        if !matches!(bom, None | Some(Bom::Utf8)) {
            return Err(ConfigError(
                "Formula-escaped CSV exports support only the UTF-8 BOM",
            ));
        }
        Ok(())
    }

    pub(crate) fn protected(self, bom: Option<Bom>) -> crate::Result<()> {
        self.validate_protected(bom)
            .map_err(|error| CsvError::InvalidArgument(error.0))
    }

    pub fn control(self) -> crate::Result<CsvControl> {
        self.validate()
            .map_err(|error| CsvError::InvalidArgument(error.0))?;
        Ok(CsvControl::default()
            .delimiter([self.delimiter])?
            .enclosure([self.enclosure])?
            .escape(self.escape))
    }
}
