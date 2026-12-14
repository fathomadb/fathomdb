use rusqlite::{Connection, OptionalExtension};

use super::arena::{PhysicalIdentity, ScalarRef};
use super::{bound_error, CollapseOptions};
use crate::EngineError;

pub(crate) struct Declarations {
    node: bool,
    edge: bool,
}

impl Declarations {
    pub(crate) fn load(
        connection: &Connection,
        options: &CollapseOptions,
        nodes_reachable: bool,
        edges_reachable: bool,
    ) -> Result<Self, EngineError> {
        options.validate()?;
        let node = nodes_reachable && filterable(connection, "node", &options.collapse_by)?;
        let edge = edges_reachable && filterable(connection, "edge", &options.collapse_by)?;
        if !node && !edge {
            return Err(EngineError::InvalidFilter {
                reason:
                    "collapse requires a filterable property on at least one reachable entity class"
                        .into(),
            });
        }
        Ok(Self { node, edge })
    }

    pub(crate) fn with_value<R>(
        &self,
        connection: &Connection,
        options: &CollapseOptions,
        identity: PhysicalIdentity,
        use_value: impl FnOnce(&str, Option<ScalarRef<'_>>) -> Result<R, EngineError>,
    ) -> Result<R, EngineError> {
        let sql = match identity.class {
            0 => "SELECT scope FROM canonical_nodes WHERE write_cursor=?1 AND state='active' AND superseded_at IS NULL",
            1 => "SELECT scope FROM canonical_edges WHERE write_cursor=?1 AND superseded_at IS NULL",
            2 => "SELECT COALESCE(n.scope,'') FROM search_index si LEFT JOIN canonical_nodes n ON n.write_cursor=si.write_cursor WHERE si.rowid=?1",
            _ => return Err(EngineError::Storage),
        };
        connection
            .query_row(sql, [identity.locator], |row| {
                let scope = row.get_ref(0)?.as_str()?;
                if (identity.class == 0 && self.node) || (identity.class == 1 && self.edge) {
                    Ok(with_cpv(connection, identity, &options.collapse_by, |value| {
                        use_value(scope, value)
                    }))
                } else {
                    Ok(use_value(scope, None))
                }
            })
            .map_err(|_| EngineError::Storage)?
    }
}

fn filterable(connection: &Connection, class: &str, name: &str) -> Result<bool, EngineError> {
    connection
        .query_row(
            "SELECT roles FROM _fathomdb_projection_registry WHERE entity_class=?1 AND name=?2",
            rusqlite::params![class, name],
            |row| {
                let roles = row.get_ref(0)?.as_str()?;
                Ok(roles.split(',').any(|role| role.trim() == "filterable"))
            },
        )
        .optional()
        .map(|value| value.unwrap_or(false))
        .map_err(|_| EngineError::Storage)
}

fn with_cpv<R>(
    connection: &Connection,
    identity: PhysicalIdentity,
    name: &str,
    use_value: impl FnOnce(Option<ScalarRef<'_>>) -> Result<R, EngineError>,
) -> Result<R, EngineError> {
    let mut query = connection.prepare_cached(
        "SELECT value_type,text_val,num_val,bool_val FROM canonical_property_values WHERE entity_class=?1 AND write_cursor=?2 AND attr_name=?3",
    ).map_err(|_| EngineError::Storage)?;
    let mut rows = query
        .query(rusqlite::params![
            if identity.class == 0 { "node" } else { "edge" },
            identity.locator,
            name
        ])
        .map_err(|_| EngineError::Storage)?;
    let Some(row) = rows.next().map_err(|_| EngineError::Storage)? else {
        return use_value(None);
    };
    let tag =
        row.get_ref(0).and_then(|value| Ok(value.as_str()?)).map_err(|_| EngineError::Storage)?;
    let value = match tag {
        "string" => {
            let value = row
                .get_ref(1)
                .and_then(|value| Ok(value.as_str()?))
                .map_err(|_| EngineError::Storage)?;
            if value.len() > 4096 {
                return Err(bound_error());
            }
            if !crate::properties::is_valid_property_string(value) {
                return Err(EngineError::Storage);
            }
            ScalarRef::String(value)
        }
        "integer" => ScalarRef::Int(row.get::<_, i64>(2).map_err(|_| EngineError::Storage)?),
        "float" => ScalarRef::Float(
            crate::properties::normalize_finite_f64(row.get(2).map_err(|_| EngineError::Storage)?)
                .ok_or(EngineError::Storage)?,
        ),
        "boolean" => match row.get::<_, i64>(3).map_err(|_| EngineError::Storage)? {
            0 => ScalarRef::Bool(false),
            1 => ScalarRef::Bool(true),
            _ => return Err(EngineError::Storage),
        },
        _ => return Err(EngineError::Storage),
    };
    use_value(Some(value))
}
