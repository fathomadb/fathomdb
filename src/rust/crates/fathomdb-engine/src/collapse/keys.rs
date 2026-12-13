use rusqlite::{Connection, OptionalExtension};
use serde::de::{DeserializeSeed, SeqAccess, Visitor};
use serde::Deserializer;

use super::arena::PhysicalIdentity;
use super::decode::{decode_body_scalar, decode_properties_scalar};
use super::{bound_error, CollapseOptions};
use crate::{EngineError, PropertyValue};

pub(crate) struct Declaration {
    source: Option<Vec<String>>,
}

pub(crate) struct Declarations {
    node: Declaration,
    edge: Option<Declaration>,
}

impl Declarations {
    pub(crate) fn load(
        connection: &Connection,
        options: &CollapseOptions,
        edges: bool,
    ) -> Result<Self, EngineError> {
        options.validate()?;
        let mut remaining =
            8192usize.checked_sub(options.collapse_by.capacity()).ok_or_else(bound_error)?;
        let node = load_declaration(connection, "node", &options.collapse_by, &mut remaining)?;
        let edge = if edges {
            Some(load_declaration(connection, "edge", &options.collapse_by, &mut remaining)?)
        } else {
            None
        };
        Ok(Self { node, edge })
    }

    pub(crate) fn with_value<R>(
        &self,
        connection: &Connection,
        options: &CollapseOptions,
        identity: PhysicalIdentity,
        use_value: impl FnOnce(&str, Option<&PropertyValue>) -> Result<R, EngineError>,
    ) -> Result<R, EngineError> {
        if identity.class == 2 {
            return connection.query_row(
                "SELECT COALESCE(n.scope,'') FROM search_index si LEFT JOIN canonical_nodes n ON n.write_cursor=si.write_cursor WHERE si.rowid=?1",
                [identity.locator], |row| {
                    let scope = row.get_ref(0)?.as_str()?;
                    Ok(use_value(scope,None))
                },
            ).map_err(|_| EngineError::Storage)?;
        }
        if identity.class > 1 || (identity.class == 1 && self.edge.is_none()) {
            return Err(EngineError::Storage);
        }
        let sql = match identity.class {
            0 => "SELECT scope,state='active' AND superseded_at IS NULL,body,properties FROM canonical_nodes WHERE write_cursor=?1",
            _ => "SELECT scope,superseded_at IS NULL,body,properties FROM canonical_edges WHERE write_cursor=?1",
        };
        connection
            .query_row(sql, [identity.locator], |row| {
                let scope = row.get_ref(0)?.as_str()?;
                let active: bool = row.get(1)?;
                let value = if active {
                    active_value(
                        connection,
                        if identity.class == 0 { "node" } else { "edge" },
                        identity.locator,
                        &options.collapse_by,
                    )
                } else {
                    let props = row.get_ref(3)?.as_str_or_null()?;
                    let from_properties = props
                        .map(|raw| decode_properties_scalar(raw, &options.collapse_by))
                        .transpose();
                    match from_properties {
                        Err(error) => Err(error),
                        Ok(Some(Some(value))) => Ok(Some(value)),
                        Ok(_) if identity.class == 1 => Ok(None),
                        Ok(_) => {
                            let body = row.get_ref(2)?.as_str_or_null()?.unwrap_or("");
                            let mut path = [""; 128];
                            if let Some(segments) = &self.node.source {
                                if segments.len() > path.len() {
                                    Err(bound_error())
                                } else {
                                    for (target, segment) in path.iter_mut().zip(segments) {
                                        *target = segment;
                                    }
                                    decode_body_scalar(body, &path[..segments.len()])
                                }
                            } else {
                                decode_body_scalar(body, &[&options.collapse_by])
                            }
                        }
                    }
                };
                Ok(value.and_then(|value| use_value(scope, value.as_ref())))
            })
            .map_err(|_| EngineError::Storage)?
    }
}

fn active_value(
    connection: &Connection,
    class: &str,
    cursor: i64,
    name: &str,
) -> Result<Option<PropertyValue>, EngineError> {
    let mut query = connection.prepare_cached(
        "SELECT value_type,text_val,num_val,bool_val FROM canonical_property_values WHERE entity_class=?1 AND write_cursor=?2 AND attr_name=?3",
    ).map_err(|_| EngineError::Storage)?;
    query
        .query_row(rusqlite::params![class, cursor, name], |row| {
            let tag = row.get_ref(0)?.as_str()?;
            let decoded = match tag {
                "string" => {
                    let value = row.get_ref(1)?.as_str()?;
                    if value.len() > 4096 {
                        Err(bound_error())
                    } else if !crate::properties::is_valid_property_string(value) {
                        Err(EngineError::Storage)
                    } else {
                        Ok(PropertyValue::String(value.to_owned()))
                    }
                }
                "integer" => Ok(PropertyValue::Int(row.get::<_, i64>(2)?)),
                "float" => crate::properties::normalize_finite_f64(row.get(2)?)
                    .map(PropertyValue::Float)
                    .ok_or(EngineError::Storage),
                "boolean" => match row.get::<_, i64>(3)? {
                    0 => Ok(PropertyValue::Bool(false)),
                    1 => Ok(PropertyValue::Bool(true)),
                    _ => Err(EngineError::Storage),
                },
                _ => Err(EngineError::Storage),
            };
            Ok(decoded)
        })
        .optional()
        .map_err(|_| EngineError::Storage)?
        .transpose()
}

fn load_declaration(
    connection: &Connection,
    class: &str,
    name: &str,
    remaining: &mut usize,
) -> Result<Declaration, EngineError> {
    let mut statement = connection.prepare_cached(
        "SELECT roles,source FROM _fathomdb_projection_registry WHERE entity_class=?1 AND name=?2",
    ).map_err(|_| EngineError::Storage)?;
    let declaration = statement.query_row(rusqlite::params![class,name], |row| {
        let roles = row.get_ref(0)?.as_str()?;
        if !roles.split(',').any(|role| role.trim() == "filterable") {
            return Ok(Err(EngineError::InvalidFilter { reason: "collapse requires a declared filterable property for each returned entity class".into() }));
        }
        let source = row.get_ref(1)?.as_str_or_null()?;
        let source = if class == "node" {
            source.map(|raw| {
                let mut decoder = serde_json::Deserializer::from_str(raw);
                let source = PathSeed { remaining }.deserialize(&mut decoder).map_err(|_| bound_error())?;
                decoder.end().map_err(|_| EngineError::Storage)?;
                Ok::<_,EngineError>(source)
            }).transpose()
        } else { Ok(None) };
        Ok(source.map(|source| Declaration { source }))
    }).optional().map_err(|_| EngineError::Storage)?;
    declaration.ok_or_else(|| EngineError::InvalidFilter {
        reason: "collapse requires a declared filterable property for each returned entity class"
            .into(),
    })?
}

struct PathSeed<'a> {
    remaining: &'a mut usize,
}
impl<'de> DeserializeSeed<'de> for PathSeed<'_> {
    type Value = Vec<String>;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_seq(PathVisitor { remaining: self.remaining })
    }
}
struct PathVisitor<'a> {
    remaining: &'a mut usize,
}
impl<'de> Visitor<'de> for PathVisitor<'_> {
    type Value = Vec<String>;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("bounded object source segments")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        let mut source = Vec::new();
        while let Some(segment) =
            sequence.next_element_seed(SegmentSeed { remaining: self.remaining })?
        {
            *self.remaining = self
                .remaining
                .checked_sub(std::mem::size_of::<String>())
                .ok_or_else(|| serde::de::Error::custom("bounded source path"))?;
            source.reserve_exact(1);
            source.push(segment);
            if source.len() > 128 {
                return Err(serde::de::Error::custom("bounded source depth"));
            }
        }
        Ok(source)
    }
}
struct SegmentSeed<'a> {
    remaining: &'a mut usize,
}
impl<'de> DeserializeSeed<'de> for SegmentSeed<'_> {
    type Value = String;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<String, D::Error> {
        deserializer.deserialize_str(SegmentVisitor { remaining: self.remaining })
    }
}
struct SegmentVisitor<'a> {
    remaining: &'a mut usize,
}
impl Visitor<'_> for SegmentVisitor<'_> {
    type Value = String;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a bounded source segment")
    }
    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<String, E> {
        *self.remaining = self
            .remaining
            .checked_sub(value.len())
            .ok_or_else(|| E::custom("bounded source path"))?;
        Ok(value.to_owned())
    }
}
