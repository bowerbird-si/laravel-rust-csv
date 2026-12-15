use crate::LimitKind;
use crate::error::check;
use crate::{CsvError, Limits, Result};
use serde::de::{self, DeserializeOwned, IntoDeserializer, Visitor};
use std::collections::{BTreeMap, HashSet};
use std::ops::Index;
use std::sync::Arc;

pub(crate) type Keys = Arc<[String]>;
pub(crate) type Fields = Vec<Option<String>>;
pub(crate) type Formatter = Box<dyn Fn(Fields) -> Fields + Send + Sync>;
pub(crate) type Validator = Box<dyn FnMut(&[Option<String>]) -> bool + Send + Sync>;

/// A row returned by PHP's `Reader::getRecords`, with its original offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    offset: usize,
    fields: Fields,
    keys: Keys,
}

impl Record {
    /// Constructs a positional row like a list from PHP's `Reader::getRecords`.
    pub fn new(offset: usize, fields: Vec<Option<String>>) -> Self {
        Self {
            offset,
            fields,
            keys: Keys::default(),
        }
    }

    /// Returns the original key from PHP's `Reader::getRecords` iterator.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Exposes the ordered values from PHP's `Reader::getRecords`.
    pub fn as_slice(&self) -> &[Option<String>] {
        &self.fields
    }

    /// Looks up a position in a PHP `Reader::getRecords` row.
    pub fn get(&self, index: usize) -> Option<&str> {
        self.fields.get(index)?.as_deref()
    }

    /// Looks up a named field from PHP's `Reader::getRecords($header)`.
    pub fn get_by_name(&self, name: &str) -> Option<&str> {
        self.get(self.keys.iter().position(|key| key == name)?)
    }

    /// Returns the ordered keys of a PHP `Reader::getRecords` associative row.
    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// Takes the ordered values from a PHP `Reader::getRecords` row.
    pub fn into_fields(self) -> Vec<Option<String>> {
        self.fields
    }

    /// Copies the row as an associative map like PHP's `Reader::getRecords($header)`.
    pub fn to_map(&self) -> BTreeMap<String, Option<String>> {
        self.fields
            .iter()
            .enumerate()
            .map(|(i, value)| {
                (
                    self.keys.get(i).cloned().unwrap_or_else(|| i.to_string()),
                    value.clone(),
                )
            })
            .collect()
    }

    /// Maps the row into a serde type, equivalent to PHP's `Serializer\Denormalizer`.
    ///
    /// For instance, a positional numeric row can be deserialized as `(u32, u32)`.
    pub fn deserialize<T: DeserializeOwned>(&self) -> Result<T> {
        let values = self.fields.iter().map(|field| Cell(field.as_deref()));
        let result = if self.keys.is_empty() {
            T::deserialize(de::value::SeqDeserializer::new(values))
        } else {
            let pairs = self.keys.iter().map(String::as_str).zip(values);
            T::deserialize(de::value::MapDeserializer::new(pairs))
        };
        result.map_err(|_: de::value::Error| CsvError::Deserialize { offset: self.offset })
    }

    pub(crate) fn with_keys(mut self, keys: Keys) -> Self {
        self.keys = keys;
        self
    }

    pub(crate) fn compact(&mut self) {
        self.fields.shrink_to_fit();
        for field in self.fields.iter_mut().flatten() {
            field.shrink_to_fit();
        }
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        record_bytes(
            self.fields.capacity(),
            self.fields.iter().flatten().map(String::capacity),
        )
    }

    pub(crate) fn remap(mut self, keys: Keys) -> Self {
        if !keys.is_empty() {
            self.fields.resize(keys.len(), None);
        }
        self.compact();
        self.with_keys(keys)
    }
}

/// # Panics
///
/// Panics for an out-of-range index. Use [`Record::get`] with untrusted schemas.
impl Index<usize> for Record {
    type Output = Option<String>;

    fn index(&self, index: usize) -> &Self::Output {
        &self.fields[index]
    }
}

/// # Panics
///
/// Panics for an unknown column name. Use [`Record::get_by_name`] with untrusted schemas.
impl Index<&str> for Record {
    type Output = Option<String>;

    fn index(&self, key: &str) -> &Self::Output {
        &self.fields[self
            .keys
            .iter()
            .position(|candidate| candidate == key)
            .unwrap_or(self.fields.len())]
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MaterializedBudget {
    used: usize,
    limit: usize,
}

impl MaterializedBudget {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            used: 0,
            limit: limits.max_materialized_bytes,
        }
    }

    pub(crate) fn charge_bytes(&mut self, bytes: usize) -> Result<()> {
        let total = self.used.saturating_add(bytes);
        check(LimitKind::MaterializedBytes, self.limit, total)?;
        self.used = total;
        Ok(())
    }

    pub(crate) fn charge(&mut self, row: &Record) -> Result<()> {
        self.charge_bytes(record_bytes(
            row.fields.capacity(),
            row.fields.iter().flatten().map(String::capacity),
        ))
    }

    pub(crate) fn charge_keys<'a>(&mut self, keys: impl IntoIterator<Item = &'a String>) -> Result<()> {
        self.charge_bytes(key_bytes(keys.into_iter().map(String::capacity)))
    }
}

pub(crate) fn record_bytes(width: usize, lengths: impl IntoIterator<Item = usize>) -> usize {
    lengths.into_iter().fold(
        size_of::<Record>().saturating_add(width.saturating_mul(size_of::<Option<String>>())),
        usize::saturating_add,
    )
}

pub(crate) fn key_bytes(lengths: impl IntoIterator<Item = usize>) -> usize {
    lengths.into_iter().fold(0usize, |total, length| {
        total.saturating_add(size_of::<String>()).saturating_add(length)
    })
}

pub(crate) fn numeric_key_len(index: usize) -> usize {
    if index == 0 {
        1
    } else {
        index.ilog10() as usize + 1
    }
}

pub(crate) fn validate_keys(keys: &[String], limits: Limits) -> Result<()> {
    check(
        LimitKind::FieldsPerRecord,
        limits.max_fields_per_record,
        keys.len(),
    )?;
    if keys.iter().collect::<HashSet<_>>().len() != keys.len() {
        return Err(CsvError::SyntaxError { offset: None });
    }
    Ok(())
}

pub(crate) fn validate_fields(fields: &[Option<String>], limits: Limits) -> Result<usize> {
    check(
        LimitKind::FieldsPerRecord,
        limits.max_fields_per_record,
        fields.len(),
    )?;
    let mut bytes = fields.len().saturating_sub(1);
    for value in fields.iter().flatten() {
        check(LimitKind::FieldBytes, limits.max_field_bytes, value.len())?;
        bytes = bytes.saturating_add(value.len());
    }
    check(LimitKind::RecordBytes, limits.max_record_bytes, bytes)?;
    Ok(bytes)
}

struct Cell<'a>(Option<&'a str>);

impl<'de> IntoDeserializer<'de, de::value::Error> for Cell<'de> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

macro_rules! scalar {
    ($($method:ident => $visit:ident),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, Self::Error> {
            let value = self.0.and_then(|s| s.parse().ok())
                .ok_or_else(|| de::Error::custom("invalid CSV scalar"))?;
            visitor.$visit(value)
        }
    )*};
}

impl<'de> de::Deserializer<'de> for Cell<'de> {
    type Error = de::value::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, Self::Error> {
        match self.0 {
            Some(s) => visitor.visit_borrowed_str(s),
            None => visitor.visit_unit(),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, Self::Error> {
        match self.0 {
            Some(_) => visitor.visit_some(self),
            None => visitor.visit_none(),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, Self::Error> {
        match self.0 {
            Some("true" | "1") => visitor.visit_bool(true),
            Some("false" | "0") => visitor.visit_bool(false),
            _ => Err(de::Error::custom("invalid CSV boolean")),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> std::result::Result<V::Value, Self::Error> {
        match self.0 {
            Some(s) => visitor.visit_enum(s.into_deserializer()),
            None => Err(de::Error::custom("missing CSV enum")),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> std::result::Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    scalar! {
        deserialize_i8 => visit_i8, deserialize_i16 => visit_i16, deserialize_i32 => visit_i32,
        deserialize_i64 => visit_i64, deserialize_i128 => visit_i128,
        deserialize_u8 => visit_u8, deserialize_u16 => visit_u16, deserialize_u32 => visit_u32,
        deserialize_u64 => visit_u64, deserialize_u128 => visit_u128,
        deserialize_f32 => visit_f32, deserialize_f64 => visit_f64, deserialize_char => visit_char,
    }

    serde::forward_to_deserialize_any! {
        str string bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}
