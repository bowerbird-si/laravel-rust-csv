use crate::error::check;
use crate::{Bom, CsvControl, CsvError, CsvStreamReader, LimitKind, Limits, Reader, Result};
use encoding_rs::{DecoderResult, EncoderResult, Encoding};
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

    fn encoding(self) -> Option<&'static Encoding> {
        match self {
            Self::Unicode(Bom::Utf8) => Some(encoding_rs::UTF_8),
            Self::Unicode(Bom::Utf16Le) => Some(encoding_rs::UTF_16LE),
            Self::Unicode(Bom::Utf16Be) => Some(encoding_rs::UTF_16BE),
            Self::Other(encoding) => Some(encoding),
            _ => None,
        }
    }
}

struct EncodedOutput {
    charset: Charset,
    encoder: Option<encoding_rs::Encoder>,
    bytes: Vec<u8>,
    limit: usize,
}

impl EncodedOutput {
    fn new(charset: Charset, limit: usize) -> Self {
        Self {
            charset,
            encoder: match charset {
                Charset::Other(encoding) => Some(encoding.new_encoder()),
                _ => None,
            },
            bytes: Vec::new(),
            limit,
        }
    }

    fn extend(&mut self, bytes: &[u8]) -> Result<()> {
        check(
            LimitKind::OutputBytes,
            self.limit,
            self.bytes.len().saturating_add(bytes.len()),
        )?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn text(&mut self, mut text: &str, last: bool) -> Result<()> {
        match self.charset {
            Charset::Unicode(Bom::Utf8) => self.extend(text.as_bytes()),
            Charset::Other(_) => {
                let mut scratch = [0; 8192];
                loop {
                    let encoder = self.encoder.as_mut().ok_or(CsvError::Encoding)?;
                    let (result, read, written) =
                        encoder.encode_from_utf8_without_replacement(text, &mut scratch, last);
                    self.extend(&scratch[..written])?;
                    match result {
                        EncoderResult::InputEmpty => return Ok(()),
                        EncoderResult::OutputFull => text = &text[read..],
                        EncoderResult::Unmappable(_) => return Err(CsvError::Encoding),
                    }
                }
            }
            _ => {
                for ch in text.chars() {
                    self.character(ch)?;
                }
                Ok(())
            }
        }
    }

    fn character(&mut self, ch: char) -> Result<()> {
        match self.charset {
            Charset::Unicode(bom @ (Bom::Utf16Le | Bom::Utf16Be)) => {
                for &mut unit in ch.encode_utf16(&mut [0; 2]) {
                    let bytes = if bom == Bom::Utf16Le {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    };
                    self.extend(&bytes)?;
                }
                Ok(())
            }
            Charset::Unicode(Bom::Utf32Le) => self.extend(&(ch as u32).to_le_bytes()),
            Charset::Unicode(Bom::Utf32Be) => self.extend(&(ch as u32).to_be_bytes()),
            Charset::Latin1 => self.extend(&[u8::try_from(ch as u32).map_err(|_| CsvError::Encoding)?]),
            _ => Err(CsvError::Encoding),
        }
    }
}

fn read_chunk(input: &mut impl Read, chunk: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < chunk.len() {
        match input.read(&mut chunk[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(filled)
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
        self.convert_stream_with_limits(bytes, Limits::default(), false)
    }

    /// Converts bytes and uses a detected BOM as PHP's `CharsetConverter::addBOMSkippingTo` would.
    pub fn convert_skipping_bom(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        self.convert_skipping_bom_with_limits(bytes, Limits::default())
    }

    /// Converts BOM-selected input with explicit input and output limits.
    ///
    /// For example, use `Limits::strict()` with PHP's `CharsetConverter::addBOMSkippingTo`
    /// equivalent when converting an upload.
    pub fn convert_skipping_bom_with_limits(&self, bytes: &[u8], limits: Limits) -> Result<Vec<u8>> {
        self.convert_stream_with_limits(bytes, limits, true)
    }

    /// Converts a bounded input stream like PHP's `CharsetConverter::addTo`.
    ///
    /// Pass `Limits::default()` for the default input and output byte budgets.
    pub fn convert_stream(&self, input: impl Read, limits: Limits, skip_bom: bool) -> Result<Vec<u8>> {
        self.convert_stream_with_limits(input, limits, skip_bom)
    }

    /// Applies explicit input and output limits while converting a stream in fixed-size chunks.
    ///
    /// For example, call this PHP `CharsetConverter::addTo` equivalent with
    /// `Limits::strict().with_max_output_bytes(4096)` to cap converted output at 4 KiB.
    pub fn convert_stream_with_limits(
        &self,
        input: impl Read,
        limits: Limits,
        skip_bom: bool,
    ) -> Result<Vec<u8>> {
        let mut input = input.take(limits.max_input_bytes.saturating_add(1) as u64);
        let mut chunk = [0; 8192];
        let first = read_chunk(&mut input, &mut chunk)?;
        check(LimitKind::InputBytes, limits.max_input_bytes, first)?;
        let bom = skip_bom
            .then(|| Bom::try_from_sequence(&chunk[..first]))
            .flatten();
        let charset = bom.map_or(self.input, Charset::Unicode);
        let mut decoder = charset.encoding().map(Encoding::new_decoder_without_bom_handling);
        let mut output = EncodedOutput::new(self.output, limits.max_output_bytes);
        let mut scratch = [0; 8192];
        let mut decoded = String::new();
        let mut start = bom.map_or(0, Bom::len);
        let mut read = first;
        let mut total = first;
        loop {
            let last = read < chunk.len();
            let mut bytes = &chunk[start..read];
            if let Some(decoder) = &mut decoder {
                loop {
                    let (result, consumed, written) =
                        decoder.decode_to_utf8_without_replacement(bytes, &mut scratch, last);
                    let text = std::str::from_utf8(&scratch[..written]).map_err(|_| CsvError::Encoding)?;
                    output.text(text, last && result == DecoderResult::InputEmpty)?;
                    match result {
                        DecoderResult::InputEmpty => break,
                        DecoderResult::OutputFull => bytes = &bytes[consumed..],
                        DecoderResult::Malformed(..) => return Err(CsvError::Encoding),
                    }
                }
            } else {
                decoded.clear();
                match charset {
                    Charset::Latin1 => decoded.extend(bytes.iter().copied().map(char::from)),
                    Charset::Unicode(bom) => {
                        // Chunk length and either UTF-32 BOM length are multiples of four.
                        let (units, remainder) = bytes.as_chunks::<4>();
                        for &unit in units {
                            let cp = if bom == Bom::Utf32Le {
                                u32::from_le_bytes(unit)
                            } else {
                                u32::from_be_bytes(unit)
                            };
                            decoded.push(char::from_u32(cp).ok_or(CsvError::Encoding)?);
                        }
                        if !remainder.is_empty() {
                            return Err(CsvError::Encoding);
                        }
                    }
                    Charset::Other(_) => return Err(CsvError::Encoding),
                }
                output.text(&decoded, last)?;
            }
            if last {
                return Ok(output.bytes);
            }
            start = 0;
            read = read_chunk(&mut input, &mut chunk)?;
            total = total.saturating_add(read);
            check(LimitKind::InputBytes, limits.max_input_bytes, total)?;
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
            if result.contains_key(&delimiter) {
                continue;
            }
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
