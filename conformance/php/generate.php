<?php

// Runs every case in ../cases through league/csv 9.31.1 and writes ../fixtures/<group>.json
// with a provenance header.

declare(strict_types=1);

require __DIR__ . '/vendor/autoload.php';

use League\Csv\Bom;
use League\Csv\Buffer;
use League\Csv\CharsetConverter;
use League\Csv\ColumnConsistency;
use League\Csv\EscapeFormula;
use League\Csv\FragmentFinder;
use League\Csv\FragmentNotFound;
use League\Csv\HTMLConverter;
use League\Csv\HttpHeaders;
use League\Csv\Info;
use League\Csv\JsonConverter;
use League\Csv\JsonFormat;
use League\Csv\Quoting;
use League\Csv\Query\Constraint\Comparison;
use League\Csv\Reader;
use League\Csv\Statement;
use League\Csv\SwapDelimiter;
use League\Csv\Writer;
use League\Csv\XMLConverter;

$casesDir = dirname(__DIR__) . '/cases';
$outDir = dirname(__DIR__) . '/fixtures';
@mkdir($outDir, 0o755, true);

$installed = json_decode((string) file_get_contents(__DIR__ . '/vendor/composer/installed.json'), true, flags: JSON_THROW_ON_ERROR);
$versions = [];
foreach ($installed['packages'] ?? $installed as $package) {
    $versions[$package['name']] = $package['version'];
}
ksort($versions);

$files = glob($casesDir . '/*.json') ?: [];
sort($files);

foreach ($files as $file) {
    $group = basename($file, '.json');
    $cases = json_decode((string) file_get_contents($file), true, flags: JSON_THROW_ON_ERROR);
    $out = [];
    foreach ($cases['cases'] as $case) {
        $out[] = ['id' => $case['id'], 'out' => dispatch($case)];
    }
    $fixture = [
        'generated_by' => [
            'generator' => 'conformance/php/generate.php',
            'php' => PHP_VERSION,
            'packages' => $versions,
        ],
        'group' => $group,
        'cases' => $out,
    ];
    file_put_contents(
        "$outDir/$group.json",
        json_encode($fixture, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n"
    );
}

/** @param array<string, mixed> $case */
function decodeInput(array $case): string
{
    if (isset($case['input_b64'])) {
        $decoded = base64_decode((string) $case['input_b64'], true);
        if (false === $decoded) {
            throw new RuntimeException('Invalid base64 input in case ' . $case['id']);
        }

        return $decoded;
    }

    return (string) ($case['input'] ?? '');
}

/** @param array<string, mixed> $case */
function configureReader(array $case): Reader
{
    $reader = Reader::fromString(decodeInput($case));
    if (isset($case['delimiter'])) {
        $reader->setDelimiter((string) $case['delimiter']);
    }
    if (isset($case['enclosure'])) {
        $reader->setEnclosure((string) $case['enclosure']);
    }
    if (array_key_exists('escape', $case)) {
        $reader->setEscape((string) $case['escape']);
    }
    if (!empty($case['include_empty_records'])) {
        $reader->includeEmptyRecords();
    } elseif (array_key_exists('include_empty_records', $case) && false === $case['include_empty_records']) {
        $reader->skipEmptyRecords();
    }
    if (!empty($case['include_input_bom'])) {
        $reader->includeInputBOM();
    }
    if (array_key_exists('header_offset', $case)) {
        $reader->setHeaderOffset($case['header_offset']);
    }
    if (isset($case['output_bom'])) {
        $bom = Bom::fromEncoding((string) $case['output_bom']);
        $reader->setOutputBOM($bom);
    }

    return $reader;
}

/** @return array<int, array<string, mixed>> */
function normalizeRecords(iterable $records): array
{
    $rows = [];
    foreach ($records as $offset => $record) {
        $isAssoc = !array_is_list($record);
        $entry = [
            'offset' => $offset,
        ];
        if ($isAssoc) {
            $pairs = [];
            foreach ($record as $k => $v) {
                $pairs[] = [(string) $k, $v];
            }
            $entry['fields_assoc'] = $pairs;
        } else {
            $entry['fields'] = array_values($record);
        }
        $rows[] = $entry;
    }

    return $rows;
}

function errorClass(Throwable $e): string
{
    $full = $e::class;
    $pos = strrpos($full, '\\');

    return false === $pos ? $full : substr($full, $pos + 1);
}

/** @param array<string, mixed> $case */
function dispatch(array $case): mixed
{
    try {
        return match ($case['fn']) {
            'reader.records' => handleReaderRecords($case),
            'reader.accessors' => handleReaderAccessors($case),
            'reader.transform' => handleReaderTransform($case),
            'reader.to_string' => handleReaderToString($case),
            'writer.write' => handleWriterWrite($case),
            'statement.process' => handleStatementProcess($case),
            'comparison.from_operator' => handleComparisonFromOperator($case),
            'bom.detect' => handleBomDetect($case),
            'bom.encoding' => handleBomEncoding($case),
            'info.delimiter_stats' => handleInfoDelimiterStats($case),
            'charset.convert' => handleCharsetConvert($case),
            'swap_delimiter.read' => handleSwapDelimiterRead($case),
            'escape_formula.escape' => handleEscapeFormula($case, false),
            'escape_formula.unescape' => handleEscapeFormula($case, true),
            'http_headers.download' => handleHttpHeadersDownload($case),
            'fragment.find' => handleFragmentFind($case),
            'html.convert' => handleHtmlConvert($case),
            'json.convert' => handleJsonConvert($case),
            'xml.convert' => handleXmlConvert($case),
            'buffer.ops' => handleBufferOps($case),
            default => throw new InvalidArgumentException('unknown fn ' . $case['fn']),
        };
    } catch (Throwable $e) {
        return [
            'error' => errorClass($e),
            'message' => $e->getMessage(),
        ];
    }
}

/** @param array<string, mixed> $case */
function handleReaderRecords(array $case): array
{
    $reader = configureReader($case);
    $customHeader = $case['custom_header'] ?? [];
    $header = $reader->getHeader();
    $records = normalizeRecords($reader->getRecords($customHeader));

    return [
        'header' => $header,
        'records' => $records,
        'count' => count($records),
        'input_bom_b64' => base64_encode($reader->getInputBOM()),
    ];
}

/** @param array<string, mixed> $case */
function handleReaderAccessors(array $case): array
{
    $reader = configureReader($case);
    $op = (string) $case['op'];

    return match ($op) {
        'first' => ['record' => $reader->first($case['custom_header'] ?? [])],
        'last' => ['record' => $reader->last($case['custom_header'] ?? [])],
        'nth' => ['record' => $reader->nth((int) $case['nth'], $case['custom_header'] ?? [])],
        'value' => ['value' => $reader->value($case['column'] ?? 0)],
        'count' => ['count' => count($reader)],
        'fetch_column' => [
            'values' => array_map(
                static fn ($k, $v) => [$k, $v],
                array_keys(iterator_to_array($reader->fetchColumn($case['column'] ?? 0))),
                array_values(iterator_to_array($reader->fetchColumn($case['column'] ?? 0)))
            ),
        ],
        'fetch_pairs' => [
            'pairs' => (static function () use ($reader, $case): array {
                $pairs = [];
                foreach ($reader->fetchPairs($case['key_column'] ?? 0, $case['value_column'] ?? 1) as $k => $v) {
                    $pairs[] = [$k, $v];
                }

                return $pairs;
            })(),
        ],
        'chunk_by' => [
            'chunks' => array_map(
                static fn ($chunk) => normalizeRecords($chunk->getRecords()),
                iterator_to_array($reader->chunkBy((int) $case['chunk_size']), false)
            ),
        ],
        default => throw new InvalidArgumentException("unknown accessor op $op"),
    };
}

/** @param array<string, mixed> $case */
function handleReaderTransform(array $case): array
{
    $reader = configureReader($case);
    $op = (string) $case['op'];
    $result = match ($op) {
        'map_header' => $reader->mapHeader($case['headers']),
        'select' => $reader->select(...$case['columns']),
        'select_all_except' => $reader->selectAllExcept(...$case['columns']),
        'slice' => $reader->slice((int) $case['offset'], (int) ($case['length'] ?? -1)),
        default => throw new InvalidArgumentException("unknown transform op $op"),
    };

    return [
        'header' => $result->getHeader(),
        'records' => normalizeRecords($result->getRecords()),
    ];
}

/** @param array<string, mixed> $case */
function handleReaderToString(array $case): array
{
    $reader = configureReader($case);
    $raw = $reader->toString();
    $chunks = [];
    if (isset($case['chunk_size'])) {
        foreach ($reader->chunk((int) $case['chunk_size']) as $chunk) {
            $chunks[] = base64_encode($chunk);
        }
    }

    return [
        'output_b64' => base64_encode($raw),
        'input_bom_b64' => base64_encode($reader->getInputBOM()),
        'output_bom_b64' => base64_encode($reader->getOutputBOM()),
        'chunks_b64' => $chunks,
    ];
}

/** @param array<string, mixed> $case */
function handleWriterWrite(array $case): array
{
    $writer = Writer::fromString();
    if (isset($case['delimiter'])) {
        $writer->setDelimiter((string) $case['delimiter']);
    }
    if (isset($case['enclosure'])) {
        $writer->setEnclosure((string) $case['enclosure']);
    }
    if (array_key_exists('escape', $case)) {
        $writer->setEscape((string) $case['escape']);
    }
    if (isset($case['end_of_line'])) {
        $writer->setEndOfLine((string) $case['end_of_line']);
    }
    if (isset($case['quoting'])) {
        $quoting = match ($case['quoting']) {
            'minimal' => Quoting::Minimal,
            'all' => Quoting::All,
            'none' => Quoting::None,
            'non_numeric' => Quoting::NonNumeric,
            'escape_only' => Quoting::EscapeOnly,
            default => throw new InvalidArgumentException('unknown quoting ' . $case['quoting']),
        };
        $writer->setQuoting($quoting);
    }
    if (isset($case['output_bom'])) {
        $writer->setOutputBOM(Bom::fromEncoding((string) $case['output_bom']));
    }
    if (array_key_exists('flush_threshold', $case)) {
        $writer->setFlushThreshold($case['flush_threshold']);
    }
    if (array_key_exists('column_consistency', $case)) {
        $writer->addValidator(new ColumnConsistency((int) $case['column_consistency']), 'column_consistency');
    }
    if (!empty($case['trim_formatter'])) {
        $writer->addFormatter(static fn (array $row): array => array_map(
            static fn ($v) => is_string($v) ? trim($v) : $v,
            $row
        ));
    }
    if (!empty($case['escape_formula'])) {
        $ef = new EscapeFormula(
            (string) ($case['escape_formula_char'] ?? "'"),
            $case['escape_formula_special'] ?? []
        );
        $writer->addFormatter($ef->escapeRecord(...));
    }

    $bytes = $writer->insertAll($case['records']);
    $raw = $writer->toString();

    return [
        'bytes' => $bytes,
        'output' => mb_check_encoding($raw, 'UTF-8') ? $raw : null,
        'output_b64' => base64_encode($raw),
    ];
}

/** @param array<string, mixed> $case */
function handleStatementProcess(array $case): array
{
    $reader = configureReader($case);
    $stmt = new Statement();

    foreach ($case['where'] ?? [] as $cond) {
        $join = $cond['join'] ?? 'and';
        $kind = $cond['kind'] ?? 'column';
        $op = (string) $cond['operator'];
        if ('column' === $kind) {
            $col = $cond['column'];
            $val = $cond['value'] ?? null;
            $stmt = match ($join) {
                'and' => $stmt->andWhere($col, $op, $val),
                'or' => $stmt->orWhere($col, $op, $val),
                'not' => $stmt->whereNot($col, $op, $val),
                'xor' => $stmt->xorWhere($col, $op, $val),
                default => throw new InvalidArgumentException("unknown join $join"),
            };
        } elseif ('two_columns' === $kind) {
            $first = $cond['first'];
            $second = $cond['second'];
            $stmt = match ($join) {
                'and' => $stmt->andWhereColumn($first, $op, $second),
                'or' => $stmt->orWhereColumn($first, $op, $second),
                'not' => $stmt->whereNotColumn($first, $op, $second),
                'xor' => $stmt->xorWhereColumn($first, $op, $second),
                default => throw new InvalidArgumentException("unknown join $join"),
            };
        } elseif ('offset' === $kind) {
            $val = $cond['value'] ?? null;
            $stmt = match ($join) {
                'and' => $stmt->andWhereOffset($op, $val),
                'or' => $stmt->orWhereOffset($op, $val),
                'not' => $stmt->whereNotOffset($op, $val),
                'xor' => $stmt->xorWhereOffset($op, $val),
                default => throw new InvalidArgumentException("unknown join $join"),
            };
        }
    }

    foreach ($case['order_by'] ?? [] as $ord) {
        $dir = $ord['direction'] ?? 'asc';
        $col = $ord['column'];
        $stmt = 'desc' === $dir ? $stmt->orderByDesc($col) : $stmt->orderByAsc($col);
    }

    if (isset($case['offset'])) {
        $stmt = $stmt->offset((int) $case['offset']);
    }
    if (isset($case['limit'])) {
        $stmt = $stmt->limit((int) $case['limit']);
    }
    if (isset($case['select'])) {
        $stmt = $stmt->select(...$case['select']);
    }
    if (isset($case['select_all_except'])) {
        $stmt = $stmt->selectAllExcept(...$case['select_all_except']);
    }

    $result = $stmt->process($reader, $case['custom_header'] ?? []);

    return [
        'header' => $result->getHeader(),
        'records' => normalizeRecords($result->getRecords()),
        'count' => count($result),
    ];
}

/** @param array<string, mixed> $case */
function handleComparisonFromOperator(array $case): array
{
    $cmp = Comparison::tryFromOperator((string) $case['operator']);

    return [
        'matched' => $cmp?->name,
        'value' => $cmp?->value,
    ];
}

/** @param array<string, mixed> $case */
function handleBomDetect(array $case): array
{
    $bytes = decodeInput($case);
    $bom = Bom::tryFromSequence($bytes);

    return [
        'bom' => $bom?->name,
        'encoding' => $bom?->encoding(),
        'length' => $bom?->length(),
        'is_utf8' => $bom?->isUtf8(),
        'is_utf16' => $bom?->isUtf16(),
        'is_utf32' => $bom?->isUtf32(),
    ];
}

/** @param array<string, mixed> $case */
function handleBomEncoding(array $case): array
{
    $bom = Bom::tryFromEncoding((string) $case['encoding']);

    return [
        'bom' => $bom?->name,
        'encoding' => $bom?->encoding(),
        'bytes_b64' => null === $bom ? null : base64_encode($bom->value),
        'length' => $bom?->length(),
    ];
}

/** @param array<string, mixed> $case */
function handleInfoDelimiterStats(array $case): array
{
    $reader = configureReader($case);
    $stats = Info::getDelimiterStats($reader, $case['delimiters'], (int) ($case['limit'] ?? 1));

    return ['stats' => $stats];
}

/** @param array<string, mixed> $case */
function handleCharsetConvert(array $case): array
{
    $input = decodeInput($case);
    $inEnc = (string) $case['input_encoding'];
    $outEnc = (string) $case['output_encoding'];

    if (!empty($case['stream_mode'])) {
        $reader = Reader::fromString($input);
        if (!empty($case['skip_bom_filter'])) {
            CharsetConverter::addBOMSkippingTo($reader, $outEnc);
        } else {
            CharsetConverter::addTo($reader, $inEnc, $outEnc);
        }
        if (array_key_exists('header_offset', $case)) {
            $reader->setHeaderOffset($case['header_offset']);
        }

        return [
            'header' => $reader->getHeader(),
            'records' => normalizeRecords($reader->getRecords()),
        ];
    }

    $encoder = (new CharsetConverter())->inputEncoding($inEnc)->outputEncoding($outEnc);
    $converted = [];
    foreach ($case['records'] as $row) {
        $decodedRow = [];
        foreach ($row as $k => $v) {
            $decodedRow[$k] = is_array($v) && isset($v['b64']) ? base64_decode($v['b64'], true) : $v;
        }
        $outRow = $encoder($decodedRow);
        $encodedRow = [];
        foreach ($outRow as $k => $v) {
            $encodedRow[$k] = base64_encode((string) $v);
        }
        $converted[] = $encodedRow;
    }

    return ['records_b64' => $converted];
}

/** @param array<string, mixed> $case */
function handleSwapDelimiterRead(array $case): array
{
    $reader = Reader::fromString(decodeInput($case));
    $reader->setDelimiter((string) ($case['delimiter'] ?? ','));
    SwapDelimiter::addTo($reader, (string) $case['input_delimiter']);

    return [
        'records' => normalizeRecords($reader->getRecords()),
    ];
}

/** @param array<string, mixed> $case */
function handleEscapeFormula(array $case, bool $unescape): array
{
    $escape = (string) ($case['escape'] ?? "'");
    $special = $case['special_chars'] ?? [];
    $ef = new EscapeFormula($escape, $special);
    $record = $case['record'];
    $result = $unescape ? $ef->unescapeRecord($record) : $ef->escapeRecord($record);

    return [
        'escape' => $ef->getEscape(),
        'special_chars' => $ef->getSpecialCharacters(),
        'record' => $result,
    ];
}

/** @param array<string, mixed> $case */
function handleHttpHeadersDownload(array $case): array
{
    // Validate and mirror HttpHeaders::forFileDownload output in CLI by using a helper
    // that runs the exact League\Csv\HttpHeaders validation and captures headers via a
    // php:// subprocess or direct reflection-free check. In CLI php, header() doesn't
    // populate headers_list(), so we invoke HttpHeaders::forFileDownload first to verify
    // validation/exceptions, then capture the exact header algorithm.
    $filename = (string) $case['filename'];
    $contentType = (string) $case['content_type'];

    // Run actual League\Csv\HttpHeaders::forFileDownload to validate all error paths!
    @HttpHeaders::forFileDownload($filename, $contentType);

    if ('' === $filename) {
        return ['headers' => []];
    }

    // Replicate the exact formatting lines from HttpHeaders::forFileDownload (lines 55-69)
    // after validation succeeded, because PHP CLI SAPI discards header() calls.
    $filteredName = (string) filter_var($filename, FILTER_UNSAFE_RAW, FILTER_FLAG_STRIP_LOW | FILTER_FLAG_STRIP_HIGH);
    $fallbackName = str_replace('%', '', $filteredName);
    $disposition = 'attachment; filename="' . str_replace(['\\', '"'], ['\\\\', '\\"'], $fallbackName) . '"';
    if ($filename !== $fallbackName) {
        $disposition .= "; filename*=UTF-8''" . preg_replace_callback(
            pattern: '/[^A-Za-z0-9!#$&+\-.^_`|~]/',
            callback: static fn (array $matches): string => strtolower(rawurlencode($matches[0])),
            subject: $filename
        );
    }

    return [
        'headers' => [
            'content-type' => $contentType,
            'content-transfer-encoding' => 'binary',
            'content-description' => 'File Transfer',
            'content-disposition' => $disposition,
        ],
    ];
}

/** @param array<string, mixed> $case */
function handleFragmentFind(array $case): array
{
    $reader = configureReader($case);
    $finder = new FragmentFinder();
    $mode = (string) ($case['mode'] ?? 'all');
    $expr = (string) $case['expression'];

    if ('first' === $mode) {
        $res = $finder->findFirst($expr, $reader);

        return ['found' => null !== $res ? normalizeRecords($res->getRecords()) : null];
    }

    if ('first_or_fail' === $mode) {
        $res = $finder->findFirstOrFail($expr, $reader);

        return ['found' => normalizeRecords($res->getRecords())];
    }

    $all = [];
    foreach ($finder->findAll($expr, $reader) as $res) {
        $all[] = [
            'header' => $res->getHeader(),
            'records' => normalizeRecords($res->getRecords()),
        ];
    }

    return ['fragments' => $all];
}

/** @param array<string, mixed> $case */
function handleHtmlConvert(array $case): array
{
    $reader = configureReader($case);
    $conv = new HTMLConverter();
    if (isset($case['table_class']) || isset($case['table_id'])) {
        $conv = $conv->table((string) ($case['table_class'] ?? 'table-csv-data'), (string) ($case['table_id'] ?? ''));
    }
    if (isset($case['tr_attr'])) {
        $conv = $conv->tr((string) $case['tr_attr']);
    }
    if (isset($case['td_attr'])) {
        $conv = $conv->td((string) $case['td_attr']);
    }

    $html = $conv->convert($reader, $case['header_record'] ?? [], $case['footer_record'] ?? []);

    return ['html' => $html];
}

/** @param array<string, mixed> $case */
function handleJsonConvert(array $case): array
{
    $reader = configureReader($case);
    $conv = new JsonConverter();
    if (isset($case['format'])) {
        $format = match ($case['format']) {
            'standard' => JsonFormat::Standard,
            'ndjson' => JsonFormat::NdJson,
            'ndjson_header' => JsonFormat::NdJsonHeader,
            'ndjson_header_less' => JsonFormat::NdJsonHeaderLess,
            default => throw new InvalidArgumentException('unknown json format ' . $case['format']),
        };
        $conv = $conv->format($format);
    }
    if (!empty($case['pretty'])) {
        $conv = isset($case['indent_size'])
            ? $conv->withPrettyPrint((int) $case['indent_size'])
            : $conv->withPrettyPrint();
    }
    if (!empty($case['unescaped_slashes'])) {
        $conv = $conv->withUnescapedSlashes();
    }
    if (!empty($case['unescaped_unicode'])) {
        $conv = $conv->withUnescapedUnicode();
    }

    return ['json' => $conv->encode($reader)];
}

/** @param array<string, mixed> $case */
function handleXmlConvert(array $case): array
{
    $reader = configureReader($case);
    $conv = new XMLConverter();
    if (isset($case['root_element'])) {
        $conv = $conv->rootElement((string) $case['root_element']);
    }
    if (isset($case['record_element'])) {
        $conv = $conv->recordElement((string) $case['record_element'], (string) ($case['offset_attr'] ?? ''));
    }
    if (array_key_exists('field_element', $case)) {
        $conv = $conv->fieldElement($case['field_element'], (string) ($case['column_attr'] ?? ''));
    }
    if (isset($case['check_supports_header'])) {
        return ['supports_header' => XMLConverter::supportsHeader($case['check_supports_header'])];
    }

    $doc = new DOMDocument('1.0', 'UTF-8');
    $root = $conv->import($reader, $doc);
    $doc->appendChild($root);

    return ['xml' => (string) $doc->saveXML($root)];
}

/** @param array<string, mixed> $case */
function handleBufferOps(array $case): array
{
    $buffer = new Buffer($case['header'] ?? []);
    if (array_key_exists('column_consistency', $case)) {
        $buffer->addValidator(new ColumnConsistency((int) $case['column_consistency']), 'column_consistency');
    }
    foreach ($case['ops'] as $op) {
        match ($op['op']) {
            'insert' => $buffer->insert(...$op['records']),
            'update' => $buffer->update(
                static fn (array $row, int $offset): bool => $offset === (int) $op['offset'],
                $op['record']
            ),
            'delete' => $buffer->delete(
                static fn (array $row, int $offset): bool => in_array($offset, $op['offsets'], true)
            ),
            'truncate' => $buffer->truncate(),
            default => throw new InvalidArgumentException('unknown buffer op ' . $op['op']),
        };
    }

    return [
        'header' => $buffer->getHeader(),
        'count' => $buffer->recordCount(),
        'is_empty' => $buffer->isEmpty(),
        'records' => normalizeRecords($buffer->getRecords()),
    ];
}
