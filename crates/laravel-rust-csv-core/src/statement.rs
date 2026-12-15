use crate::error::check;
use crate::record::{Keys, MaterializedBudget, key_bytes, numeric_key_len, record_bytes};
use crate::{CsvError, LimitKind, Limits, Reader, Record, Result};
use regex::{Regex, RegexBuilder};
use std::cmp::Ordering;
use std::collections::HashSet;

/// A name or position accepted by PHP's `Query\Row::value`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColumnRef {
    /// Positional column. Negative indexes count backward from the end.
    Index(isize),
    /// Header column name.
    Name(String),
}

impl From<isize> for ColumnRef {
    fn from(index: isize) -> Self {
        Self::Index(index)
    }
}
impl From<&str> for ColumnRef {
    fn from(name: &str) -> Self {
        Self::Name(name.to_owned())
    }
}
impl From<String> for ColumnRef {
    fn from(name: String) -> Self {
        Self::Name(name)
    }
}

impl ColumnRef {
    fn resolve(&self, keys: &[String], width: usize) -> Option<usize> {
        match self {
            Self::Index(index) if *index < 0 => width.checked_sub(index.unsigned_abs()),
            Self::Index(index) => usize::try_from(*index).ok(),
            Self::Name(name) => keys.iter().position(|key| key == name),
        }
    }

    pub(crate) fn position(&self, row: &Record) -> Option<usize> {
        self.resolve(row.keys(), row.as_slice().len())
            .filter(|index| *index < row.as_slice().len())
    }

    pub(crate) fn get<'a>(&self, row: &'a Record) -> Option<&'a str> {
        row.get(self.position(row)?)
    }

    pub(crate) fn validate_fetch(&self, keys: &[String]) -> Result<()> {
        let valid = match self {
            Self::Name(name) => keys.contains(name),
            Self::Index(index) => *index >= 0 && (keys.is_empty() || (*index as usize) < keys.len()),
        };
        if !valid {
            return Err(CsvError::InvalidArgument("CSV column does not exist"));
        }
        Ok(())
    }

    fn operand<'a>(&self, row: &'a Record) -> Result<Operand<'a>> {
        let index = self.position(row).ok_or(CsvError::Query)?;
        Ok(row.get(index).map_or(Operand::Null, Operand::Text))
    }
}

/// A reference operand for PHP's `Query\Constraint\Comparison`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    /// A string value.
    String(String),
    /// A signed integer.
    Int(i64),
    /// A floating-point value.
    Float(f64),
    /// A missing value.
    Null,
    /// An ordered list for membership or inclusive range comparisons.
    List(Vec<Value>),
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Operand<'a> {
    Text(&'a str),
    Int(i64),
    Float(f64),
    Null,
    List(&'a [Value]),
}

impl<'a> From<&'a Value> for Operand<'a> {
    fn from(value: &'a Value) -> Self {
        match value {
            Value::String(value) => Self::Text(value),
            Value::Int(value) => Self::Int(*value),
            Value::Float(value) => Self::Float(*value),
            Value::Null => Self::Null,
            Value::List(value) => Self::List(value),
        }
    }
}

impl<'a> Operand<'a> {
    fn number(self) -> Option<Number> {
        match self {
            Self::Int(n) => Some(Number::Int(n)),
            Self::Float(n) => Some(Number::Float(n)),
            Self::Text(s) => {
                let s = s.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
                if !s.bytes().any(|b| b.is_ascii_digit()) {
                    return None;
                }
                s.parse()
                    .ok()
                    .map(Number::Int)
                    .or_else(|| s.parse().ok().map(Number::Float))
            }
            _ => None,
        }
    }

    fn text(self) -> std::borrow::Cow<'a, str> {
        use std::borrow::Cow::{Borrowed, Owned};
        match self {
            Self::Text(s) => Borrowed(s),
            Self::Int(n) => Owned(n.to_string()),
            Self::Float(n) => Owned(n.to_string()),
            Self::Null | Self::List(_) => Borrowed(""),
        }
    }

    fn cmp(self, other: Self) -> Ordering {
        if let (Some(left), Some(right)) = (self.number(), other.number()) {
            return left.cmp(right);
        }
        match (self, other) {
            (Self::List(a), Self::List(b)) => a.len().cmp(&b.len()).then_with(|| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| Self::from(a).cmp(Self::from(b)))
                    .find(|ordering| !ordering.is_eq())
                    .unwrap_or(Ordering::Equal)
            }),
            (Self::List(_), _) => Ordering::Greater,
            (_, Self::List(_)) => Ordering::Less,
            _ => self.text().cmp(&other.text()),
        }
    }
}

enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    fn cmp(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (Self::Int(a), Self::Float(b)) => (a as f64).total_cmp(&b),
            (Self::Float(a), Self::Int(b)) => a.total_cmp(&(b as f64)),
            (Self::Float(a), Self::Float(b)) => a.total_cmp(&b),
        }
    }
}

macro_rules! comparisons {
    ($($(#[$attr:meta])* $variant:ident => $op:literal $(| $alias:literal)*),* $(,)?) => {
        /// Operators equivalent to PHP's `Query\Constraint\Comparison`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[non_exhaustive]
        pub enum Comparison { $($(#[$attr])* $variant),* }

        impl Comparison {
            /// Resolves operator aliases like PHP's `Comparison::tryFromOperator`.
            pub fn try_from_operator(operator: &str) -> Option<Self> {
                match operator.trim().to_ascii_uppercase().as_str() {
                    $($op $(| $alias)* => Some(Self::$variant),)*
                    _ => None,
                }
            }

            /// Resolves a required operator like PHP's `Comparison::fromOperator`.
            pub fn from_operator(operator: &str) -> Result<Self> {
                Self::try_from_operator(operator).ok_or(CsvError::Query)
            }

            /// Returns the string backing PHP's `Comparison` enum.
            pub const fn operator(self) -> &'static str {
                match self { $(Self::$variant => $op),* }
            }
        }
    };
}

comparisons! {
    /// PHP `Comparison::Equals`.
    Equals => "=" | "EQ" | "IS" | "EQUAL" | "EQUALS",
    /// PHP `Comparison::NotEquals`.
    NotEquals => "!=" | "<>" | "NEQ" | "IS NOT" | "NOT EQUAL",
    /// PHP `Comparison::GreaterThan`.
    GreaterThan => ">" | "GT" | "GREATER THAN",
    /// PHP `Comparison::GreaterThanOrEqual`.
    GreaterThanOrEqual => ">=" | "GTE" | "GREATER THAN OR EQUAL",
    /// PHP `Comparison::LesserThan`.
    LesserThan => "<" | "LT" | "LESSER THAN",
    /// PHP `Comparison::LesserThanOrEqual`.
    LesserThanOrEqual => "<=" | "LTE" | "LESSER THAN OR EQUAL",
    /// PHP `Comparison::Between`.
    Between => "BETWEEN",
    /// PHP `Comparison::NotBetween`.
    NotBetween => "NBETWEEN" | "NOT_BETWEEN" | "NOT BETWEEN",
    /// PHP `Comparison::Regexp`.
    Regexp => "REGEXP",
    /// PHP `Comparison::NotRegexp`.
    NotRegexp => "NREGEXP" | "NOT_REGEXP" | "NOT REGEXP",
    /// PHP `Comparison::In`.
    In => "IN",
    /// PHP `Comparison::NotIn`.
    NotIn => "NIN" | "NOT_IN" | "NOT IN",
    /// PHP `Comparison::Contains`.
    Contains => "CONTAINS",
    /// PHP `Comparison::NotContain`.
    NotContain => "NCONTAIN" | "NOT_CONTAIN" | "NOT CONTAIN" | "DOES_NOT_CONTAIN" | "DOES NOT CONTAIN",
    /// PHP `Comparison::StartsWith`.
    StartsWith => "STARTS_WITH" | "STARTS WITH" | "START WITH",
    /// PHP `Comparison::EndsWith`.
    EndsWith => "ENDS_WITH" | "ENDS WITH" | "END WITH",
}

impl Comparison {
    /// Compares operands like PHP's `Comparison::compare`, with bounded regex compilation.
    pub fn compare(self, subject: &Value, reference: &Value, limits: Limits) -> Result<bool> {
        let regex = self.prepare(reference.into(), limits)?;
        self.matches(subject.into(), reference.into(), regex.as_ref())
    }

    fn prepare(self, reference: Operand<'_>, limits: Limits) -> Result<Option<Regex>> {
        match (self, reference) {
            (Self::Between | Self::NotBetween, Operand::List([_, _])) => Ok(None),
            (Self::In | Self::NotIn, Operand::List(_)) => Ok(None),
            (Self::Regexp | Self::NotRegexp, Operand::Text(s)) if !s.is_empty() => {
                build_regex(s, limits).map(Some)
            }
            (Self::Contains | Self::NotContain | Self::StartsWith | Self::EndsWith, Operand::Text(s))
                if !s.is_empty() =>
            {
                Ok(None)
            }
            (
                Self::Between
                | Self::NotBetween
                | Self::In
                | Self::NotIn
                | Self::Regexp
                | Self::NotRegexp
                | Self::Contains
                | Self::NotContain
                | Self::StartsWith
                | Self::EndsWith,
                _,
            ) => Err(CsvError::Query),
            _ => Ok(None),
        }
    }

    fn matches(self, lhs: Operand<'_>, rhs: Operand<'_>, regex: Option<&Regex>) -> Result<bool> {
        use Comparison::*;
        Ok(match (self, lhs, rhs) {
            (Equals, _, _) => lhs == rhs,
            (NotEquals, _, _) => lhs != rhs,
            (GreaterThan, _, _) => lhs.cmp(rhs).is_gt(),
            (GreaterThanOrEqual, _, _) => lhs.cmp(rhs).is_ge(),
            (LesserThan, _, _) => lhs.cmp(rhs).is_lt(),
            (LesserThanOrEqual, _, _) => lhs.cmp(rhs).is_le(),
            (Between | NotBetween, _, Operand::List([min, max])) => {
                (lhs.cmp(min.into()).is_ge() && lhs.cmp(max.into()).is_le()) == (self == Between)
            }
            (In | NotIn, _, Operand::List(list)) => {
                list.iter().any(|v| Operand::from(v) == lhs) == (self == In)
            }
            (Regexp | NotRegexp, Operand::Text(s), _) => {
                regex.ok_or(CsvError::Query)?.is_match(s) == (self == Regexp)
            }
            (Contains, Operand::Text(a), Operand::Text(b)) => a.contains(b),
            (NotContain, Operand::Text(a), Operand::Text(b)) => !a.contains(b),
            (StartsWith, Operand::Text(a), Operand::Text(b)) => a.starts_with(b),
            (EndsWith, Operand::Text(a), Operand::Text(b)) => a.ends_with(b),
            (Regexp | NotRegexp | Contains | NotContain | StartsWith | EndsWith, _, _) => false,
            _ => return Err(CsvError::Query),
        })
    }
}

fn build_regex(pattern: &str, limits: Limits) -> Result<Regex> {
    let maximum = limits.max_regex_size_bytes;
    check(LimitKind::RegexSizeBytes, maximum, pattern.len())?;
    let (body, flags) = if let Some(open) = pattern
        .chars()
        .next()
        .filter(|ch| ch.is_ascii_punctuation() && *ch != '\\')
    {
        let close = match open {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            '<' => '>',
            other => other,
        };
        let rest = &pattern[open.len_utf8()..];
        rest.rsplit_once(close).ok_or(CsvError::Query)?
    } else {
        return Err(CsvError::Query);
    };
    if flags.bytes().any(|b| !b"imsu".contains(&b)) {
        return Err(CsvError::Query);
    }
    RegexBuilder::new(body)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .unicode(flags.contains('u'))
        .size_limit(maximum)
        .dfa_size_limit(maximum)
        .build()
        .map_err(|error| {
            if matches!(error, regex::Error::CompiledTooBig(_)) {
                CsvError::LimitExceeded {
                    kind: LimitKind::RegexSizeBytes,
                    limit: maximum,
                }
            } else {
                CsvError::Query
            }
        })
}

/// Ordering direction equivalent to PHP's `SortDirection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SortDirection {
    /// PHP `SortDirection::Ascending`.
    Ascending,
    /// PHP `SortDirection::Descending`.
    Descending,
}

/// Materialized query result equivalent to PHP's `ResultSet`.
#[derive(Debug, Clone, Default)]
pub struct ResultSet {
    header: Keys,
    rows: Vec<Record>,
    limits: Limits,
}

impl PartialEq for ResultSet {
    fn eq(&self, other: &Self) -> bool {
        self.header == other.header && self.rows == other.rows
    }
}

impl Eq for ResultSet {}

impl ResultSet {
    /// Constructs a table like PHP's `ResultSet::__construct`.
    pub fn new(header: Vec<String>, rows: Vec<Record>) -> Self {
        let keys: Keys = header.into();
        let rows = if keys.is_empty() {
            rows
        } else {
            rows.into_iter().map(|row| row.remap(keys.clone())).collect()
        };
        Self::from_parts(keys, rows, Limits::default())
    }

    pub(crate) fn from_parts(header: Keys, rows: Vec<Record>, limits: Limits) -> Self {
        Self { header, rows, limits }
    }

    pub(crate) fn shared_header(&self) -> Keys {
        self.header.clone()
    }

    pub(crate) fn project(
        &self,
        rows: &[Record],
        selected: &[usize],
        budget: &mut MaterializedBudget,
    ) -> Result<Self> {
        check(
            LimitKind::FieldsPerRecord,
            self.limits.max_fields_per_record,
            selected.len(),
        )?;
        let (header, keys) = if self.header.is_empty() {
            budget.charge_bytes(key_bytes(selected.iter().copied().map(numeric_key_len)))?;
            let keys = selected.iter().map(usize::to_string).collect::<Vec<_>>().into();
            (Keys::default(), keys)
        } else {
            budget.charge_keys(selected.iter().map(|&index| &self.header[index]))?;
            let header: Keys = selected.iter().map(|&index| self.header[index].clone()).collect();
            (header.clone(), header)
        };
        let mut projected = Vec::new();
        for row in rows {
            let values = selected.iter().map(|&index| row.get(index));
            budget.charge_bytes(record_bytes(
                selected.len(),
                values.clone().flatten().map(str::len),
            ))?;
            let fields = values.map(|value| value.map(str::to_owned)).collect();
            projected.push(Record::new(row.offset(), fields).with_keys(keys.clone()));
        }
        Ok(Self::from_parts(header, projected, self.limits))
    }

    /// Returns column names like PHP's `ResultSet::getHeader`.
    pub fn header(&self) -> &[String] {
        &self.header
    }

    /// Returns records like PHP's `ResultSet::getRecords`.
    pub fn records(&self) -> &[Record] {
        &self.rows
    }

    /// Takes the records returned by PHP's `ResultSet::getRecords`.
    pub fn into_records(self) -> Vec<Record> {
        self.rows
    }

    /// Counts rows like PHP's `ResultSet::count`.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Checks whether PHP's `ResultSet::count` would be zero.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Selects columns like PHP's `ResultSet::select`.
    pub fn select(self, columns: &[ColumnRef]) -> Result<Self> {
        Projection::Select(columns.to_vec()).apply(self)
    }
}

enum Projection {
    Select(Vec<ColumnRef>),
    Except(Vec<ColumnRef>),
}

impl Projection {
    fn apply(self, table: ResultSet) -> Result<ResultSet> {
        let limits = table.limits;
        let columns = match &self {
            Self::Select(columns) | Self::Except(columns) => columns,
        };
        if columns.is_empty() {
            return Ok(table);
        }
        let width = if table.header.is_empty() {
            table.rows.first().map_or(0, |row| row.as_slice().len())
        } else {
            table.header.len()
        };
        let mut selected = Vec::new();
        let mut seen = HashSet::new();
        for column in columns {
            let index = column.resolve(&table.header, width).ok_or(CsvError::Query)?;
            if !table.header.is_empty() && index >= width {
                return Err(CsvError::Query);
            }
            if seen.insert(index) {
                selected.push(index);
            }
        }
        let mut budget = MaterializedBudget::new(limits);
        if matches!(self, Self::Select(_)) {
            return table.project(&table.rows, &selected, &mut budget);
        }

        let header: Keys = if table.header.is_empty() {
            Keys::default()
        } else {
            let names = table
                .header
                .iter()
                .enumerate()
                .filter(|(index, _)| !seen.contains(index))
                .map(|(_, key)| key);
            budget.charge_keys(names.clone())?;
            names.cloned().collect()
        };
        let mut rows = Vec::new();
        for row in table.rows {
            let offset = row.offset();
            let fields = row.into_fields();
            let retained = fields
                .iter()
                .enumerate()
                .filter(|(index, _)| !seen.contains(index));
            budget.charge_bytes(record_bytes(
                retained.clone().count(),
                retained
                    .clone()
                    .filter_map(|(_, cell)| cell.as_ref().map(String::len)),
            ))?;
            let keys = if table.header.is_empty() {
                let indexes = retained.map(|(index, _)| index);
                budget.charge_bytes(key_bytes(indexes.clone().map(numeric_key_len)))?;
                indexes.map(|index| index.to_string()).collect()
            } else {
                header.clone()
            };
            let fields = fields
                .into_iter()
                .enumerate()
                .filter(|(index, _)| !seen.contains(index))
                .map(|(_, cell)| cell)
                .collect();
            rows.push(Record::new(offset, fields).with_keys(keys));
        }
        Ok(ResultSet::from_parts(header, rows, limits))
    }
}

#[derive(Clone, Copy)]
enum Join {
    And,
    Or,
    Not,
    Xor,
}

enum Left {
    Column(ColumnRef),
    Offset,
}
enum Right {
    Literal(Value),
    Column(ColumnRef),
}
type Comparator = Box<dyn Fn(&Record, &Record) -> Ordering + Send + Sync>;

enum OrderBy {
    Column(ColumnRef, SortDirection),
    Comparator(Comparator),
}

type Predicate = Box<dyn Fn(&Record) -> bool + Send + Sync>;

enum Test {
    Callback(Predicate),
    Compare(Left, Comparison, Right),
}

impl Test {
    fn prepare(&self, limits: Limits) -> Result<Option<Regex>> {
        match self {
            Self::Compare(_, op, Right::Literal(reference)) => op.prepare(reference.into(), limits),
            _ => Ok(None),
        }
    }

    fn run(&self, row: &Record, compiled: Option<&Regex>, limits: Limits) -> Result<bool> {
        match self {
            Self::Callback(callback) => Ok(callback(row)),
            Self::Compare(left, op, right) => {
                let lhs = match left {
                    Left::Offset => Operand::Int(row.offset().try_into().unwrap_or(i64::MAX)),
                    Left::Column(column) => column.operand(row)?,
                };
                match right {
                    Right::Literal(reference) => op.matches(lhs, reference.into(), compiled),
                    Right::Column(column) => {
                        let rhs = column.operand(row)?;
                        let regex = op.prepare(rhs, limits)?;
                        op.matches(lhs, rhs, regex.as_ref())
                    }
                }
            }
        }
    }
}

/// Composable tabular query equivalent to PHP's `Statement`.
#[derive(Default)]
pub struct Statement {
    predicates: Vec<(Join, Test)>,
    order: Vec<OrderBy>,
    offset: usize,
    limit: Option<usize>,
    projection: Option<Projection>,
}

macro_rules! where_methods {
    ($($(#[$doc:meta])* $name:ident($($arg:ident: $type:ty),*) => $join:ident, $left:expr, $right:expr;)*) => {$(
        $(#[$doc])*
        pub fn $name(mut self, $($arg: $type,)* comparison: Comparison) -> Self {
            self.predicates.push((Join::$join, Test::Compare($left, comparison, $right)));
            self
        }
    )*};
}

impl Statement {
    /// Starts an unfiltered query like PHP's `Statement::__construct`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a callback with AND semantics like PHP's `Statement::where`.
    pub fn where_pred(mut self, predicate: impl Fn(&Record) -> bool + Send + Sync + 'static) -> Self {
        self.predicates
            .push((Join::And, Test::Callback(Box::new(predicate))));
        self
    }

    where_methods! {
        /// Appends a literal predicate like PHP's `Statement::andWhere`.
        and_where(column: impl Into<ColumnRef>, value: Value) => And, Left::Column(column.into()), Right::Literal(value);
        /// Appends an OR predicate like PHP's `Statement::orWhere`.
        or_where(column: impl Into<ColumnRef>, value: Value) => Or, Left::Column(column.into()), Right::Literal(value);
        /// Negates the combined predicate like PHP's `Statement::whereNot`.
        where_not(column: impl Into<ColumnRef>, value: Value) => Not, Left::Column(column.into()), Right::Literal(value);
        /// Appends an XOR predicate like PHP's `Statement::xorWhere`.
        xor_where(column: impl Into<ColumnRef>, value: Value) => Xor, Left::Column(column.into()), Right::Literal(value);
        /// Compares two columns like PHP's `Statement::andWhereColumn`.
        and_where_column(first: impl Into<ColumnRef>, second: impl Into<ColumnRef>) => And, Left::Column(first.into()), Right::Column(second.into());
        /// Compares two columns like PHP's `Statement::orWhereColumn`.
        or_where_column(first: impl Into<ColumnRef>, second: impl Into<ColumnRef>) => Or, Left::Column(first.into()), Right::Column(second.into());
        /// Compares two columns like PHP's `Statement::whereNotColumn`.
        where_not_column(first: impl Into<ColumnRef>, second: impl Into<ColumnRef>) => Not, Left::Column(first.into()), Right::Column(second.into());
        /// Compares two columns like PHP's `Statement::xorWhereColumn`.
        xor_where_column(first: impl Into<ColumnRef>, second: impl Into<ColumnRef>) => Xor, Left::Column(first.into()), Right::Column(second.into());
        /// Compares row offsets like PHP's `Statement::andWhereOffset`.
        and_where_offset(value: Value) => And, Left::Offset, Right::Literal(value);
        /// Compares row offsets like PHP's `Statement::orWhereOffset`.
        or_where_offset(value: Value) => Or, Left::Offset, Right::Literal(value);
        /// Compares row offsets like PHP's `Statement::whereNotOffset`.
        where_not_offset(value: Value) => Not, Left::Offset, Right::Literal(value);
        /// Compares row offsets like PHP's `Statement::xorWhereOffset`.
        xor_where_offset(value: Value) => Xor, Left::Offset, Right::Literal(value);
    }

    /// Adds a column ordering like PHP's `Statement::orderBy`.
    pub fn order_by(mut self, column: impl Into<ColumnRef>, direction: SortDirection) -> Self {
        self.order.push(OrderBy::Column(column.into(), direction));
        self
    }

    /// Adds a record comparator like PHP's `Statement::orderBy(callable)`.
    ///
    /// For example, `Statement::new().order_by_comparator(|a, b| b.offset().cmp(&a.offset()))`
    /// orders rows by descending original offset.
    pub fn order_by_comparator(
        mut self,
        compare: impl Fn(&Record, &Record) -> Ordering + Send + Sync + 'static,
    ) -> Self {
        self.order.push(OrderBy::Comparator(Box::new(compare)));
        self
    }

    /// Adds ascending ordering like PHP's `Statement::orderByAsc`.
    pub fn order_by_asc(self, column: impl Into<ColumnRef>) -> Self {
        self.order_by(column, SortDirection::Ascending)
    }

    /// Adds descending ordering like PHP's `Statement::orderByDesc`.
    pub fn order_by_desc(self, column: impl Into<ColumnRef>) -> Self {
        self.order_by(column, SortDirection::Descending)
    }

    /// Skips matching rows like PHP's `Statement::offset`.
    pub fn offset(mut self, offset: isize) -> Result<Self> {
        self.offset = usize::try_from(offset)
            .map_err(|_| CsvError::InvalidArgument("CSV statement offset must be non-negative"))?;
        Ok(self)
    }

    /// Sets the result length like PHP's `Statement::limit`. Use -1 for no limit.
    pub fn limit(mut self, limit: isize) -> Result<Self> {
        self.limit = match limit {
            -1 => None,
            n => Some(
                usize::try_from(n)
                    .map_err(|_| CsvError::InvalidArgument("CSV statement limit must be at least -1"))?,
            ),
        };
        Ok(self)
    }

    /// Projects columns like PHP's `Statement::select`.
    pub fn select(mut self, columns: &[ColumnRef]) -> Self {
        self.projection = Some(Projection::Select(columns.to_vec()));
        self
    }

    /// Excludes columns like PHP's `Statement::selectAllExcept`.
    pub fn select_all_except(mut self, columns: &[ColumnRef]) -> Self {
        self.projection = Some(Projection::Except(columns.to_vec()));
        self
    }

    /// Conditionally applies a query transformation like PHP's `Statement::when`.
    pub fn when(self, condition: bool, transform: impl FnOnce(Self) -> Self) -> Self {
        if condition { transform(self) } else { self }
    }

    /// Runs this query like PHP's `Statement::process`.
    pub fn process(self, reader: &Reader<'_>) -> Result<ResultSet> {
        self.process_with_header(reader, &[])
    }

    /// Runs a query with custom column names like PHP's `Statement::process($reader, $header)`.
    pub fn process_with_header(self, reader: &Reader<'_>, header: &[String]) -> Result<ResultSet> {
        let limits = reader.bounds();
        let compiled = self
            .predicates
            .iter()
            .map(|(_, test)| test.prepare(limits))
            .collect::<Result<Vec<_>>>()?;
        let records = reader.records_with_header(header)?;
        let header = records.shared_header();
        let maximum = self.limit.unwrap_or(usize::MAX);
        let mut rows = Vec::new();
        let mut skip = self.offset;
        let mut budget = MaterializedBudget::new(limits);
        budget.charge_keys(header.iter())?;
        let sorting = !self.order.is_empty();
        if maximum != 0 {
            for row in records {
                let row = row?;
                if !self.matches(&row, &compiled, limits)? {
                    continue;
                }
                if sorting {
                    check(LimitKind::SortRecords, limits.max_sort_records, rows.len() + 1)?;
                    for order in &self.order {
                        if let OrderBy::Column(column, _) = order {
                            column.operand(&row)?;
                        }
                    }
                } else if skip != 0 {
                    skip -= 1;
                    continue;
                }
                let mut row = row;
                row.compact();
                budget.charge(&row)?;
                rows.push(row);
                if !sorting && rows.len() == maximum {
                    break;
                }
            }
        }
        if sorting {
            // PHP's mixed numeric/string comparison is pairwise and can be
            // non-transitive. Merge indexes explicitly instead of giving it
            // to a sort routine that requires a total order.
            rows = stable_merge(rows, |a, b| {
                self.order
                    .iter()
                    .map(|order| match order {
                        OrderBy::Comparator(compare) => compare(a, b),
                        OrderBy::Column(column, direction) => {
                            let a = column.get(a).map_or(Operand::Null, Operand::Text);
                            let b = column.get(b).map_or(Operand::Null, Operand::Text);
                            let comparison = a.cmp(b);
                            if *direction == SortDirection::Descending {
                                comparison.reverse()
                            } else {
                                comparison
                            }
                        }
                    })
                    .find(|order| !order.is_eq())
                    .unwrap_or(Ordering::Equal)
            })
            .into_iter()
            .skip(self.offset)
            .take(maximum)
            .collect();
        }
        let table = ResultSet::from_parts(header, rows, limits);
        match self.projection {
            Some(projection) => projection.apply(table),
            None => Ok(table),
        }
    }

    fn matches(&self, row: &Record, compiled: &[Option<Regex>], limits: Limits) -> Result<bool> {
        let mut matched = None;
        for ((join, test), regex) in self.predicates.iter().zip(compiled) {
            matched = Some(match (matched, join) {
                (None, Join::Not) => !test.run(row, regex.as_ref(), limits)?,
                (None, _) => test.run(row, regex.as_ref(), limits)?,
                (Some(prior), Join::And) => prior && test.run(row, regex.as_ref(), limits)?,
                (Some(prior), Join::Or) => prior || test.run(row, regex.as_ref(), limits)?,
                (Some(prior), Join::Not) => !(prior || test.run(row, regex.as_ref(), limits)?),
                (Some(prior), Join::Xor) => prior ^ test.run(row, regex.as_ref(), limits)?,
            });
        }
        Ok(matched.unwrap_or(true))
    }
}

fn stable_merge(rows: Vec<Record>, mut compare: impl FnMut(&Record, &Record) -> Ordering) -> Vec<Record> {
    let mut order: Vec<_> = (0..rows.len()).collect();
    let mut merged = order.clone();
    let mut width = 1usize;
    while width < order.len() {
        let stride = width.saturating_mul(2);
        for (pair, output) in order.chunks(stride).zip(merged.chunks_mut(stride)) {
            let (left, right) = pair.split_at(width.min(pair.len()));
            let (mut left, mut right) = (left.iter().copied().peekable(), right.iter().copied().peekable());
            for index in output {
                *index = match (left.peek(), right.peek()) {
                    (Some(&a), Some(&b)) if compare(&rows[a], &rows[b]).is_gt() => right.next(),
                    (Some(_), _) => left.next(),
                    (None, _) => right.next(),
                }
                .unwrap_or_default();
            }
        }
        std::mem::swap(&mut order, &mut merged);
        width = stride;
    }
    let mut rows: Vec<_> = rows.into_iter().map(Some).collect();
    order.into_iter().filter_map(|index| rows[index].take()).collect()
}
