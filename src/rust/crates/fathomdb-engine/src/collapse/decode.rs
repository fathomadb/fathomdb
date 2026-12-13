use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;

use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserializer;

use super::bound_error;
use crate::{EngineError, PropertyValue};

const ESCAPE_SCRATCH: usize = 16_384;
const NAME_LIMIT: usize = 4096;

pub(crate) fn decode_body_scalar(
    input: &str,
    path: &[&str],
) -> Result<Option<PropertyValue>, EngineError> {
    preflight(input)?;
    if path.iter().map(|part| part.len()).sum::<usize>() > 8192 {
        return Err(bound_error());
    }
    let resource = Cell::new(false);
    let mut decoder = serde_json::Deserializer::from_str(input);
    let result = PathSeed { path, resource: &resource }.deserialize(&mut decoder);
    let ended = decoder.end();
    if resource.get() {
        return Err(bound_error());
    }
    match (result, ended) {
        (Ok(value), Ok(())) if input.trim_start().starts_with('{') => {
            if value.oversized {
                Err(bound_error())
            } else {
                Ok(value.value)
            }
        }
        _ => Ok(None),
    }
}

pub(crate) fn decode_properties_scalar(
    input: &str,
    name: &str,
) -> Result<Option<PropertyValue>, EngineError> {
    preflight(input)?;
    if name.len() > NAME_LIMIT {
        return Err(bound_error());
    }
    let resource = Cell::new(false);
    let mut decoder = serde_json::Deserializer::from_str(input);
    let result = PropertiesSeed { name, resource: &resource }.deserialize(&mut decoder);
    let ended = decoder.end();
    if resource.get() {
        return Err(bound_error());
    }
    let result = result.map_err(|_| EngineError::Storage)?;
    ended.map_err(|_| EngineError::Storage)?;
    if result.canonical {
        if !result.valid {
            Err(EngineError::Storage)
        } else if result.oversized {
            Err(bound_error())
        } else {
            Ok(result.selected)
        }
    } else {
        let mut replay = serde_json::Deserializer::from_str(input);
        ReplaySeed { input, resource: &resource }.deserialize(&mut replay).map_err(|_| {
            if resource.get() {
                bound_error()
            } else {
                EngineError::Storage
            }
        })?;
        replay.end().map_err(|_| EngineError::Storage)?;
        if result.oversized {
            Err(bound_error())
        } else {
            Ok(result.selected)
        }
    }
}

fn preflight(input: &str) -> Result<(), EngineError> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            let mut escaped = false;
            let mut decoded_bound = 0usize;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    escaped = true;
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'u' {
                        decoded_bound += 4;
                        i = (i + 5).min(bytes.len());
                    } else {
                        decoded_bound += 1;
                        i = (i + 1).min(bytes.len());
                    }
                } else {
                    decoded_bound += 1;
                    i += 1;
                }
                if escaped && decoded_bound > ESCAPE_SCRATCH {
                    return Err(bound_error());
                }
            }
            if escaped && decoded_bound > ESCAPE_SCRATCH {
                return Err(bound_error());
            }
            i = (i + 1).min(bytes.len());
        } else if bytes[i] == b'-' || bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && matches!(bytes[i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
            {
                i += 1;
            }
            if i - start > 1024 {
                return Err(bound_error());
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

struct MatchSeed<'a> {
    target: &'a str,
}
impl<'de> DeserializeSeed<'de> for MatchSeed<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<bool, D::Error> {
        struct MatchVisitor<'a>(&'a str);
        impl Visitor<'_> for MatchVisitor<'_> {
            type Value = bool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object key")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<bool, E> {
                Ok(value == self.0)
            }
        }
        deserializer.deserialize_str(MatchVisitor(self.target))
    }
}

struct Projected {
    value: Option<PropertyValue>,
    oversized: bool,
}
impl Projected {
    fn missing() -> Self {
        Self { value: None, oversized: false }
    }
    fn value(value: PropertyValue) -> Self {
        Self { value: Some(value), oversized: false }
    }
}
struct PathSeed<'a, 'p> {
    path: &'p [&'p str],
    resource: &'a Cell<bool>,
}
impl<'de> DeserializeSeed<'de> for PathSeed<'_, '_> {
    type Value = Projected;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(PathVisitor { path: self.path, resource: self.resource })
    }
}
struct PathVisitor<'a, 'p> {
    path: &'p [&'p str],
    resource: &'a Cell<bool>,
}
impl<'de> Visitor<'de> for PathVisitor<'_, '_> {
    type Value = Projected;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut selected = Projected::missing();
        if let Some((target, rest)) = self.path.split_first() {
            while let Some(matches) = map.next_key_seed(MatchSeed { target })? {
                if matches {
                    drop(selected);
                    selected =
                        map.next_value_seed(PathSeed { path: rest, resource: self.resource })?;
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        } else {
            while map.next_key::<IgnoredAny>()?.is_some() {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(selected)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        while sequence.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Projected::missing())
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(if self.path.is_empty() {
            Projected::value(PropertyValue::Bool(value))
        } else {
            Projected::missing()
        })
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(if self.path.is_empty() {
            Projected::value(PropertyValue::Int(value))
        } else {
            Projected::missing()
        })
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        if let Ok(value) = i64::try_from(value) {
            self.visit_i64(value)
        } else {
            self.visit_f64(value as f64)
        }
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
        Ok(if self.path.is_empty() && value.is_finite() {
            Projected::value(PropertyValue::Float(if value == 0.0 { 0.0 } else { value }))
        } else {
            Projected::missing()
        })
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        if !self.path.is_empty() {
            return Ok(Projected::missing());
        }
        if value.len() > 4096 {
            return Ok(Projected { value: None, oversized: true });
        }
        Ok(if crate::properties::is_valid_property_string(value) {
            Projected::value(PropertyValue::String(value.to_owned()))
        } else {
            Projected::missing()
        })
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(Projected::missing())
    }
    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(Projected::missing())
    }
}

struct PropertiesResult {
    selected: Option<PropertyValue>,
    valid: bool,
    canonical: bool,
    oversized: bool,
}
struct PropertiesSeed<'a> {
    name: &'a str,
    resource: &'a Cell<bool>,
}
impl<'de> DeserializeSeed<'de> for PropertiesSeed<'_> {
    type Value = PropertiesResult;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(PropertiesVisitor { name: self.name, resource: self.resource })
    }
}
struct PropertiesVisitor<'a> {
    name: &'a str,
    resource: &'a Cell<bool>,
}
impl<'de> Visitor<'de> for PropertiesVisitor<'_> {
    type Value = PropertiesResult;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("stored scalar properties")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut result =
            PropertiesResult { selected: None, valid: true, canonical: true, oversized: false };
        let mut previous = [0u8; NAME_LIMIT];
        let mut previous_len = 0;
        let mut first = true;
        while let Some(key) = map.next_key_seed(NameSeed { resource: self.resource })? {
            if !first && previous[..previous_len] >= *key.as_bytes() {
                result.canonical = false;
            }
            previous[..key.len()].copy_from_slice(key.as_bytes());
            previous_len = key.len();
            first = false;
            result.valid &= crate::properties::is_valid_property_key(&key);
            let capture = key == self.name;
            if capture {
                drop(result.selected.take());
            }
            let scalar = map.next_value_seed(ScalarSeed { capture, resource: self.resource })?;
            result.valid &= scalar.valid;
            if capture {
                result.selected = scalar.value;
                result.oversized = scalar.oversized;
            }
        }
        Ok(result)
    }
}

struct ScalarResult {
    value: Option<PropertyValue>,
    valid: bool,
    oversized: bool,
}
struct ScalarSeed<'a> {
    capture: bool,
    resource: &'a Cell<bool>,
}
impl<'de> DeserializeSeed<'de> for ScalarSeed<'_> {
    type Value = ScalarResult;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer
            .deserialize_any(ScalarVisitor { capture: self.capture, resource: self.resource })
    }
}
struct ScalarVisitor<'a> {
    capture: bool,
    resource: &'a Cell<bool>,
}
impl<'de> Visitor<'de> for ScalarVisitor<'_> {
    type Value = ScalarResult;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a scalar property")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        while map.next_key::<IgnoredAny>()?.is_some() {
            map.next_value::<IgnoredAny>()?;
        }
        Ok(ScalarResult { value: None, valid: false, oversized: false })
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        while sequence.next_element::<IgnoredAny>()?.is_some() {}
        Ok(ScalarResult { value: None, valid: false, oversized: false })
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(ScalarResult {
            value: self.capture.then_some(PropertyValue::Bool(value)),
            valid: true,
            oversized: false,
        })
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(ScalarResult {
            value: self.capture.then_some(PropertyValue::Int(value)),
            valid: true,
            oversized: false,
        })
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        if let Ok(value) = i64::try_from(value) {
            self.visit_i64(value)
        } else {
            self.visit_f64(value as f64)
        }
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
        Ok(ScalarResult {
            value: if self.capture && value.is_finite() {
                Some(PropertyValue::Float(if value == 0.0 { 0.0 } else { value }))
            } else {
                None
            },
            valid: value.is_finite(),
            oversized: false,
        })
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        if self.capture && value.len() > 4096 {
            return Ok(ScalarResult {
                value: None,
                valid: crate::properties::is_valid_property_string(value),
                oversized: true,
            });
        }
        let valid = crate::properties::is_valid_property_string(value);
        Ok(ScalarResult {
            value: if self.capture && valid {
                Some(PropertyValue::String(value.to_owned()))
            } else {
                None
            },
            valid,
            oversized: false,
        })
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(ScalarResult { value: None, valid: false, oversized: false })
    }
}

struct NameSeed<'a> {
    resource: &'a Cell<bool>,
}
impl<'de> DeserializeSeed<'de> for NameSeed<'_> {
    type Value = Cow<'de, str>;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        struct NameVisitor<'a>(&'a Cell<bool>);
        impl<'de> Visitor<'de> for NameVisitor<'_> {
            type Value = Cow<'de, str>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a stored property key")
            }
            fn visit_borrowed_str<E: de::Error>(self, value: &'de str) -> Result<Self::Value, E> {
                if value.len() > NAME_LIMIT {
                    self.0.set(true);
                    return Err(E::custom("bounded grouping key"));
                }
                Ok(Cow::Borrowed(value))
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                if value.len() > NAME_LIMIT {
                    self.0.set(true);
                    return Err(E::custom("bounded grouping key"));
                }
                Ok(Cow::Owned(value.to_owned()))
            }
        }
        deserializer.deserialize_str(NameVisitor(self.resource))
    }
}

struct ReplaySeed<'a> {
    input: &'a str,
    resource: &'a Cell<bool>,
}
impl<'de> DeserializeSeed<'de> for ReplaySeed<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(ReplayVisitor { input: self.input, resource: self.resource })
    }
}
struct ReplayVisitor<'a> {
    input: &'a str,
    resource: &'a Cell<bool>,
}
impl<'de> Visitor<'de> for ReplayVisitor<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("stored scalar properties")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        while let Some(key) = map.next_key_seed(NameSeed { resource: self.resource })? {
            if !crate::properties::is_valid_property_key(&key) {
                return Err(de::Error::custom("stored property key"));
            }
            let mut lookup = serde_json::Deserializer::from_str(self.input);
            let valid = LastValidSeed { key: &key, resource: self.resource }
                .deserialize(&mut lookup)
                .map_err(de::Error::custom)?;
            if !valid {
                return Err(de::Error::custom("stored property value"));
            }
            map.next_value::<IgnoredAny>()?;
        }
        Ok(())
    }
}
struct LastValidSeed<'a> {
    key: &'a str,
    resource: &'a Cell<bool>,
}
impl<'de> DeserializeSeed<'de> for LastValidSeed<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<bool, D::Error> {
        deserializer.deserialize_map(LastValidVisitor { key: self.key, resource: self.resource })
    }
}
struct LastValidVisitor<'a> {
    key: &'a str,
    resource: &'a Cell<bool>,
}
impl<'de> Visitor<'de> for LastValidVisitor<'_> {
    type Value = bool;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("stored scalar properties")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<bool, M::Error> {
        let mut valid = false;
        while let Some(matches) = map.next_key_seed(MatchSeed { target: self.key })? {
            if matches {
                valid = map
                    .next_value_seed(ScalarSeed { capture: false, resource: self.resource })?
                    .valid;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(valid)
    }
}
