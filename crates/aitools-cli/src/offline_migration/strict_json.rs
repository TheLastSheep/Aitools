//! Preserve no duplicate object member silently, including inside selected values.
use std::fmt;

use serde::{
    de::{self, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer,
};
use serde_json::{Map, Value};

use super::invalid;
use crate::Result;

struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Unique;
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON without duplicate object members")
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> std::result::Result<Unique, E> {
        Ok(Unique(value.into()))
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Unique, E> {
        Ok(Unique(value.into()))
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Unique, E> {
        Ok(Unique(value.into()))
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> std::result::Result<Unique, E> {
        let number =
            serde_json::Number::from_f64(value).ok_or_else(|| E::custom("invalid number"))?;
        Ok(Unique(Value::Number(number)))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Unique, E> {
        Ok(Unique(value.into()))
    }
    fn visit_string<E: de::Error>(self, value: String) -> std::result::Result<Unique, E> {
        Ok(Unique(value.into()))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Unique, E> {
        Ok(Unique(Value::Null))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Unique, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = seq.next_element::<Unique>()? {
            values.push(value.0);
        }
        Ok(Unique(Value::Array(values)))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Unique, A::Error> {
        let mut values = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(de::Error::custom("duplicate JSON member"));
            }
            let value = map.next_value::<Unique>()?;
            values.insert(key, value.0);
        }
        Ok(Unique(Value::Object(values)))
    }
}

pub(crate) fn decode<T: de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    // Never return parser diagnostics: unknown member names/invalid enum values can be secrets.
    let unique: Unique =
        serde_json::from_slice(bytes).map_err(|_| invalid("malformed JSON or duplicate member"))?;
    serde_json::from_value(unique.0)
        .map_err(|_| invalid("invalid versioned JSON contract (unknown/missing/invalid field)"))
}
