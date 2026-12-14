use rusqlite::types::Value;
use rusqlite::{CachedStatement, Connection, OptionalExtension, ToSql};

use super::arena::PhysicalIdentity;
use super::sources::LexicalInput;
use crate::dependency_closure;
use crate::filter;
use crate::search::SearchReaderError;
use crate::temporal::edge_validity_sql_for_view;

pub(crate) struct Eligibility<'a> {
    node: CachedStatement<'a>,
    edge: CachedStatement<'a>,
    node_params: Vec<Value>,
    edge_params: Vec<Value>,
}
impl<'a> Eligibility<'a> {
    pub(crate) fn new(
        connection: &'a Connection,
        input: &LexicalInput<'_>,
    ) -> Result<Self, SearchReaderError> {
        super::sources::preflight(input)?;
        let mut node_params = vec![Value::Null, Value::Integer(input.view.edge_now())];
        let mut scope = String::new();
        input.scope.append_sql_values("cn.scope", &mut scope, &mut node_params);
        let existence = input.view.node_sql("cn", 2);
        let filter = filter::append_node_eligibility_sql_view(
            connection,
            input.filter,
            "cn",
            &mut node_params,
            &input.view.view,
        )?;
        let dependency = dependency_closure::read_eligibility_sql(
            "cn",
            false,
            false,
            input.view.view.include_out_of_window,
            2,
        );
        let sql=format!("SELECT 1 FROM canonical_nodes cn WHERE cn.write_cursor=?1 AND ?2 IS NOT NULL AND {scope}{existence}{dependency}{filter}");
        let node = connection.prepare_cached(&sql)?;
        drop(sql);
        drop(scope);
        drop(existence);
        drop(filter);
        drop(dependency);
        let mut edge_params = vec![Value::Null, Value::Integer(input.view.edge_now())];
        let mut scope = String::new();
        input.scope.append_sql_values("ce.scope", &mut scope, &mut edge_params);
        let existence = input.view.view.edge_existence_sql("ce");
        let validity = edge_validity_sql_for_view("ce", 2, &input.view.view);
        let dependency = dependency_closure::read_eligibility_sql(
            "ce",
            false,
            false,
            input.view.view.include_out_of_window,
            2,
        );
        let filter = filter::append_edge_eligibility_sql(input.filter, "ce", &mut edge_params);
        let sql=format!("SELECT 1 FROM canonical_edges ce WHERE ce.write_cursor=?1 AND ?2 IS NOT NULL AND {scope}{existence}{validity}{dependency}{filter}");
        let edge = connection.prepare_cached(&sql)?;
        Ok(Self { node, edge, node_params, edge_params })
    }

    pub(crate) fn lookup(
        &mut self,
        cursor: i64,
    ) -> Result<Option<PhysicalIdentity>, SearchReaderError> {
        for (class, query, params) in
            [(0, &mut self.node, &self.node_params), (1, &mut self.edge, &self.edge_params)]
        {
            let cursor_arg: &dyn ToSql = &cursor;
            let found = query
                .query_row(
                    rusqlite::params_from_iter(params.iter().enumerate().map(|(index, value)| {
                        if index == 0 {
                            cursor_arg
                        } else {
                            value as &dyn ToSql
                        }
                    })),
                    |_| Ok(()),
                )
                .optional()?;
            if found.is_some() {
                return Ok(Some(PhysicalIdentity { class, locator: cursor }));
            }
        }
        Ok(None)
    }
}
