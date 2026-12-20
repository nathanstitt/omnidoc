//! A float in the JSON form of the model. A finite value is a JSON number.
//! JSON has no number for NaN or an infinity, so these three are the text
//! `"NaN"`, `"Infinity"` and `"-Infinity"`; the reader takes a number or
//! one of these three texts and refuses any other text. A `#[serde(with =
//! "…")]` target: this module for an `f64`, and the submodules `opt` and
//! `map`.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserializer, Serialize, Serializer};

pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.is_finite() {
        return serializer.serialize_f64(*value);
    }
    let text = if value.is_nan() {
        "NaN"
    } else if *value > 0.0 {
        "Infinity"
    } else {
        "-Infinity"
    };
    serializer.serialize_str(text)
}

struct FloatVisitor;

impl<'de> Visitor<'de> for FloatVisitor {
    type Value = f64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a number, \"NaN\", \"Infinity\" or \"-Infinity\"")
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<f64, E> {
        Ok(v)
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<f64, E> {
        Ok(v as f64)
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<f64, E> {
        Ok(v as f64)
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<f64, E> {
        match v {
            "NaN" => Ok(f64::NAN),
            "Infinity" => Ok(f64::INFINITY),
            "-Infinity" => Ok(f64::NEG_INFINITY),
            _ => Err(E::invalid_value(serde::de::Unexpected::Str(v), &self)),
        }
    }

    /// A number of a serde_json with `arbitrary_precision`: Cargo turns the
    /// feature on for each crate of a build when one crate asks for it, and
    /// then `deserialize_any` gives each number as the one-key map
    /// `{"$serde_json::private::Number": "<text of the number>"}`.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<f64, A::Error> {
        let key: Option<String> = map.next_key()?;
        if key.as_deref() != Some(SERDE_JSON_NUMBER) {
            return Err(A::Error::invalid_type(serde::de::Unexpected::Map, &self));
        }
        let text: String = map.next_value()?;
        if map.next_key::<String>()?.is_some() {
            return Err(A::Error::invalid_type(serde::de::Unexpected::Map, &self));
        }
        // Only the text of a JSON number: `str::parse` also takes "inf" and
        // "NaN", which the map of a hostile input could hold.
        let is_json_number = text.starts_with(|c: char| c == '-' || c.is_ascii_digit())
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'));
        match text.parse::<f64>() {
            Ok(v) if is_json_number => Ok(v),
            _ => Err(A::Error::invalid_value(
                serde::de::Unexpected::Str(&text),
                &self,
            )),
        }
    }
}

/// The key of the map form of a number (see [`FloatVisitor::visit_map`]).
const SERDE_JSON_NUMBER: &str = "$serde_json::private::Number";

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    deserializer.deserialize_any(FloatVisitor)
}

/// One float, for the `with` of a field of another type.
struct Float(f64);

impl Serialize for Float {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize(&self.0, serializer)
    }
}

impl<'de> serde::Deserialize<'de> for Float {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Float, D::Error> {
        deserialize(deserializer).map(Float)
    }
}

pub mod opt {
    use super::*;
    use serde::Deserialize;

    pub fn serialize<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
        value.map(Float).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<f64>, D::Error> {
        Ok(Option::<Float>::deserialize(deserializer)?.map(|f| f.0))
    }
}

pub mod map {
    use super::*;
    use serde::Deserialize;

    pub fn serialize<S: Serializer>(
        values: &BTreeMap<usize, f64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let floats: BTreeMap<&usize, Float> = values.iter().map(|(k, v)| (k, Float(*v))).collect();
        floats.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<usize, f64>, D::Error> {
        Ok(BTreeMap::<usize, Float>::deserialize(deserializer)?
            .into_iter()
            .map(|(k, v)| (k, v.0))
            .collect())
    }
}
