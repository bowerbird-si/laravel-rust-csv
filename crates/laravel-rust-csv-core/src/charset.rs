use crate::error::check;
use crate::{Bom, CsvControl, CsvError, CsvStreamReader, LimitKind, Limits, Reader, Result};
use encoding_rs::Encoding;
use std::collections::BTreeMap;
use std::io::{BufRead, Read};

#[derive(Clone, Copy)]
enum Charset {
    Unicode(Bom),
    Latin1,
    Other(&'static Encoding),
}

impl Charset {
    fn resolve(label: &str) -> Result<Self> {
        if let Some(bom) = Bom::try_from_encoding(label) {
            return Ok(Self::Unicode(bom));
        }
        let label = label.trim().to_ascii_lowercase();
        if matches!(
            label.as_str(),
            "iso-8859-1" | "iso8859-1" | "latin1" | "latin-1" | "iso_8859-1"
        ) {
            return Ok(Self::Latin1);
        }
        match Encoding::for_label_no_replacement(label.as_bytes()).ok_or(CsvError::Encoding)? {
            encoding if encoding == encoding_rs::UTF_16LE => Ok(Self::Unicode(Bom::Utf16Le)),
            encoding if encoding == encoding_rs::UTF_16BE => Ok(Self::Unicode(Bom::Utf16Be)),
            encoding => Ok(Self::Other(encoding)),
        }
    }

    fn decode(self, bytes: &[u8]) -> Result<String> {
        match self {
            Self::Unicode(Bom::Utf8) => std::str::from_utf8(bytes)
                .map(str::to_owned)
                .map_err(|_| CsvError::Encoding),
            Self::Unicode(bom @ (Bom::Utf16Le | Bom::Utf16Be)) => {
                let (units, remainder) = bytes.as_chunks::<2>();
                if !remainder.is_empty() {
                    return Err(CsvError::Encoding);
                }
                char::decode_utf16(units.iter().map(|&unit| {
                    if bom == Bom::Utf16Le {
                        u16::from_le_bytes(unit)
                    } else {
                        u16::from_be_bytes(unit)
                    }
                }))
                .map(|ch| ch.map_err(|_| CsvError::Encoding))
                .collect()
            }
            Self::Unicode(bom @ (Bom::Utf32Le | Bom::Utf32Be)) => {
                let (units, remainder) = bytes.as_chunks::<4>();
                if !remainder.is_empty() {
                    return Err(CsvError::Encoding);
                }
                units
                    .iter()
                    .map(|&unit| {
                        let cp = if bom == Bom::Utf32Le {
                            u32::from_le_bytes(unit)
                        } else {
                            u32::from_be_bytes(unit)
                        };
                        char::from_u32(cp).ok_or(CsvError::Encoding)
                    })
                    .collect()
            }
            Self::Latin1 => Ok(bytes.iter().copied().map(char::from).collect()),
            Self::Other(encoding) => encoding
                .decode_without_bom_handling_and_without_replacement(bytes)
                .map(std::borrow::Cow::into_owned)
                .ok_or(CsvError::Encoding),
        }
    }

    fn encode(self, text: String) -> Result<Vec<u8>> {
        match self {
            Self::Unicode(Bom::Utf8) => Ok(text.into_bytes()),
            Self::Unicode(bom @ (Bom::Utf16Le | Bom::Utf16Be)) => Ok(text
                .encode_utf16()
                .flat_map(|u| {
                    if bom == Bom::Utf16Le {
                        u.to_le_bytes()
                    } else {
                        u.to_be_bytes()
                    }
                })
                .collect()),
            Self::Unicode(bom @ (Bom::Utf32Le | Bom::Utf32Be)) => Ok(text
                .chars()
                .flat_map(|ch| {
                    if bom == Bom::Utf32Le {
                        (ch as u32).to_le_bytes()
                    } else {
                        (ch as u32).to_be_bytes()
                    }
                })
                .collect()),
            Self::Latin1 => text
                .chars()
                .map(|ch| u8::try_from(ch as u32).map_err(|_| CsvError::Encoding))
                .collect(),
            Self::Other(encoding) => {
                let (bytes, _, had_errors) = encoding.encode(&text);
                if had_errors {
                    return Err(CsvError::Encoding);
                }
                Ok(bytes.into_owned())
            }
        }
    }
}

/// A byte transcoder equivalent to PHP's `CharsetConverter`.
///
/// `CharsetConverter::new("ISO-8859-1", "UTF-8")?` decodes Latin-1 input.
#[derive(Clone, Copy)]
pub struct CharsetConverter {
    input: Charset,
    output: Charset,
}

impl CharsetConverter {
    /// Selects PHP's `CharsetConverter::inputEncoding` and `outputEncoding`.
    pub fn new(input: &str, output: &str) -> Result<Self> {
        Ok(Self {
            input: Charset::resolve(input)?,
            output: Charset::resolve(output)?,
        })
    }

    /// Converts the bytes of a PHP `CharsetConverter` cell without changing its BOM policy.
    pub fn convert(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        self.output.encode(self.input.decode(bytes)?)
    }

    /// Converts bytes and uses a detected BOM as PHP's `CharsetConverter::addBOMSkippingTo` would.
    pub fn convert_skipping_bom(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        match Bom::try_from_sequence(bytes) {
            Some(bom) => self
                .output
                .encode(Charset::Unicode(bom).decode(&bytes[bom.len()..])?),
            None => self.convert(bytes),
        }
    }

    /// Converts a bounded input stream like PHP's `CharsetConverter::addTo`.
    ///
    /// This helper materializes the transcoded document, bounded by the input limit.
    pub fn convert_stream(&self, input: impl Read, limits: Limits, skip_bom: bool) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        input
            .take(limits.max_input_bytes.saturating_add(1) as u64)
            .read_to_end(&mut bytes)?;
        check(LimitKind::InputBytes, limits.max_input_bytes, bytes.len())?;
        if skip_bom {
            self.convert_skipping_bom(&bytes)
        } else {
            self.convert(&bytes)
        }
    }

    /// Converts each cell like PHP's `CharsetConverter::__invoke`.
    pub fn convert_record<B: AsRef<[u8]>>(&self, fields: &[B]) -> Result<Vec<Vec<u8>>> {
        fields.iter().map(|field| self.convert(field.as_ref())).collect()
    }
}

/// CSV statistics equivalent to PHP's `Info`.
pub struct Info;

impl Info {
    /// Scores delimiter candidates like PHP's `Info::getDelimiterStats`.
    pub fn delimiter_stats(
        reader: &Reader<'_>,
        delimiters: &[u8],
        limit: isize,
    ) -> Result<BTreeMap<u8, usize>> {
        let limit = match limit {
            -1 => usize::MAX,
            limit => usize::try_from(limit)
                .map_err(|_| CsvError::InvalidArgument("CSV statistics limit must be at least -1"))?,
        };
        let mut result = BTreeMap::new();
        for &delimiter in delimiters {
            let control = reader.controls().delimiter([delimiter])?;
            let parser = CsvStreamReader::with_options(
                reader.reopen()?,
                control,
                reader.bounds(),
                reader.includes_bom(),
            );
            let mut count = 0usize;
            let mut scored = 0;
            if limit != 0 {
                for row in parser {
                    let columns = row?.as_slice().len();
                    if columns == 0 && !reader.includes_empty() {
                        continue;
                    }
                    if columns > 1 {
                        count = count.saturating_add(columns + 1);
                    }
                    scored += 1;
                    if scored == limit {
                        break;
                    }
                }
            }
            result.insert(delimiter, count);
        }
        Ok(result)
    }
}

/// Alternate delimiter translation equivalent to PHP's `SwapDelimiter`.
pub struct SwapDelimiter;

impl SwapDelimiter {
    /// Replaces a delimiter byte sequence as PHP's `SwapDelimiter::addTo` does.
    pub fn replace(bytes: &[u8], from: &[u8], to: &[u8]) -> Result<Vec<u8>> {
        if from.is_empty() || to.is_empty() {
            return Err(CsvError::InvalidArgument(
                "CSV delimiter sequences must not be empty",
            ));
        }
        {
            let mut result = Vec::new();
            let mut remaining = bytes;
            while let Some(index) = remaining.windows(from.len()).position(|window| window == from) {
                result.extend_from_slice(&remaining[..index]);
                result.extend_from_slice(to);
                remaining = &remaining[index + from.len()..];
            }
            result.extend_from_slice(remaining);
            Ok(result)
        }
    }

    /// Builds a bounded reader using PHP's `SwapDelimiter::addTo` translation.
    pub fn reader(
        input: impl BufRead,
        input_delimiter: &[u8],
        control: CsvControl,
        limits: Limits,
    ) -> Result<Reader<'static>> {
        let mut bytes = Vec::new();
        input
            .take(limits.max_input_bytes.saturating_add(1) as u64)
            .read_to_end(&mut bytes)?;
        check(LimitKind::InputBytes, limits.max_input_bytes, bytes.len())?;
        let bytes = Self::replace(&bytes, input_delimiter, &[control.delimiter_byte()])?;
        Ok(Reader::from_bytes(bytes).control(control).limits(limits))
    }

    /// Translates written CSV bytes as PHP's `SwapDelimiter::addTo` write filter does.
    pub fn output(bytes: &[u8], delimiter: u8, output_delimiter: &[u8]) -> Result<Vec<u8>> {
        Self::replace(bytes, &[delimiter], output_delimiter)
    }
}
