use crate::policy::Classification;
use crate::session::Session;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

pub(crate) const CHUNK: usize = 256 * 1024;
pub(crate) const RESPONSE: usize = 2 * 1024 * 1024;
const WORK_TIME: std::time::Duration = std::time::Duration::from_secs(25);

fn is_engine_owned_collection(name: &str) -> bool {
    matches!(
        name,
        "projection_failures"
            | "erasure_pending_redaction"
            | "excise_source_audit"
            | "excise_record_audit"
    )
}
struct CatalogBudget {
    bytes: usize,
    returned: usize,
    partial: bool,
}
impl Default for CatalogBudget {
    fn default() -> Self {
        Self { bytes: 65536, returned: 0, partial: false }
    }
}
impl CatalogBudget {
    fn include(&mut self, value: &Value) -> Result<bool, &'static str> {
        let bytes = serde_json::to_vec(value).map_err(|_| "storage")?.len() + 2;
        if self.returned >= 200 || self.bytes + bytes > RESPONSE {
            self.partial = true;
            return Ok(false);
        }
        self.bytes += bytes;
        self.returned += 1;
        Ok(true)
    }
}
#[derive(Default)]
struct AssociationBudget {
    returned: usize,
    bytes: usize,
    examined: usize,
    partial: bool,
}
impl AssociationBudget {
    fn include(&mut self, value: &Value) -> Result<bool, &'static str> {
        let bytes = serde_json::to_vec(value).map_err(|_| "storage")?.len() + 100;
        if self.returned >= 200 || self.bytes + bytes > RESPONSE - 16384 {
            self.partial = true;
            return Ok(false);
        }
        self.returned += 1;
        self.bytes += bytes;
        Ok(true)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Class {
    Node,
    Edge,
    Current,
    Log,
}
impl Class {
    fn table(self) -> &'static str {
        match self {
            Self::Node => "canonical_nodes",
            Self::Edge => "canonical_edges",
            Self::Current => "operational_state",
            Self::Log => "operational_mutations",
        }
    }
    fn body(self) -> &'static str {
        match self {
            Self::Node | Self::Edge => "body",
            _ => "payload_json",
        }
    }
    fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Node => &[
                "kind",
                "logical_id",
                "source_id",
                "scope",
                "row_kind",
                "state",
                "reason",
                "valid_from",
                "valid_until",
                "superseded_at",
                "importance",
            ],
            Self::Edge => &[
                "kind",
                "logical_id",
                "source_id",
                "scope",
                "from_id",
                "to_id",
                "t_valid",
                "t_invalid",
                "superseded_at",
                "confidence",
                "extractor_model_id",
                "temporal_fallback",
            ],
            _ => &["collection_name", "record_key", "schema_id", "scope"],
        }
    }
    fn canonical(self) -> bool {
        matches!(self, Self::Node | Self::Edge)
    }
    fn label(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Edge => "edge",
            Self::Current => "current",
            Self::Log => "log",
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Filter {
    pub(crate) kind: Option<String>,
    pub(crate) role: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) collection: Option<String>,
    pub(crate) identity: Option<String>,
    pub(crate) attribute: Option<String>,
    #[serde(default)]
    pub(crate) scope: Option<String>,
    #[serde(default)]
    pub(crate) state: Option<String>,
    #[serde(default)]
    pub(crate) property_predicates: Vec<predicates::PredicateWire>,
}

pub(crate) fn browse_query_for_plan(
    class: Class,
    after: i64,
    filter: &Filter,
) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value as SqlValue;
    if let Some(scope) = filter.scope.as_deref() {
        match class {
            Class::Node => (
                "SELECT rowid,write_cursor,scope FROM canonical_nodes INDEXED BY canonical_nodes_scope_cursor_idx WHERE scope=?1 AND write_cursor>?2 ORDER BY write_cursor LIMIT 100000".into(),
                vec![SqlValue::Text(scope.into()), SqlValue::Integer(after)],
            ),
            Class::Edge => (
                "SELECT rowid,write_cursor,scope FROM canonical_edges INDEXED BY canonical_edges_scope_cursor_idx WHERE scope=?1 AND write_cursor>?2 ORDER BY write_cursor LIMIT 100000".into(),
                vec![SqlValue::Text(scope.into()), SqlValue::Integer(after)],
            ),
            Class::Current => {
                if let Some(collection) = filter.collection.as_deref() {
                    (
                        "SELECT rowid,write_cursor,scope FROM operational_state INDEXED BY operational_state_scope_collection_cursor_page_idx WHERE scope=?1 AND collection_name=?2 AND write_cursor>?3 ORDER BY write_cursor LIMIT 100000".into(),
                        vec![
                            SqlValue::Text(scope.into()),
                            SqlValue::Text(collection.into()),
                            SqlValue::Integer(after),
                        ],
                    )
                } else {
                    (
                        "SELECT rowid,write_cursor,scope FROM operational_state INDEXED BY operational_state_write_cursor_idx WHERE write_cursor>?1 AND scope=?2 ORDER BY write_cursor LIMIT 100000".into(),
                        vec![SqlValue::Integer(after), SqlValue::Text(scope.into())],
                    )
                }
            }
            Class::Log => {
                if let Some(collection) = filter.collection.as_deref() {
                    (
                        "SELECT rowid,write_cursor,scope FROM operational_mutations INDEXED BY operational_mutations_scope_collection_id_idx WHERE scope=?1 AND collection_name=?2 AND id>?3 ORDER BY id LIMIT 100000".into(),
                        vec![
                            SqlValue::Text(scope.into()),
                            SqlValue::Text(collection.into()),
                            SqlValue::Integer(after),
                        ],
                    )
                } else {
                    (
                        "SELECT rowid,write_cursor,scope FROM operational_mutations NOT INDEXED WHERE rowid>?1 AND scope=?2 ORDER BY rowid LIMIT 100000".into(),
                        vec![SqlValue::Integer(after), SqlValue::Text(scope.into())],
                    )
                }
            }
        }
    } else {
        let ordering = if class == Class::Log { "rowid" } else { "write_cursor" };
        (
            format!(
                "SELECT rowid,write_cursor,scope FROM {} WHERE {ordering}>?1 ORDER BY {ordering} LIMIT 100000",
                class.table()
            ),
            vec![SqlValue::Integer(after)],
        )
    }
}
#[derive(Clone)]
struct Locator {
    class: Class,
    rowid: i64,
    cursor: i64,
    revision_rowid: Option<i64>,
}
#[derive(Clone)]
struct AttributeLocator {
    origin: Locator,
    rowid: i64,
    name: String,
    visibility: (String, String),
    generation: String,
}
pub(crate) const MAX_GRAPH_CURSORS: usize = 64;
pub(crate) const MAX_RECEIPT_CURSORS: usize = 64;
pub(crate) const MAX_INTEGRITY_CURSORS: usize = 32;

pub(crate) struct GraphCursorEntry {
    pub(crate) raw_cursor: String,
    pub(crate) frozen: fathomdb_engine::FrozenReadContextV1,
    pub(crate) engine_scope: String,
    pub(crate) policy: crate::policy::Policy,
    pub(crate) request_fingerprint: [u8; 32],
}

pub(crate) struct ReceiptCursorEntry {
    pub(crate) scope_filter: Option<String>,
    pub(crate) outcome_filter: Option<String>,
    pub(crate) policy: crate::policy::Policy,
    pub(crate) after_scope: String,
    pub(crate) after_operation_id: String,
}

pub(crate) struct IntegrityCursorEntry {
    pub(crate) engine_cursor: String,
    pub(crate) checks: Vec<String>,
    pub(crate) max_work_units: u32,
    pub(crate) max_findings: u32,
    pub(crate) policy: crate::policy::Policy,
}

pub(crate) struct SafeReadPath {
    pub(crate) path: std::path::PathBuf,
    pub(crate) parent_device: u64,
    pub(crate) parent_inode: u64,
    pub(crate) db_identities: Vec<(u64, u64)>,
}

pub(crate) struct Reader {
    pub(crate) session: Session,
    pub(crate) attachment: String,
    handles: HashMap<String, Locator>,
    attributes: HashMap<String, AttributeLocator>,
    handle_order: VecDeque<String>,
    pub(crate) graph_cursors: HashMap<String, GraphCursorEntry>,
    graph_cursor_order: VecDeque<String>,
    pub(crate) receipt_cursors: HashMap<String, ReceiptCursorEntry>,
    receipt_cursor_order: VecDeque<String>,
    pub(crate) integrity_cursors: HashMap<String, IntegrityCursorEntry>,
    integrity_cursor_order: VecDeque<String>,
    sequence: u64,
}
pub(crate) fn nonce() -> String {
    let mut b = [0_u8; 32];
    getrandom::fill(&mut b).expect("OS random source required");
    b.iter().map(|n| format!("{n:02x}")).collect()
}
impl Reader {
    pub(crate) fn new(session: Session) -> Self {
        Self {
            session,
            attachment: nonce(),
            handles: HashMap::new(),
            attributes: HashMap::new(),
            handle_order: VecDeque::new(),
            graph_cursors: HashMap::new(),
            graph_cursor_order: VecDeque::new(),
            receipt_cursors: HashMap::new(),
            receipt_cursor_order: VecDeque::new(),
            integrity_cursors: HashMap::new(),
            integrity_cursor_order: VecDeque::new(),
            sequence: 0,
        }
    }
    pub(crate) fn clear_integrity_cursors(&mut self) {
        self.integrity_cursors.clear();
        self.integrity_cursor_order.clear();
    }
    pub(crate) fn insert_integrity_cursor_with_handle(
        &mut self,
        handle: String,
        entry: IntegrityCursorEntry,
    ) {
        self.integrity_cursors.insert(handle.clone(), entry);
        self.integrity_cursor_order.push_back(handle);
        while self.integrity_cursors.len() > MAX_INTEGRITY_CURSORS {
            if let Some(old) = self.integrity_cursor_order.pop_front() {
                self.integrity_cursors.remove(&old);
            }
        }
    }
    pub(crate) fn insert_receipt_cursor(&mut self, entry: ReceiptCursorEntry) -> String {
        let handle = format!("r{}", &nonce()[..32]);
        self.receipt_cursors.insert(handle.clone(), entry);
        self.receipt_cursor_order.push_back(handle.clone());
        while self.receipt_cursors.len() > MAX_RECEIPT_CURSORS {
            if let Some(old) = self.receipt_cursor_order.pop_front() {
                self.receipt_cursors.remove(&old);
            }
        }
        handle
    }
    pub(crate) fn clear_graph_cursors(&mut self) {
        self.graph_cursors.clear();
        self.graph_cursor_order.clear();
    }
    pub(crate) fn insert_graph_cursor(&mut self, entry: GraphCursorEntry) -> String {
        let handle = format!("g{}", &nonce()[..32]);
        self.graph_cursors.insert(handle.clone(), entry);
        self.graph_cursor_order.push_back(handle.clone());
        while self.graph_cursors.len() > MAX_GRAPH_CURSORS {
            if let Some(old) = self.graph_cursor_order.pop_front() {
                self.graph_cursors.remove(&old);
            }
        }
        handle
    }
    pub(crate) fn switch_engine_scope(
        &mut self,
        target_scope: &str,
    ) -> Result<(), crate::failure::Failure> {
        if !crate::session::valid_engine_scope(target_scope) {
            return Err(crate::failure::Failure::read("invalid_range"));
        }
        if self.session.engine_scope != target_scope {
            self.clear_graph_cursors();
            self.clear_integrity_cursors();
        }
        self.session.ensure_engine_scope(target_scope)
    }
    fn mint(&mut self, locator: Locator) -> String {
        let handle = nonce();
        self.handles.insert(handle.clone(), locator);
        self.handle_order.push_back(handle.clone());
        while self.handles.len() + self.attributes.len() > 4000 {
            if let Some(old) = self.handle_order.pop_front() {
                self.handles.remove(&old);
                self.attributes.remove(&old);
            }
        }
        handle
    }
    fn mint_attribute(&mut self, locator: AttributeLocator) -> String {
        let handle = nonce();
        self.attributes.insert(handle.clone(), locator);
        self.handle_order.push_back(handle.clone());
        while self.handles.len() + self.attributes.len() > 4000 {
            if let Some(old) = self.handle_order.pop_front() {
                self.handles.remove(&old);
                self.attributes.remove(&old);
            }
        }
        handle
    }
    fn attribute_chunk(
        &mut self,
        handle: &str,
        field: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Value, &'static str> {
        let locator = self.attributes.get(handle).cloned().ok_or("reference_expired")?;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (origin, classification) = Self::summary(&c, &locator.origin, self.session.policy)?;
        if !self.session.policy.permits(classification) {
            return Err("refused");
        }
        if context["visibility_generation"].as_str() != Some(locator.visibility.0.as_str())
            || context["visibility_nonce"].as_str() != Some(locator.visibility.1.as_str())
            || context["projection_generation"].as_str() != Some(locator.generation.as_str())
        {
            return Err("reference_expired");
        }
        let column = match field {
            "body" => "attr_value",
            "attribute_name" => "attr_name",
            _ => return Err("unsupported_field"),
        };
        let exists:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM canonical_attributes WHERE rowid=?1 AND write_cursor=?2 AND attr_name=?3)",params![locator.rowid,locator.origin.cursor,locator.name],|r|r.get(0)).map_err(|_|"storage")?;
        if !exists {
            return Err("reference_expired");
        }
        let value = crate::window::Column::open(&c, "canonical_attributes", column, locator.rowid)?;
        let total = value.len();
        let bytes = value.read(offset, limit)?;
        if total.is_some_and(|n| offset > n) {
            return Err("invalid_range");
        }
        let (text, n) = utf8_prefix(bytes.as_deref().unwrap_or_default(), limit)?;
        if n == 0 && total.is_some_and(|total| offset < total) {
            return Err("invalid_utf8_boundary");
        }
        Ok(
            json!({"status":"complete","state":if total.is_none(){"null"}else if total==Some(0){"empty"}else{"value"},"text":text,"offset":offset.to_string(),"total_bytes":total.map(|n|n.to_string()),"continuation":if offset+n<total.unwrap_or(0){Some((offset+n).to_string())}else{None},"context":Self::finished(context),"attribute":{"class":"attribute","attribute_name":locator.name,"origin":origin}}),
        )
    }
    fn context(&mut self, c: &crate::session::ReadConnection) -> Result<Value, &'static str> {
        self.sequence += 1;
        let(generation,state):(String,String)=c.query_row("SELECT CAST(generation AS TEXT),state_nonce FROM _fathomdb_read_visibility_state WHERE singleton=1",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|"attachment_expired")?;
        let projection:String=c.query_row("SELECT generation_id FROM _fathomdb_projection_generation_current WHERE singleton=1",[],|r|r.get(0)).map_err(|_|"attachment_expired")?;
        let dependency:String=c.query_row("SELECT value FROM _fathomdb_open_state WHERE key='_fathomdb_dependency_generation'",[],|r|r.get(0)).map_err(|_|"attachment_expired")?;
        Ok(
            json!({"operation":self.sequence.to_string(),"route":"inspector_current_layout","database":self.session.database_id,"attachment":self.attachment,"build":crate::process::BUILD,"protocol":1,"read_started_epoch_ms":c.started_epoch_ms.to_string(),"read_time_epoch_s":c.at_epoch_s.to_string(),"visibility_generation":generation,"visibility_nonce":state,"projection_generation":projection,"dependency_generation":dependency,"write_boundary":{"state":"unknown","reason":"Engine authority not supplied by this route"},"snapshot":"this_request_only","composition":if self.session.cached_cpu{"sealed-cache-cpu-v1"}else{"cleared-env-v2"}}),
        )
    }
    fn finished(mut context: Value) -> Value {
        context["read_ended_epoch_ms"] = json!(crate::session::epoch_ms().to_string());
        context
    }
    fn preview(
        c: &rusqlite::Connection,
        table: &str,
        column: &str,
        rowid: i64,
        characters: usize,
    ) -> Result<Option<String>, &'static str> {
        let value = crate::window::Column::open(c, table, column, rowid)?;
        let bytes = value.read(0, (characters * 4).min(CHUNK))?;
        bytes
            .map(|bytes| {
                utf8_prefix(&bytes, bytes.len())
                    .map(|(text, _)| text.chars().take(characters).collect())
            })
            .transpose()
    }
    fn summary(
        c: &crate::session::ReadConnection,
        locator: &Locator,
        policy: crate::policy::Policy,
    ) -> Result<(Value, Classification), &'static str> {
        let mut remaining = usize::MAX;
        Self::summary_fields_budget(
            c,
            locator,
            locator.class.fields(),
            Some(policy),
            &mut remaining,
        )
    }
    fn inventory_summary(
        c: &crate::session::ReadConnection,
        locator: &Locator,
    ) -> Result<(Value, Classification), &'static str> {
        Self::summary_fields(
            c,
            locator,
            if locator.class.canonical() {
                &["kind", "logical_id", "source_id", "scope"]
            } else {
                &["collection_name", "scope"]
            },
        )
    }
    fn summary_fields(
        c: &crate::session::ReadConnection,
        locator: &Locator,
        columns: &[&str],
    ) -> Result<(Value, Classification), &'static str> {
        let mut remaining = usize::MAX;
        Self::summary_fields_budget(c, locator, columns, None, &mut remaining)
    }
    fn summary_fields_budget(
        c: &crate::session::ReadConnection,
        locator: &Locator,
        columns: &[&str],
        properties_policy: Option<crate::policy::Policy>,
        remaining: &mut usize,
    ) -> Result<(Value, Classification), &'static str> {
        if *remaining == 0 {
            return Err("budget_exhausted");
        }
        *remaining -= 1;
        let class = locator.class;
        let entries=columns.iter().map(|col|format!("'{col}',CASE WHEN octet_length({col})<=16384 THEN substr(CAST({col} AS TEXT),1,4096) END,'{col}_bytes',octet_length({col}),'{col}_storage',typeof({col})")).collect::<Vec<_>>().join(",");
        let fetched: Option<(String, String)> = c
            .query_row(
                &format!(
                    "SELECT json_object({entries}),scope FROM {} WHERE rowid=?1 AND write_cursor=?2",
                    class.table()
                ),
                params![locator.rowid, locator.cursor],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|_| "storage")?;
        let (text, row_scope) = fetched.ok_or("unavailable")?;
        let mut record: Value = serde_json::from_str(&text).map_err(|_| "storage")?;
        for column in columns {
            if record[format!("{column}_storage")] == "real" {
                let value = crate::window::Column::open(c, class.table(), column, locator.rowid)?;
                let bytes = value.read(0, CHUNK)?.ok_or("storage")?;
                record[*column] =
                    json!(String::from_utf8(bytes).map_err(|_| "unsupported_value_encoding")?);
                record[format!("{column}_bytes")] = json!(value.len());
                record[format!("{column}_representation")] =
                    json!("stored_binary64_round_trip; original decimal lexeme unavailable");
            } else if record[format!("{column}_bytes")].as_u64().is_some_and(|n| n > 16384) {
                record[*column] =
                    json!(Self::preview(c, class.table(), column, locator.rowid, 4096)?);
            }
        }
        record["class"] = json!(class);
        record["write_cursor"] = json!(locator.cursor.to_string());
        if class == Class::Log {
            record["entry_id"] = json!(locator.rowid.to_string());
        }
        let mut known = true;
        let mut erased = false;
        let mut inactive = false;
        let mut telemetry = false;
        if class.canonical() {
            let actual:Option<(i64,String,String,String)>=c.query_row("SELECT rowid,substr(revision_id,1,4096),artifact_role,completeness FROM _fathomdb_artifact_revisions WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",params![row_scope,class.label(),locator.cursor],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|_|"storage")?;
            if actual.as_ref().map(|r| r.0) != locator.revision_rowid {
                return Err("reference_expired");
            }
            if let Some((_, revision, role, complete)) = actual {
                record["revision_id"] = json!(revision);
                record["artifact_role"] = json!(role);
                record["completeness"] = json!(complete);
            } else {
                record["revision_id"] = Value::Null;
                record["artifact_role"] = json!("unknown");
                record["completeness"] = json!("unknown");
            }
            let lifecycle = if class == Class::Node {
                "superseded_at IS NOT NULL OR state!='active' OR (valid_from IS NOT NULL AND valid_from>?3) OR (valid_until IS NOT NULL AND valid_until<=?3)"
            } else {
                "superseded_at IS NOT NULL OR (t_invalid IS NOT NULL AND t_invalid<=?3)"
            };
            let known_fields = if class == Class::Node {
                "state IN ('active','pending','deleted') AND typeof(valid_from) IN ('null','integer') AND typeof(valid_until) IN ('null','integer') AND typeof(superseded_at) IN ('null','integer')"
            } else {
                "typeof(t_valid) IN ('null','integer') AND typeof(t_invalid) IN ('null','integer') AND typeof(superseded_at) IN ('null','integer')"
            };
            (inactive,known)=c.query_row(&format!("SELECT {lifecycle},COALESCE({known_fields},0) FROM {} WHERE rowid=?1 AND write_cursor=?2",class.table()),params![locator.rowid,locator.cursor,c.at_epoch_s],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|"storage")?;
            let closure_sql = "SELECT d.cause FROM _fathomdb_artifact_revisions owner JOIN _fathomdb_source_dependencies dep ON dep.scope=owner.scope AND dep.derived_revision_id=owner.revision_id JOIN _fathomdb_source_links link ON link.scope=owner.scope AND link.artifact_revision_id=owner.revision_id JOIN _fathomdb_source_links origin ON origin.scope=owner.scope AND origin.artifact_revision_id=link.source_revision_id JOIN _fathomdb_dependency_closures d ON d.scope=owner.scope AND d.phase!='complete' AND ((d.root_kind='source_revision' AND d.root_value=link.source_revision_id) OR (d.root_kind='source_bucket' AND d.root_value=origin.source_id)) WHERE owner.scope=?1 AND owner.artifact_class=?2 AND owner.write_cursor=?3 LIMIT 100001";
            let mut statement = c.prepare(closure_sql).map_err(|_| "storage")?;
            let mut rows = statement
                .query(params![row_scope, class.label(), locator.cursor])
                .map_err(|_| "storage")?;
            let mut count = 0;
            while let Some(row) = rows.next().map_err(|_| "storage")? {
                if *remaining == 0 {
                    return Err("budget_exhausted");
                }
                *remaining -= 1;
                count += 1;
                if count > 100000 {
                    known = false;
                    break;
                }
                let cause: String = row.get(0).map_err(|_| "storage")?;
                match cause.as_str() {
                    "purged" | "source_erased" => erased = true,
                    "soft_deleted" | "superseded" => inactive = true,
                    _ => known = false,
                }
            }
            // Queued maintenance intent retains an exact cursor cut without logical removal.
            let queued = c.queued_erasure_contains(locator.cursor)?;
            erased |= queued;
            record["queued_physical_erasure"] = json!(queued);
            record["engine_owned"] =
                json!(record["source_id"].as_str().is_some_and(|s| s.starts_with("_engine:")));
            if class == Class::Node {
                record["structural_role"] = record["row_kind"].take();
                record["structural_role_bytes"] = record["row_kind_bytes"].take();
                record["structural_role_storage"] = record["row_kind_storage"].take();
                record.as_object_mut().ok_or("storage")?.remove("row_kind");
                record.as_object_mut().ok_or("storage")?.remove("row_kind_bytes");
                record.as_object_mut().ok_or("storage")?.remove("row_kind_storage");
            }
        } else {
            telemetry = record["collection_name"] == "erasure_pending_redaction";
            record["mode"] =
                json!(if class == Class::Log { "append_only_log" } else { "latest_state" });
            record["engine_owned"] =
                json!(record["collection_name"].as_str().is_some_and(is_engine_owned_collection));
        }
        record["inactive_or_history"] = json!(inactive);
        record["retained_erasure_pending"] = json!(erased);
        record["telemetry_payload"] = json!(telemetry);
        let classification = Classification { inactive, erased, telemetry, known };
        if class.canonical() {
            if let Some(policy) = properties_policy {
                if policy.permits(classification) {
                    let (mut preview, bytes, storage): (Option<String>, Option<i64>, String) = c
                        .query_row(
                            &format!(
                                "SELECT CASE WHEN octet_length(properties)<=16384 THEN substr(CAST(properties AS TEXT),1,4096) END,octet_length(properties),typeof(properties) FROM {} WHERE rowid=?1 AND write_cursor=?2",
                                class.table()
                            ),
                            params![locator.rowid, locator.cursor],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .map_err(|_| "storage")?;
                    if bytes.is_some_and(|n| n > 16384) {
                        preview =
                            Self::preview(c, class.table(), "properties", locator.rowid, 4096)?;
                    }
                    record["properties_status"] = json!("available");
                    record["properties"] = json!(preview);
                    record["properties_bytes"] = json!(bytes);
                    record["properties_storage"] = json!(storage);
                } else {
                    record["properties_status"] = json!("refused");
                }
            }
        }
        Ok((record, classification))
    }
    fn display_preview(
        c: &crate::session::ReadConnection,
        locator: &Locator,
        deadline: std::time::Instant,
        budget: &mut usize,
    ) -> Result<Value, &'static str> {
        if std::time::Instant::now() >= deadline {
            return Err("budget_exhausted");
        }
        let unavailable = |state: &str| json!({"state":state,"text":null,"field":null,"complete":false,"source":"bounded_stored_json_field"});
        let inspect = |column_name: &str,
                       budget: &mut usize|
         -> Result<(Option<Value>, &'static str), &'static str> {
            let column =
                crate::window::Column::open(c, locator.class.table(), column_name, locator.rowid)?;
            let Some(total) = column.len() else {
                return Ok((None, "null"));
            };
            if total > 4096 {
                return Ok((None, "oversize_not_inspected"));
            }
            if total > *budget {
                return Ok((None, "preview_budget_exhausted"));
            }
            *budget -= total;
            let bytes = column.read(0, total)?.ok_or("unavailable")?;
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                return Ok((None, "no_display_field"));
            };
            for field in ["title", "name"] {
                if let Some(text) =
                    value.get(field).and_then(Value::as_str).filter(|v| !v.trim().is_empty())
                {
                    let preview = text.chars().take(120).collect::<String>();
                    return Ok((
                        Some(
                            json!({"state":"available","text":preview,"field":field,"complete":text.chars().count()<=120,"source":"bounded_stored_json_field"}),
                        ),
                        "available",
                    ));
                }
            }
            Ok((None, "no_display_field"))
        };
        let (body_preview, body_state) = inspect(locator.class.body(), budget)?;
        if let Some(found) = body_preview {
            return Ok(found);
        }
        if locator.class.canonical() {
            if std::time::Instant::now() >= deadline {
                return Err("budget_exhausted");
            }
            let (props_preview, props_state) = inspect("properties", budget)?;
            if let Some(found) = props_preview {
                return Ok(found);
            }
            if matches!(body_state, "no_display_field" | "null") && props_state != "null" {
                return Ok(unavailable(props_state));
            }
        }
        Ok(unavailable(body_state))
    }
    fn sample_fields(
        c: &crate::session::ReadConnection,
        locator: &Locator,
        deadline: std::time::Instant,
        budget: &mut usize,
    ) -> Result<Value, &'static str> {
        if std::time::Instant::now() >= deadline {
            return Err("budget_exhausted");
        }
        let value = crate::window::Column::open(
            c,
            locator.class.table(),
            locator.class.body(),
            locator.rowid,
        )?;
        let total = value.len();
        let unknown = |state: &str, inspected: bool| json!({"state":state,"inspected":inspected,"names":[],"root_kind":null,"complete_for_this_record":false});
        let Some(total) = total else {
            return Ok(unknown("null", false));
        };
        if total > 65536 {
            return Ok(unknown("oversize_not_inspected", false));
        }
        if total > *budget {
            return Err("budget_exhausted");
        }
        *budget -= total;
        let body = value.read(0, total)?.ok_or("unavailable")?;
        if body.is_empty() {
            return Ok(unknown("empty", true));
        }
        let parsed = crate::tree::children_until(
            |offset, limit| Ok(body[offset..body.len().min(offset + limit)].to_vec()),
            body.len(),
            0,
            None,
            deadline,
            total,
        );
        let tree = match parsed {
            Ok(tree) => tree,
            Err("budget_exhausted") => return Err("budget_exhausted"),
            Err(_) => return Ok(unknown("text_or_unsupported_structure", true)),
        };
        let mut names = vec![];
        let mut complete = tree["status"] == "complete";
        let items = tree["items"].as_array().ok_or("storage")?;
        if items.len() > 20 {
            complete = false;
        }
        if tree["kind"] == "object" {
            for item in items.iter().take(20) {
                let range = &item["key_range"];
                let start = range["start"]
                    .as_str()
                    .ok_or("storage")?
                    .parse::<usize>()
                    .map_err(|_| "storage")?;
                let end = range["end"]
                    .as_str()
                    .ok_or("storage")?
                    .parse::<usize>()
                    .map_err(|_| "storage")?;
                match body
                    .get(start..end)
                    .and_then(|bytes| serde_json::from_slice::<String>(bytes).ok())
                {
                    Some(name) => names.push(name),
                    None => complete = false,
                }
            }
        }
        if std::time::Instant::now() >= deadline {
            return Err("budget_exhausted");
        }
        Ok(
            json!({"state":if complete{"observed"}else{"partial"},"inspected":true,"root_kind":tree["kind"],"names":names,"complete_for_this_record":complete,"field_limit":20,"absence_proof":false}),
        )
    }
    fn attribute_matches(
        c: &rusqlite::Connection,
        cursor: i64,
        name: &str,
        examined: &mut usize,
        attributes: &mut usize,
    ) -> Result<bool, &'static str> {
        let remaining = 100000_usize.saturating_sub(*examined);
        if remaining == 0 {
            return Err("budget_exhausted");
        }
        let mut statement=c.prepare("SELECT rowid,octet_length(attr_name) FROM canonical_attributes INDEXED BY canonical_attributes_cursor_idx WHERE write_cursor=?1 ORDER BY rowid LIMIT ?2").map_err(|_|"storage")?;
        let mut rows = statement.query(params![cursor, remaining as i64]).map_err(|_| "storage")?;
        let mut scanned = 0;
        while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
            *examined += 1;
            *attributes += 1;
            scanned += 1;
            let rowid: i64 = row.get(0).map_err(|_| "storage")?;
            let length: Option<i64> = row.get(1).map_err(|_| "storage")?;
            if length != Some(name.len() as i64) {
                continue;
            }
            let value = crate::window::Column::open(c, "canonical_attributes", "attr_name", rowid)?;
            let mut matches = true;
            for (index, expected) in name.as_bytes().chunks(CHUNK).enumerate() {
                if value.read(index * CHUNK, CHUNK)?.as_deref() != Some(expected) {
                    matches = false;
                    break;
                }
            }
            if matches {
                return Ok(true);
            }
        }
        if scanned == remaining {
            Err("budget_exhausted")
        } else {
            Ok(false)
        }
    }
    pub(crate) fn page(
        &mut self,
        class: Class,
        after: i64,
        limit: usize,
        filter: Filter,
    ) -> Result<Value, &'static str> {
        self.browse(class, after, limit, filter, false)
    }
    pub(crate) fn sample(
        &mut self,
        class: Class,
        after: i64,
        filter: Filter,
    ) -> Result<Value, &'static str> {
        self.browse(class, after, 10, filter, true)
    }
    pub(crate) fn validate_browse_filter_shape(
        class: Class,
        filter: &Filter,
    ) -> Result<Vec<fathomdb_engine::PropertyPredicate>, &'static str> {
        if filter.scope.as_ref().is_some_and(|s| s.len() > 65536)
            || (class.canonical() && filter.collection.is_some())
            || (!class.canonical()
                && (filter.kind.is_some()
                    || filter.role.is_some()
                    || filter.source.is_some()
                    || !filter.property_predicates.is_empty()))
            || (class != Class::Node
                && (filter.role.is_some() || filter.attribute.is_some() || filter.state.is_some()))
        {
            return Err("unsupported_constraint");
        }
        if let Some(ref state) = filter.state {
            if !matches!(state.as_str(), "active" | "pending" | "deleted") {
                return Err("invalid_range");
            }
        }
        predicates::parse_predicates(&filter.property_predicates)
    }
    pub(crate) fn validate_browse_filter(
        &self,
        class: Class,
        filter: &Filter,
    ) -> Result<Vec<fathomdb_engine::PropertyPredicate>, &'static str> {
        let parsed = Self::validate_browse_filter_shape(class, filter)?;
        if !class.canonical()
            && !self.session.policy.show_payloads
            && filter.identity.is_some()
            && filter.collection.as_deref() == Some("erasure_pending_redaction")
        {
            return Err("refused");
        }
        Ok(parsed)
    }
    fn browse(
        &mut self,
        class: Class,
        after: i64,
        limit: usize,
        filter: Filter,
        sample: bool,
    ) -> Result<Value, &'static str> {
        let deadline = std::time::Instant::now() + WORK_TIME;
        if after < 0 || limit == 0 || limit > 200 {
            return Err("unsupported_constraint");
        }
        let parsed_property_predicates = self.validate_browse_filter(class, &filter)?;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (browse_sql, browse_params) = browse_query_for_plan(class, after, &filter);
        let mut statement = c.prepare(&browse_sql).map_err(|_| "storage")?;
        let mut rows = statement
            .query(rusqlite::params_from_iter(browse_params.iter()))
            .map_err(|_| "storage")?;
        let mut items = vec![];
        let mut examined = 0;
        let mut last = after;
        let mut bytes = 0;
        let mut status = "complete";
        let mut unknown_classification = 0;
        let mut attribute_examined = 0;
        let mut attribute_budget_exhausted = false;
        let mut time_capped = false;
        let mut content_budget = 10 * 65536_usize;
        let mut inspected = 0;
        let mut skipped = std::collections::BTreeMap::<String, usize>::new();
        while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
            if std::time::Instant::now() >= deadline {
                status = "partial";
                time_capped = true;
                break;
            }
            if examined >= 100000 {
                status = "partial";
                break;
            }
            examined += 1;
            let rowid: i64 = row.get(0).map_err(|_| "storage")?;
            let cursor: i64 = row.get(1).map_err(|_| "storage")?;
            let row_scope: String = row.get(2).map_err(|_| "storage")?;
            let position = if class == Class::Log { rowid } else { cursor };
            let revision_rowid = if class.canonical() {
                c.query_row(
                    "SELECT rowid FROM _fathomdb_artifact_revisions WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                    params![row_scope, class.label(), cursor],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "storage")?
            } else {
                None
            };
            let locator = Locator { class, rowid, cursor, revision_rowid };
            let (mut item, classification) = Self::summary(&c, &locator, self.session.policy)?;
            if classification.inactive && self.session.policy.no_show_inactive {
                last = position;
                continue;
            }
            if !classification.known {
                unknown_classification += 1;
                last = position;
                continue;
            }
            if let Some(ref target_state) = filter.state {
                if item["state"].as_str() != Some(target_state.as_str()) {
                    last = position;
                    continue;
                }
            }
            if classification.telemetry
                && !self.session.policy.show_payloads
                && filter.identity.is_some()
            {
                last = position;
                continue;
            }
            let matching = if class.canonical() {
                c.query_row(
                    &format!("SELECT CASE WHEN ?2 IS NULL THEN 1 WHEN octet_length(kind)!=octet_length(?2) THEN 0 ELSE COALESCE(kind=?2,0) END AND CASE WHEN ?3 IS NULL THEN 1 WHEN octet_length({role})!=octet_length(?3) THEN 0 ELSE COALESCE({role}=?3,0) END AND CASE WHEN ?4 IS NULL THEN 1 WHEN octet_length(source_id)!=octet_length(?4) THEN 0 ELSE COALESCE(source_id=?4,0) END AND CASE WHEN ?5 IS NULL THEN 1 WHEN octet_length(logical_id)!=octet_length(?5) THEN 0 ELSE COALESCE(logical_id=?5,0) END FROM {} WHERE rowid=?1",class.table(),role=if class==Class::Node{"row_kind"}else{"NULL"}),
                    params![rowid,filter.kind,filter.role,filter.source,filter.identity],
                    |r|r.get::<_,bool>(0),
                )
            } else {
                c.query_row(
                    &format!("SELECT CASE WHEN ?2 IS NULL THEN 1 WHEN octet_length(collection_name)!=octet_length(?2) THEN 0 ELSE COALESCE(collection_name=?2,0) END AND CASE WHEN ?3 IS NULL THEN 1 WHEN octet_length(record_key)!=octet_length(?3) THEN 0 ELSE COALESCE(record_key=?3,0) END FROM {} WHERE rowid=?1",class.table()),
                    params![rowid,filter.collection,filter.identity],
                    |r|r.get::<_,bool>(0),
                )
            }.map_err(|_| "storage")?;
            if !matching {
                last = position;
                continue;
            }
            if let Some(name) = &filter.attribute {
                match Self::attribute_matches(
                    &c,
                    cursor,
                    name,
                    &mut examined,
                    &mut attribute_examined,
                ) {
                    Ok(true) => {}
                    Ok(false) => {
                        last = position;
                        continue;
                    }
                    Err("budget_exhausted") => {
                        status = "partial";
                        attribute_budget_exhausted = true;
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            if !parsed_property_predicates.is_empty() {
                if !self.session.policy.permits(classification) {
                    last = position;
                    continue;
                }
                match Self::property_predicates_match(
                    &c,
                    class,
                    cursor,
                    &parsed_property_predicates,
                    deadline,
                    &mut examined,
                ) {
                    Ok(true) => {}
                    Ok(false) => {
                        last = position;
                        continue;
                    }
                    Err("budget_exhausted") => {
                        status = "partial";
                        if std::time::Instant::now() >= deadline {
                            time_capped = true;
                        }
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            if items.len() == limit {
                status = "partial";
                break;
            }
            item["payload_status"] = json!(if self.session.policy.permits(classification) {
                "available"
            } else {
                "refused"
            });
            if classification.telemetry && !self.session.policy.show_payloads {
                item["record_key"] = Value::Null;
            }
            if class.canonical() && !sample && self.session.policy.permits(classification) {
                item["display_preview"] =
                    Self::display_preview(&c, &locator, deadline, &mut content_budget)?;
            }
            if sample {
                let observation = if self.session.policy.permits(classification) {
                    Self::sample_fields(&c, &locator, deadline, &mut content_budget)?
                } else {
                    json!({"state":"refused","inspected":false,"names":[],"root_kind":null,"complete_for_this_record":false})
                };
                if observation["inspected"] == true {
                    inspected += 1;
                } else {
                    *skipped
                        .entry(observation["state"].as_str().unwrap_or("unknown").to_string())
                        .or_default() += 1;
                }
                item["field_observation"] = observation;
            }
            let size = serde_json::to_vec(&item).map_err(|_| "storage")?.len() + 100;
            if bytes + size > RESPONSE - 16384 {
                status = "partial";
                break;
            }
            bytes += size;
            last = position;
            item["handle"] = json!(self.mint(locator));
            items.push(item);
        }
        if examined >= 100000 {
            status = "partial";
        }
        let continuation = if status == "partial" && !attribute_budget_exhausted {
            Some(last.to_string())
        } else {
            None
        };
        if unknown_classification > 0 {
            status = "partial";
        }
        Ok(
            json!({"status":status,"items":items,"context":Self::finished(context),"scope":{"class":class,"filter":filter,"identity_lookup_excluded_namespaces":if !class.canonical()&&!self.session.policy.show_payloads&&filter.identity.is_some(){vec!["erasure_pending_redaction"]}else{vec![]},"sample":if sample{Some(json!({"selection":"first_matching_retained_records","record_limit":10,"field_limit":20,"content_per_record_bytes":65536,"content_bytes_inspected":10*65536-content_budget,"payloads_inspected":inspected,"payloads_skipped":skipped,"absence_proof":false,"meaning":"observed content fields; not a registered schema"}))}else{None},"policy":self.session.policy,"ordering":if class==Class::Log{"entry_id_ascending"}else{"write_cursor_ascending"},"limit":limit,"examined":examined,"attribute_examined":attribute_examined,"attribute_constraint_meaning":if filter.attribute.is_some(){Some("stored_scalar_materialization_presence; no body-field absence or readiness proof")}else{None},"property_predicate_meaning":if !parsed_property_predicates.is_empty(){Some("projected_filterable_canonical_property_values_only")}else{None},"unknown_classification":unknown_classification,"returned":items.len(),"continuation":continuation,"work_deadline_millis":WORK_TIME.as_millis(),"reason":if time_capped{Some("operation_work_deadline")}else if attribute_budget_exhausted{Some("attribute_scan_budget_exhausted")}else if unknown_classification>0{Some("unknown_classification")}else if status=="partial"{Some("page_or_work_or_byte_cap")}else{None}}}),
        )
    }
    fn property_predicates_match(
        c: &crate::session::ReadConnection,
        class: Class,
        cursor: i64,
        preds: &[fathomdb_engine::PropertyPredicate],
        deadline: std::time::Instant,
        examined: &mut usize,
    ) -> Result<bool, &'static str> {
        use fathomdb_engine::PropertyValue;
        use rusqlite::types::ValueRef;
        let map_err = |err: rusqlite::Error| {
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
                "budget_exhausted"
            } else {
                "storage"
            }
        };
        let mut stmt = c
            .prepare_cached(
                "SELECT CASE WHEN octet_length(attr_name)<=4096 THEN attr_name END, \
                        value_type, \
                        CASE WHEN text_val IS NULL OR octet_length(text_val)<=65536 THEN text_val END, \
                        octet_length(text_val), \
                        num_val, \
                        bool_val \
                 FROM canonical_property_values \
                 WHERE entity_class=?1 AND write_cursor=?2",
            )
            .map_err(map_err)?;
        let mut rows = stmt.query(params![class.label(), cursor]).map_err(map_err)?;
        let mut props = std::collections::BTreeMap::<String, PropertyValue>::new();
        while let Some(row) = rows.next().map_err(map_err)? {
            if std::time::Instant::now() >= deadline || *examined >= 100000 {
                return Err("budget_exhausted");
            }
            *examined += 1;
            let attr_name: Option<String> = row.get(0).map_err(map_err)?;
            let Some(attr_name) = attr_name else {
                continue;
            };
            let value_type: String = row.get(1).map_err(map_err)?;
            match value_type.as_str() {
                "string" => {
                    let text_val: Option<String> = row.get(2).map_err(map_err)?;
                    let text_len: Option<i64> = row.get(3).map_err(map_err)?;
                    if text_len.is_some_and(|n| n > 65536) {
                        return Err("budget_exhausted");
                    }
                    if let Some(s) = text_val {
                        props.insert(attr_name, PropertyValue::String(s));
                    }
                }
                "integer" => {
                    if let ValueRef::Integer(i) = row.get_ref(4).map_err(map_err)? {
                        props.insert(attr_name, PropertyValue::Int(i));
                    }
                }
                "float" => match row.get_ref(4).map_err(map_err)? {
                    ValueRef::Real(f) if f.is_finite() => {
                        props.insert(
                            attr_name,
                            PropertyValue::Float(if f == 0.0 { 0.0 } else { f }),
                        );
                    }
                    ValueRef::Integer(i) => {
                        props.insert(attr_name, PropertyValue::Float(i as f64));
                    }
                    _ => {}
                },
                "boolean" => {
                    if let Some(b) = row.get::<_, Option<i64>>(5).map_err(map_err)? {
                        props.insert(attr_name, PropertyValue::Bool(b != 0));
                    }
                }
                _ => {}
            }
        }
        Ok(preds.iter().all(|p| predicates::eval_property_predicate(&props, p)))
    }
    pub(crate) fn check_many(
        &mut self,
        handle: Option<&str>,
        handles: &[String],
        metadata_handles: &[String],
    ) -> Result<Value, &'static str> {
        let count = handles.len() + metadata_handles.len() + usize::from(handle.is_some());
        if count > 201 {
            return Err("invalid_range");
        }
        let deadline = std::time::Instant::now() + WORK_TIME;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let mut remaining = 100000;
        for (handle, content) in handle
            .into_iter()
            .chain(handles.iter().map(String::as_str))
            .map(|h| (h, true))
            .chain(metadata_handles.iter().map(|h| (h.as_str(), false)))
        {
            if std::time::Instant::now() >= deadline {
                return Err("budget_exhausted");
            }
            let attribute = self.attributes.get(handle);
            let locator = match attribute {
                Some(attribute) => &attribute.origin,
                None => self.handles.get(handle).ok_or("reference_expired")?,
            };
            let (_, classification) = Self::summary_fields_budget(
                &c,
                locator,
                if locator.class.canonical() {
                    &["kind", "logical_id", "source_id"]
                } else {
                    &["collection_name"]
                },
                None,
                &mut remaining,
            )?;
            if !classification.known
                || (classification.inactive && self.session.policy.no_show_inactive)
                || (content && !self.session.policy.permits(classification))
            {
                return Err("refused");
            }
            if let Some(attribute) = attribute {
                if context["visibility_generation"].as_str()
                    != Some(attribute.visibility.0.as_str())
                    || context["visibility_nonce"].as_str() != Some(attribute.visibility.1.as_str())
                    || context["projection_generation"].as_str()
                        != Some(attribute.generation.as_str())
                {
                    return Err("reference_expired");
                }
                let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM canonical_attributes WHERE rowid=?1 AND write_cursor=?2 AND attr_name=?3)", params![attribute.rowid, locator.cursor, attribute.name], |r|r.get(0)).map_err(|_|"storage")?;
                if !exists {
                    return Err("reference_expired");
                }
            }
        }
        if std::time::Instant::now() >= deadline {
            return Err("budget_exhausted");
        }
        Ok(
            json!({"status":"complete","context":Self::finished(context),"scope":{"validated":count,"examined":100000-remaining,"limit":201,"snapshot":"this_request_only"}}),
        )
    }
    pub(crate) fn read_vector_retention(c: &rusqlite::Connection) -> Result<String, &'static str> {
        let stored: Option<String> = c
            .query_row(
                "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| "storage")?;
        Ok(stored.unwrap_or_else(|| "all_revisions".to_string()))
    }
    pub(crate) fn read_vector_chunks(
        c: &rusqlite::Connection,
        scope_filter: Option<&str>,
    ) -> Result<Value, &'static str> {
        let (
            total_chunks,
            chunks_with_active_heads,
            live_vectors,
            active_head_vectors,
            non_active_live_vectors,
            dead_slots,
        ): (i64, i64, i64, i64, i64, i64) = match scope_filter {
            Some(scope) => c
                .query_row(
                    "SELECT \
                        COUNT(*), \
                        COALESCE(SUM(CASE WHEN active_head_count > 0 THEN 1 ELSE 0 END), 0), \
                        COALESCE(SUM(MAX(0, live_count)), 0), \
                        COALESCE(SUM(MAX(0, active_head_count)), 0), \
                        COALESCE(SUM(MAX(0, live_count - active_head_count)), 0), \
                        COALESCE(SUM(MAX(0, row_count - live_count)), 0) \
                     FROM _fathomdb_vector_chunks \
                     WHERE scope = ?1",
                    params![scope],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .map_err(|_| "storage")?,
            None => c
                .query_row(
                    "SELECT \
                        COUNT(*), \
                        COALESCE(SUM(CASE WHEN active_head_count > 0 THEN 1 ELSE 0 END), 0), \
                        COALESCE(SUM(MAX(0, live_count)), 0), \
                        COALESCE(SUM(MAX(0, active_head_count)), 0), \
                        COALESCE(SUM(MAX(0, live_count - active_head_count)), 0), \
                        COALESCE(SUM(MAX(0, row_count - live_count)), 0) \
                     FROM _fathomdb_vector_chunks",
                    [],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .map_err(|_| "storage")?,
        };
        let total_chunks = u64::try_from(total_chunks.max(0)).unwrap_or(0);
        let chunks_with_active_heads = u64::try_from(chunks_with_active_heads.max(0)).unwrap_or(0);
        let live_vectors = u64::try_from(live_vectors.max(0)).unwrap_or(0);
        let active_head_vectors = u64::try_from(active_head_vectors.max(0)).unwrap_or(0);
        let non_active_live_vectors = u64::try_from(non_active_live_vectors.max(0)).unwrap_or(0);
        let dead_slots = u64::try_from(dead_slots.max(0)).unwrap_or(0);
        Ok(json!({
            "total_chunks": total_chunks,
            "chunks_with_active_heads": chunks_with_active_heads,
            "live_vectors": live_vectors,
            "active_head_vectors": active_head_vectors,
            "non_active_live_vectors": non_active_live_vectors,
            "dead_slots": dead_slots,
        }))
    }
    #[allow(dead_code)]
    pub(crate) fn catalog(&mut self) -> Result<Value, &'static str> {
        self.catalog_scoped(None)
    }
    /// Multi-scope inventory inspection for Inspector UI/API.
    /// Deliberately distinct from SDK `read.catalog()` (supports multi-scope `scopes` discovery,
    /// launch disclosure flags, and `engine.status()` WAL posture); see
    /// `src/inspector/docs/catalog-vs-sdk.md`.
    pub(crate) fn catalog_scoped(
        &mut self,
        scope_filter: Option<&str>,
    ) -> Result<Value, &'static str> {
        if scope_filter.is_some_and(|s| s.len() > 65536) {
            return Err("unsupported_constraint");
        }
        let deadline = std::time::Instant::now() + WORK_TIME;
        let mut time_capped = false;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let mut examined = 0_usize;
        let mut exact = true;
        let mut budget = CatalogBudget::default();
        let mut collections_complete = true;
        let mut projections_complete = true;
        let mut groups_complete = true;
        let mut operational_groups_complete = true;
        let mut scopes_complete = true;
        let mut counts = json!({});
        let mut groups = std::collections::BTreeMap::<String, usize>::new();
        let mut scopes_map = std::collections::BTreeMap::<String, [usize; 4]>::new();
        let mut collections = vec![];
        let mut statement=c.prepare("SELECT rowid,kind,octet_length(name) FROM operational_collections ORDER BY name LIMIT 201").map_err(|_|"storage")?;
        let mut rows = statement.query([]).map_err(|_| "storage")?;
        while let Some(row) = rows.next().map_err(|_| "storage")? {
            if std::time::Instant::now() >= deadline {
                collections_complete = false;
                time_capped = true;
                exact = false;
                break;
            }
            examined += 1;
            if collections.len() == 200 {
                collections_complete = false;
                exact = false;
                break;
            }
            let rowid: i64 = row.get(0).map_err(|_| "storage")?;
            let mode: String = row.get(1).map_err(|_| "storage")?;
            let bytes: i64 = row.get(2).map_err(|_| "storage")?;
            let name = Self::preview(&c, "operational_collections", "name", rowid, 4096)?
                .ok_or("storage")?;
            let complete = bytes as usize == name.len();
            exact &= complete;
            collections_complete &= complete;
            let owned = complete && is_engine_owned_collection(name.as_str());
            let item = json!({"name":name,"name_bytes":bytes.to_string(),"name_complete":complete,"mode":mode,"engine_owned":owned,"payload_status":if name=="erasure_pending_redaction"&&!self.session.policy.show_payloads{"refused"}else{"available"}});
            if !budget.include(&item)? {
                collections_complete = false;
                exact = false;
                break;
            }
            collections.push(item);
        }
        let mut projections = vec![];
        let mut statement=c.prepare("SELECT rowid,vector_declared,octet_length(name),octet_length(roles),octet_length(fts_tokenizer),octet_length(entity_class),octet_length(vector_kinds) FROM _fathomdb_projection_registry ORDER BY name,entity_class LIMIT 201").map_err(|_|"storage")?;
        let mut rows = statement.query([]).map_err(|_| "storage")?;
        while let Some(row) = rows.next().map_err(|_| "storage")? {
            if std::time::Instant::now() >= deadline {
                projections_complete = false;
                time_capped = true;
                exact = false;
                break;
            }
            examined += 1;
            if projections.len() == 200 {
                projections_complete = false;
                exact = false;
                break;
            }
            let rowid: i64 = row.get(0).map_err(|_| "storage")?;
            let vector: bool = row.get(1).map_err(|_| "storage")?;
            let name = Self::preview(&c, "_fathomdb_projection_registry", "name", rowid, 4096)?
                .ok_or("storage")?;
            let roles = Self::preview(&c, "_fathomdb_projection_registry", "roles", rowid, 4096)?
                .ok_or("storage")?;
            let tokenizer =
                Self::preview(&c, "_fathomdb_projection_registry", "fts_tokenizer", rowid, 4096)?;
            let entity_class =
                Self::preview(&c, "_fathomdb_projection_registry", "entity_class", rowid, 4096)?
                    .ok_or("storage")?;
            let vector_kinds =
                Self::preview(&c, "_fathomdb_projection_registry", "vector_kinds", rowid, 4096)?;
            let name_bytes: i64 = row.get(2).map_err(|_| "storage")?;
            let roles_bytes: i64 = row.get(3).map_err(|_| "storage")?;
            let tokenizer_bytes: Option<i64> = row.get(4).map_err(|_| "storage")?;
            let entity_class_bytes: i64 = row.get(5).map_err(|_| "storage")?;
            let vector_kinds_bytes: Option<i64> = row.get(6).map_err(|_| "storage")?;
            let complete = name_bytes as usize == name.len();
            let declaration_complete = complete
                && roles_bytes as usize == roles.len()
                && tokenizer_bytes.map(|n| n as usize) == tokenizer.as_ref().map(|v| v.len())
                && entity_class_bytes as usize == entity_class.len()
                && vector_kinds_bytes.map(|n| n as usize) == vector_kinds.as_ref().map(|v| v.len());
            exact &= declaration_complete;
            projections_complete &= declaration_complete;
            let item = json!({"name":name,"name_bytes":name_bytes.to_string(),"name_complete":complete,"entity_class":entity_class,"roles":roles,"roles_bytes":roles_bytes.to_string(),"recorded_tokenizer":tokenizer,"tokenizer_bytes":tokenizer_bytes.map(|n|n.to_string()),"vector_declared":vector,"vector_kinds":vector_kinds,"vector_kinds_bytes":vector_kinds_bytes.map(|n|n.to_string()),"materialization":"unknown_until_record_check","runtime":if self.session.cached_cpu{"available_cached_cpu"}else{"model_unavailable"}});
            if !budget.include(&item)? {
                projections_complete = false;
                exact = false;
                break;
            }
            projections.push(item);
        }
        let metadata_examined = examined;
        for (class_index, class) in
            [Class::Node, Class::Edge, Class::Current, Class::Log].into_iter().enumerate()
        {
            let remaining = 100000_usize.saturating_sub(examined);
            let mut n = 0;
            let mut logical = std::collections::BTreeSet::new();
            let mut logical_known = true;
            let mut scanned = 0;
            let mut unknown_classification = 0;
            let mut category_capped = false;
            let mut statement = c
                .prepare(&format!(
                    "SELECT rowid,write_cursor,scope FROM {} ORDER BY {} LIMIT ?1",
                    class.table(),
                    if class == Class::Log { "rowid" } else { "write_cursor" }
                ))
                .map_err(|_| "storage")?;
            let mut rows = statement.query([remaining as i64]).map_err(|_| "storage")?;
            while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                if std::time::Instant::now() >= deadline {
                    time_capped = true;
                    category_capped = true;
                    exact = false;
                    scopes_complete = false;
                    break;
                }
                examined += 1;
                scanned += 1;
                let rowid: i64 = row.get(0).map_err(|_| "storage")?;
                let cursor: i64 = row.get(1).map_err(|_| "storage")?;
                let row_scope: String = row.get(2).map_err(|_| "storage")?;
                let revision_rowid = if class.canonical() {
                    c.query_row(
                        "SELECT rowid FROM _fathomdb_artifact_revisions WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                        params![row_scope, class.label(), cursor],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|_| "storage")?
                } else {
                    None
                };
                let (record, classification) =
                    Self::inventory_summary(&c, &Locator { class, rowid, cursor, revision_rowid })?;
                if !classification.known {
                    unknown_classification += 1;
                    groups_complete = false;
                    scopes_complete = false;
                    if !class.canonical() {
                        operational_groups_complete = false;
                    }
                    logical_known = false;
                    continue;
                }
                if classification.inactive && self.session.policy.no_show_inactive {
                    continue;
                }
                if self.session.policy.permits(classification) {
                    if record["scope_bytes"].as_u64() != Some(row_scope.len() as u64) {
                        scopes_complete = false;
                        exact = false;
                    } else if let Some(entry) = scopes_map.get_mut(&row_scope) {
                        entry[class_index] += 1;
                    } else if scopes_map.len() < 200 {
                        let mut counts_for_scope = [0_usize; 4];
                        counts_for_scope[class_index] = 1;
                        scopes_map.insert(row_scope.clone(), counts_for_scope);
                    } else {
                        scopes_complete = false;
                        exact = false;
                    }
                }
                if scope_filter.is_some_and(|target| target != row_scope) {
                    continue;
                }
                n += 1;
                if let Some(id) = record["logical_id"].as_str() {
                    if record["logical_id_bytes"].as_u64().unwrap_or(0) > 4096 {
                        logical_known = false;
                    } else {
                        logical.insert(id.to_string());
                    }
                }
                let group = record[if class.canonical() { "kind" } else { "collection_name" }]
                    .as_str()
                    .unwrap_or("unknown");
                let group_column = if class.canonical() { "kind" } else { "collection_name" };
                if record[format!("{group_column}_bytes")].as_u64() != Some(group.len() as u64) {
                    exact = false;
                    groups_complete = false;
                    if !class.canonical() {
                        operational_groups_complete = false;
                    }
                    continue;
                }
                let key = format!("{}:{group}", class.label());
                if let Some(count) = groups.get_mut(&key) {
                    *count += 1;
                } else if groups.len() < 200 && budget.include(&json!({key.clone():1}))? {
                    groups.insert(key, 1);
                } else {
                    exact = false;
                    groups_complete = false;
                    if !class.canonical() {
                        operational_groups_complete = false;
                    }
                }
            }
            let category_exact = scanned < remaining
                && unknown_classification == 0
                && !category_capped
                && !time_capped;
            if !category_exact {
                exact = false;
                groups_complete = false;
                scopes_complete = false;
                if !class.canonical() {
                    operational_groups_complete = false;
                }
            }
            let unit = match class {
                Class::Node | Class::Edge => "revisions",
                Class::Current => "values",
                Class::Log => "entries",
            };
            counts[class.label()] = json!({unit:n.to_string(),"logical_identities":if class.canonical()&&logical_known{Some(logical.len().to_string())}else{None},"exact":category_exact,"unknown_classification":unknown_classification,"examined":scanned});
        }
        let remaining = 100000_usize.saturating_sub(examined);
        let mut projected = 0;
        let mut projected_unknown = 0;
        let mut scanned = 0;
        let mut statement=c.prepare("SELECT a.write_cursor,n.rowid,r.rowid FROM canonical_attributes a JOIN canonical_nodes n ON n.write_cursor=a.write_cursor LEFT JOIN _fathomdb_artifact_revisions r ON r.scope=n.scope AND r.artifact_class='node' AND r.write_cursor=a.write_cursor WHERE (?1 IS NULL OR n.scope=?1) ORDER BY a.rowid LIMIT ?2").map_err(|_|"storage")?;
        let mut rows =
            statement.query(params![scope_filter, remaining as i64]).map_err(|_| "storage")?;
        while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
            if std::time::Instant::now() >= deadline {
                time_capped = true;
                exact = false;
                break;
            }
            examined += 1;
            scanned += 1;
            let locator = Locator {
                class: Class::Node,
                cursor: row.get(0).map_err(|_| "storage")?,
                rowid: row.get(1).map_err(|_| "storage")?,
                revision_rowid: row.get(2).map_err(|_| "storage")?,
            };
            let (_, policy) = Self::inventory_summary(&c, &locator)?;
            if !policy.known {
                projected_unknown += 1;
                exact = false;
            }
            if policy.known && !(policy.inactive && self.session.policy.no_show_inactive) {
                projected += 1;
            }
        }
        if scanned >= remaining {
            exact = false;
        }
        let attr_exact = scanned < remaining && projected_unknown == 0 && !time_capped;
        let cpv_remaining = 100000_usize.saturating_sub(examined);
        let mut cpv_entries = 0_usize;
        let mut cpv_unknown = 0_usize;
        let mut cpv_scanned = 0_usize;
        let mut statement = c
            .prepare(
                "SELECT p.entity_class,p.write_cursor,CASE WHEN p.entity_class='node' THEN n.rowid ELSE e.rowid END,r.rowid \
                 FROM canonical_property_values p \
                 LEFT JOIN canonical_nodes n ON p.entity_class='node' AND n.write_cursor=p.write_cursor \
                 LEFT JOIN canonical_edges e ON p.entity_class='edge' AND e.write_cursor=p.write_cursor \
                 LEFT JOIN _fathomdb_artifact_revisions r ON r.scope=CASE WHEN p.entity_class='node' THEN n.scope ELSE e.scope END AND r.artifact_class=p.entity_class AND r.write_cursor=p.write_cursor \
                 WHERE (p.entity_class='node' AND n.rowid IS NOT NULL AND (?1 IS NULL OR n.scope=?1)) \
                    OR (p.entity_class='edge' AND e.rowid IS NOT NULL AND (?1 IS NULL OR e.scope=?1)) \
                 ORDER BY p.entity_class,p.write_cursor,p.attr_name LIMIT ?2",
            )
            .map_err(|_| "storage")?;
        let mut rows =
            statement.query(params![scope_filter, cpv_remaining as i64]).map_err(|_| "storage")?;
        while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
            if std::time::Instant::now() >= deadline {
                time_capped = true;
                exact = false;
                break;
            }
            examined += 1;
            cpv_scanned += 1;
            let entity_class: String = row.get(0).map_err(|_| "storage")?;
            let class = match entity_class.as_str() {
                "node" => Class::Node,
                "edge" => Class::Edge,
                _ => {
                    cpv_unknown += 1;
                    exact = false;
                    continue;
                }
            };
            let locator = Locator {
                class,
                cursor: row.get(1).map_err(|_| "storage")?,
                rowid: row.get(2).map_err(|_| "storage")?,
                revision_rowid: row.get(3).map_err(|_| "storage")?,
            };
            let (_, policy) = Self::inventory_summary(&c, &locator)?;
            if !policy.known {
                cpv_unknown += 1;
                exact = false;
            }
            if policy.known && !(policy.inactive && self.session.policy.no_show_inactive) {
                cpv_entries += 1;
            }
        }
        if cpv_scanned >= cpv_remaining {
            exact = false;
        }
        let cpv_exact = cpv_scanned < cpv_remaining && cpv_unknown == 0 && !time_capped;
        counts["projection"] = json!({"attribute_entries":projected.to_string(),"property_value_entries":cpv_entries.to_string(),"property_value_examined":cpv_scanned,"property_value_unknown_classification":cpv_unknown,"property_value_exact":cpv_exact,"examined":scanned,"unknown_classification":projected_unknown,"exact":attr_exact&&cpv_exact,"scope":"verified canonical attribute and property-value origins; other representations separately inspected"});
        let ts_remaining = 100000_usize.saturating_sub(examined);
        let mut ts_scanned = 0_usize;
        let mut statement = c
            .prepare("SELECT write_cursor FROM _fathomdb_commit_timestamps ORDER BY write_cursor LIMIT ?1")
            .map_err(|_| "storage")?;
        let mut rows = statement.query([ts_remaining as i64]).map_err(|_| "storage")?;
        while rows.next().map_err(|_| "budget_exhausted")?.is_some() {
            if std::time::Instant::now() >= deadline {
                time_capped = true;
                exact = false;
                break;
            }
            examined += 1;
            ts_scanned += 1;
        }
        if ts_scanned >= ts_remaining {
            exact = false;
        }
        let ts_exact = ts_scanned < ts_remaining && !time_capped;
        counts["commit_timestamps"] =
            json!({"entries":ts_scanned.to_string(),"examined":ts_scanned,"exact":ts_exact});
        for key in groups.keys() {
            if let Some((class, name)) = key.split_once(':') {
                if matches!(class, "current" | "log")
                    && !collections.iter().any(|c| c["name"].as_str() == Some(name))
                {
                    if collections.len() >= 200 {
                        collections_complete = false;
                        exact = false;
                        break;
                    }
                    let owned = is_engine_owned_collection(name);
                    let item = json!({"name":name,"mode":if class=="log"{"append_only_log"}else{"latest_state"},"registration":"observed_unregistered_namespace","mode_evidence":"physical_current_layout","engine_owned":owned,"payload_status":if name=="erasure_pending_redaction"&&!self.session.policy.show_payloads{"refused"}else{"available"}});
                    if !budget.include(&item)? {
                        collections_complete = false;
                        exact = false;
                        break;
                    }
                    collections.push(item);
                }
            }
        }
        collections_complete &= operational_groups_complete
            && counts["current"]["exact"] == true
            && counts["log"]["exact"] == true;
        scopes_complete &= !time_capped;
        exact &= collections_complete && projections_complete && groups_complete && scopes_complete;
        let scopes_list: Vec<Value> = scopes_map
            .into_iter()
            .map(|(scope_name, [node, edge, current, log])| {
                let total = node + edge + current + log;
                json!({
                    "scope": scope_name,
                    "node": node.to_string(),
                    "edge": edge.to_string(),
                    "current": current.to_string(),
                    "log": log.to_string(),
                    "total": total.to_string(),
                })
            })
            .collect();
        let vector_retention = Self::read_vector_retention(&c)?;
        let vector_chunks = Self::read_vector_chunks(&c, scope_filter)?;
        let engine_status = self.session.engine()?.status().map_err(|_| "storage")?;
        let result = json!({"status":if exact{"complete"}else{"partial"},"database":{"identity":self.session.database_id,"location":self.session.path,"schema":fathomdb_schema::SCHEMA_VERSION,"mode":"readonly_engine","is_readonly":engine_status.is_readonly,"immutable":self.session.immutable,"wal_exists":engine_status.wal_exists,"wal_bytes":engine_status.wal_bytes,"wal_warning_threshold_bytes":engine_status.wal_warning_threshold_bytes,"wal_growth_warning":engine_status.wal_growth_warning,"vector_retention":vector_retention,"vector_chunks":vector_chunks,"model_runtime":if self.session.cached_cpu{"available_cached_cpu"}else{"unavailable_no_model_loaded"},"model_support":if cfg!(feature="cached-cpu"){"compiled_cached_cpu"}else{"not_compiled"}},"context":Self::finished(context),"counts":counts,"scopes":scopes_list,"groups":groups,"collections":collections,"projections":projections,"scope":{"policy":self.session.policy,"active_scope":scope_filter,"scopes_complete":scopes_complete,"exact":exact,"examined":examined,"metadata_examined":metadata_examined,"work_deadline_millis":WORK_TIME.as_millis(),"time_capped":time_capped,"reason":if time_capped{Some("operation_work_deadline")}else if budget.partial{Some("shared_item_or_byte_cap")}else{None},"collections_complete":collections_complete,"projections_complete":projections_complete,"groups_complete":groups_complete,"returned_metadata_and_groups":budget.returned,"metadata_or_group_truncated":budget.partial||!collections_complete||!projections_complete||!groups_complete,"metadata_bytes_with_envelope_reserve":budget.bytes,"reserved_envelope_bytes":65536,"response_byte_cap":RESPONSE,"response_item_cap":200,"item_scope":"collection/declaration/group entries; fixed envelope and count facts separately bounded","row_cap":100000,"group_limit":200,"ordering":"declarations_then_class_keysets","observed_fields":"use bounded record tree; no exhaustive schema inference"}});
        if serde_json::to_vec(&result).map_err(|_| "storage")?.len() > RESPONSE {
            return Err("budget_exhausted");
        }
        Ok(result)
    }
    fn field<'a>(
        locator: &Locator,
        field: &'a str,
    ) -> Result<(&'static str, &'a str, i64), &'static str> {
        let class = locator.class;
        if field == "revision_id" && class.canonical() {
            return Ok((
                "_fathomdb_artifact_revisions",
                "revision_id",
                locator.revision_rowid.ok_or("missing")?,
            ));
        }
        let column = match field {
            "body" => class.body(),
            "properties" if class.canonical() => "properties",
            "structural_role" if class == Class::Node => "row_kind",
            "entry_id" if class == Class::Log => "rowid",
            _ if class.fields().contains(&field) => field,
            _ => return Err("unsupported_field"),
        };
        Ok((class.table(), column, locator.rowid))
    }
    pub(crate) fn chunk(
        &mut self,
        handle: &str,
        field: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Value, &'static str> {
        if limit == 0 || limit > CHUNK || offset > i64::MAX as usize - CHUNK {
            return Err("invalid_range");
        }
        if self.attributes.contains_key(handle) {
            return self.attribute_chunk(handle, field, offset, limit);
        }
        let locator = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (_, class) = Self::summary(&c, &locator, self.session.policy)?;
        if !self.session.policy.permits(class) {
            return Err("refused");
        }
        let (table, column, rowid) = Self::field(&locator, field)?;
        let value = crate::window::Column::open(&c, table, column, rowid)?;
        let total = value.len();
        let bytes = value.read(offset, limit)?;
        let Some(total) = total else {
            return Ok(
                json!({"status":"complete","state":"null","text":"","continuation":null,"context":Self::finished(context),"offset":offset.to_string()}),
            );
        };
        if offset > total {
            return Err("invalid_range");
        }
        let (text, n) = utf8_prefix(bytes.as_deref().unwrap_or_default(), limit)?;
        if n == 0 && offset < total {
            return Err("invalid_utf8_boundary");
        }
        Ok(
            json!({"status":"complete","state":if total==0{"empty"}else{"value"},"text":text,"offset":offset.to_string(),"total_bytes":total.to_string(),"continuation":if offset+n<total{Some((offset+n).to_string())}else{None},"context":Self::finished(context)}),
        )
    }
    #[allow(dead_code)]
    pub(crate) fn tree(
        &mut self,
        handle: &str,
        start: usize,
        after: Option<usize>,
    ) -> Result<Value, &'static str> {
        self.tree_field(handle, None, start, after)
    }
    pub(crate) fn tree_field(
        &mut self,
        handle: &str,
        field: Option<&str>,
        start: usize,
        after: Option<usize>,
    ) -> Result<Value, &'static str> {
        let selected = match field {
            None | Some("body") => "body",
            Some("properties") => "properties",
            Some(_) => return Err("unsupported_field"),
        };
        let locator = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        let (table, column, rowid) = Self::field(&locator, selected)?;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (_, class) = Self::summary(&c, &locator, self.session.policy)?;
        if !self.session.policy.permits(class) {
            return Err("refused");
        }
        let value = crate::window::Column::open(&c, table, column, rowid)?;
        let total = value.len().ok_or("null")?;
        let mut result = crate::tree::children(
            |offset, limit| value.read(offset, limit)?.ok_or("null"),
            total,
            start,
            after,
        )?;
        result["field"] = json!(selected);
        result["context"] = Self::finished(context);
        Ok(result)
    }
    #[allow(dead_code)]
    pub(crate) fn associations(&mut self, handle: &str) -> Result<Value, &'static str> {
        self.associations_with_options(handle, None, None)
    }
    pub(crate) fn associations_with_options(
        &mut self,
        handle: &str,
        derived_after: Option<&str>,
        derived_limit: Option<usize>,
    ) -> Result<Value, &'static str> {
        let d_limit = derived_limit.unwrap_or(200);
        if !(1..=200).contains(&d_limit) {
            return Err("invalid_range");
        }
        if let Some(after) = derived_after {
            if after.is_empty() || after.len() > 65536 || after.contains('\0') {
                return Err("invalid_range");
            }
        }
        let locator = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (_, classification) = Self::summary(&c, &locator, self.session.policy)?;
        if !self.session.policy.permits(classification) {
            return Err("refused");
        }
        let mut budget = AssociationBudget::default();
        let mut links = vec![];
        let mut attributes = vec![];
        let mut property_values = vec![];
        let mut projections = vec![];
        let mut attributes_complete = true;
        let mut property_values_complete = true;
        let mut projections_complete = true;
        let mut oversized_reason = false;
        let derived_only = derived_after.is_some();
        if locator.class.canonical() {
            let root_rev_scope: Option<(String, String)> = match locator.revision_rowid {
                Some(revision) => c
                    .query_row(
                        "SELECT revision_id,scope FROM _fathomdb_artifact_revisions WHERE rowid=?1",
                        [revision],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|_| "storage")?,
                None => None,
            };
            if !derived_only {
                let mut targets = vec![];
                let mut withheld = false;
                let mut truncated = false;
                let mut unavailable = false;
                let mut examined = 0;
                if let Some((ref rev_id, ref root_scope)) = root_rev_scope {
                    let mut statement = c
                        .prepare(
                            "SELECT a.artifact_class,a.write_cursor,a.rowid \
                             FROM _fathomdb_artifact_revisions a \
                             JOIN _fathomdb_source_links l \
                               ON a.scope=l.scope AND l.source_revision_id=a.revision_id \
                             WHERE l.scope=?1 AND l.artifact_revision_id=?2 \
                             ORDER BY a.rowid LIMIT 201",
                        )
                        .map_err(|_| "storage")?;
                    let mut rows =
                        statement.query(params![root_scope, rev_id]).map_err(|_| "storage")?;
                    while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                        budget.examined += 1;
                        examined += 1;
                        if examined > 200 {
                            truncated = true;
                            break;
                        }
                        let class: String = row.get(0).map_err(|_| "storage")?;
                        let class = match class.as_str() {
                            "node" => Class::Node,
                            "edge" => Class::Edge,
                            _ => return Err("unknown_classification"),
                        };
                        let cursor: i64 = row.get(1).map_err(|_| "storage")?;
                        let revision_rowid = Some(row.get(2).map_err(|_| "storage")?);
                        let rowid: Option<i64> = c
                            .query_row(
                                &format!(
                                    "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2",
                                    class.table()
                                ),
                                params![root_scope, cursor],
                                |r| r.get(0),
                            )
                            .optional()
                            .map_err(|_| "storage")?;
                        if let Some(rowid) = rowid {
                            let target = Locator { class, rowid, cursor, revision_rowid };
                            let (mut record, policy) =
                                Self::summary(&c, &target, self.session.policy)?;
                            if self.session.policy.permits(policy) {
                                if !budget.include(&record)? {
                                    truncated = true;
                                    break;
                                }
                                record["handle"] = json!(self.mint(target));
                                targets.push(record);
                            } else {
                                withheld = true;
                            }
                        } else {
                            unavailable = true;
                        }
                    }
                }
                budget.partial |= truncated;
                let resolution = if withheld {
                    "refused"
                } else if truncated || unavailable {
                    "partial_or_unknown"
                } else if targets.len() == 1 {
                    "unique"
                } else if targets.len() > 1 {
                    "choices"
                } else {
                    "unknown_or_unavailable"
                };
                links.push(json!({"kind":"recorded_source","resolution":resolution,"cardinality":targets.len(),"cardinality_scope":"returned_visible_targets","targets":targets,"truncated":truncated,"unavailable":unavailable,"examined":examined}));
            }
            {
                let mut targets = vec![];
                let mut withheld = false;
                let mut truncated = false;
                let mut unavailable = false;
                let mut examined = 0;
                let mut last_processed: Option<String> = None;
                let mut oversized_continuation = false;
                if let Some((ref rev_id, ref root_scope)) = root_rev_scope {
                    let (sql, has_after) = if derived_after.is_some() {
                        (
                            "SELECT a.artifact_class,a.write_cursor,a.rowid,\
                                    CASE WHEN octet_length(l.artifact_revision_id)<=65536 THEN l.artifact_revision_id END \
                             FROM _fathomdb_source_links l INDEXED BY _fathomdb_source_links_source_derived_idx \
                             JOIN _fathomdb_artifact_revisions a \
                               ON a.scope=l.scope AND a.revision_id=l.artifact_revision_id \
                             WHERE l.scope=?1 AND l.source_revision_id=?2 \
                               AND l.artifact_revision_id!=l.source_revision_id \
                               AND l.artifact_revision_id>?3 \
                             ORDER BY l.artifact_revision_id LIMIT 201",
                            true,
                        )
                    } else {
                        (
                            "SELECT a.artifact_class,a.write_cursor,a.rowid,\
                                    CASE WHEN octet_length(l.artifact_revision_id)<=65536 THEN l.artifact_revision_id END \
                             FROM _fathomdb_source_links l INDEXED BY _fathomdb_source_links_source_derived_idx \
                             JOIN _fathomdb_artifact_revisions a \
                               ON a.scope=l.scope AND a.revision_id=l.artifact_revision_id \
                             WHERE l.scope=?1 AND l.source_revision_id=?2 \
                               AND l.artifact_revision_id!=l.source_revision_id \
                             ORDER BY l.artifact_revision_id LIMIT 201",
                            false,
                        )
                    };
                    let mut statement = c.prepare(sql).map_err(|_| "storage")?;
                    let mut rows = if has_after {
                        statement
                            .query(params![root_scope, rev_id, derived_after.unwrap()])
                            .map_err(|_| "storage")?
                    } else {
                        statement.query(params![root_scope, rev_id]).map_err(|_| "storage")?
                    };
                    while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                        if targets.len() >= d_limit {
                            truncated = true;
                            break;
                        }
                        budget.examined += 1;
                        examined += 1;
                        if examined > 200 {
                            truncated = true;
                            break;
                        }
                        let art_rev_id: Option<String> = row.get(3).map_err(|_| "storage")?;
                        let Some(art_rev_id) = art_rev_id else {
                            oversized_continuation = true;
                            oversized_reason = true;
                            truncated = true;
                            break;
                        };
                        let class: String = row.get(0).map_err(|_| "storage")?;
                        let class = match class.as_str() {
                            "node" => Class::Node,
                            "edge" => Class::Edge,
                            _ => return Err("unknown_classification"),
                        };
                        let cursor: i64 = row.get(1).map_err(|_| "storage")?;
                        let revision_rowid = Some(row.get(2).map_err(|_| "storage")?);
                        let rowid: Option<i64> = c
                            .query_row(
                                &format!(
                                    "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2",
                                    class.table()
                                ),
                                params![root_scope, cursor],
                                |r| r.get(0),
                            )
                            .optional()
                            .map_err(|_| "storage")?;
                        if let Some(rowid) = rowid {
                            let target = Locator { class, rowid, cursor, revision_rowid };
                            let (mut record, policy) =
                                Self::summary(&c, &target, self.session.policy)?;
                            if self.session.policy.permits(policy) {
                                if !budget.include(&record)? {
                                    truncated = true;
                                    break;
                                }
                                record["handle"] = json!(self.mint(target));
                                targets.push(record);
                            } else {
                                withheld = true;
                            }
                        } else {
                            unavailable = true;
                        }
                        last_processed = Some(art_rev_id);
                    }
                }
                budget.partial |= truncated;
                let continuation =
                    if truncated && !oversized_continuation { last_processed } else { None };
                let continuation_reason = if oversized_continuation {
                    Some("oversized_artifact_revision_id")
                } else {
                    None
                };
                let resolution = if withheld {
                    "refused"
                } else if truncated || unavailable {
                    "partial_or_unknown"
                } else if targets.len() == 1 {
                    "unique"
                } else if targets.len() > 1 {
                    "choices"
                } else {
                    "unknown_or_unavailable"
                };
                links.push(json!({"kind":"recorded_derived","resolution":resolution,"cardinality":targets.len(),"cardinality_scope":"returned_visible_targets","targets":targets,"truncated":truncated,"unavailable":unavailable,"examined":examined,"continuation":continuation,"continuation_reason":continuation_reason}));
            }
            if !derived_only && locator.class == Class::Node {
                let mut statement=c.prepare("SELECT rowid,octet_length(attr_value) FROM canonical_attributes WHERE write_cursor=?1 ORDER BY rowid LIMIT 201").map_err(|_|"storage")?;
                let mut rows = statement.query([locator.cursor]).map_err(|_| "storage")?;
                while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                    budget.examined += 1;
                    let rowid: i64 = row.get(0).map_err(|_| "storage")?;
                    let bytes: Option<i64> = row.get(1).map_err(|_| "storage")?;
                    let name_value = crate::window::Column::open(
                        &c,
                        "canonical_attributes",
                        "attr_name",
                        rowid,
                    )?;
                    let exact_name = name_value.len().is_some_and(|n| n <= 65536);
                    let name_bytes = name_value.read(0, 65536)?.ok_or("storage")?;
                    let (name, _) = utf8_prefix(&name_bytes, name_bytes.len())?;
                    let name = name.to_string();
                    let value =
                        Self::preview(&c, "canonical_attributes", "attr_value", rowid, 4096)?;
                    let mut item = json!({"name":name.chars().take(4096).collect::<String>(),"handle":null,"reference_status":if exact_name{"exact_materialization"}else{"identity_budget_exhausted"},"value":value,"total_bytes":bytes.map(|n|n.to_string()),"origin":"this_exact_canonical_cursor","preview_limit":4096});
                    if !budget.include(&item)? {
                        attributes_complete = false;
                        break;
                    }
                    if exact_name {
                        item["handle"] = json!(self.mint_attribute(AttributeLocator {
                            origin: locator.clone(),
                            rowid,
                            name,
                            visibility: (
                                context["visibility_generation"]
                                    .as_str()
                                    .ok_or("attachment_expired")?
                                    .to_string(),
                                context["visibility_nonce"]
                                    .as_str()
                                    .ok_or("attachment_expired")?
                                    .to_string()
                            ),
                            generation: context["projection_generation"]
                                .as_str()
                                .ok_or("attachment_expired")?
                                .to_string()
                        }));
                    }
                    attributes.push(item);
                }
            }
            if !derived_only {
                let entity_class = locator.class.label();
                let mut statement = c
                    .prepare(
                        "SELECT substr(CAST(attr_name AS BLOB),1,16384),\
                         value_type,octet_length(text_val),typeof(num_val),bool_val,\
                         CASE WHEN value_type='string' THEN substr(CAST(text_val AS BLOB),1,16384) END,\
                         CASE WHEN value_type IN ('integer','float') THEN num_val END \
                         FROM canonical_property_values \
                         WHERE entity_class=?1 AND write_cursor=?2 \
                         ORDER BY attr_name LIMIT 201",
                    )
                    .map_err(|_| "storage")?;
                let mut rows = statement
                    .query(params![entity_class, locator.cursor])
                    .map_err(|_| "storage")?;
                while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                    budget.examined += 1;
                    let name_bytes: Vec<u8> = row.get(0).map_err(|_| "storage")?;
                    let (name_prefix, _) = utf8_prefix(&name_bytes, name_bytes.len())?;
                    let name: String = name_prefix.chars().take(4096).collect();
                    let value_type: String = row.get(1).map_err(|_| "storage")?;
                    let text_bytes: Option<i64> = row.get(2).map_err(|_| "storage")?;
                    let num_type: String = row.get(3).map_err(|_| "storage")?;
                    let bool_val: Option<i64> = row.get(4).map_err(|_| "storage")?;
                    let value = match value_type.as_str() {
                        "string" => {
                            let bytes: Option<Vec<u8>> = row.get(5).map_err(|_| "storage")?;
                            bytes
                                .map(|bytes| {
                                    utf8_prefix(&bytes, bytes.len())
                                        .map(|(text, _)| text.chars().take(4096).collect())
                                })
                                .transpose()?
                        }
                        "integer" => {
                            if num_type == "integer" {
                                let n: i64 = row.get(6).map_err(|_| "storage")?;
                                Some(n.to_string())
                            } else {
                                let f: f64 = row.get(6).map_err(|_| "storage")?;
                                Some(f.to_string())
                            }
                        }
                        "float" => {
                            let f: f64 = row.get(6).map_err(|_| "storage")?;
                            Some(f.to_string())
                        }
                        "boolean" => bool_val.map(|b| {
                            if b != 0 {
                                "true".to_string()
                            } else {
                                "false".to_string()
                            }
                        }),
                        _ => None,
                    };
                    let item = json!({"entity_class":entity_class,"name":name,"value_type":value_type,"value":value,"total_bytes":text_bytes.map(|n|n.to_string()),"origin":"this_exact_canonical_cursor","preview_limit":4096});
                    if !budget.include(&item)? {
                        property_values_complete = false;
                        break;
                    }
                    property_values.push(item);
                }
                let mut statement = c
                    .prepare(
                        "SELECT p.rowid,\
                         CASE WHEN ?2='node' AND octet_length(p.name)<=65536 THEN EXISTS(SELECT 1 FROM canonical_attributes a WHERE CASE WHEN octet_length(a.attr_name)=octet_length(p.name) THEN a.attr_name=p.name ELSE 0 END AND a.write_cursor=?1) END,\
                         CASE WHEN octet_length(p.name)<=65536 THEN EXISTS(SELECT 1 FROM canonical_property_values pv WHERE pv.entity_class=?2 AND pv.write_cursor=?1 AND CASE WHEN octet_length(pv.attr_name)=octet_length(p.name) THEN pv.attr_name=p.name ELSE 0 END) END,\
                         p.vector_declared \
                         FROM _fathomdb_projection_registry p \
                         WHERE p.entity_class=?2 \
                         ORDER BY p.name LIMIT 201",
                    )
                    .map_err(|_| "storage")?;
                let mut rows = statement
                    .query(params![locator.cursor, entity_class])
                    .map_err(|_| "storage")?;
                while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                    budget.examined += 1;
                    let rowid: i64 = row.get(0).map_err(|_| "storage")?;
                    let name =
                        Self::preview(&c, "_fathomdb_projection_registry", "name", rowid, 4096)?
                            .ok_or("storage")?;
                    let roles =
                        Self::preview(&c, "_fathomdb_projection_registry", "roles", rowid, 4096)?
                            .ok_or("storage")?;
                    let vector_kinds = Self::preview(
                        &c,
                        "_fathomdb_projection_registry",
                        "vector_kinds",
                        rowid,
                        4096,
                    )?;
                    let materialized: Option<bool> = row.get(1).map_err(|_| "storage")?;
                    let materialized_property_value: Option<bool> =
                        row.get(2).map_err(|_| "storage")?;
                    let vector: bool = row.get(3).map_err(|_| "storage")?;
                    let item = json!({"name":name,"entity_class":entity_class,"roles":roles,"declared":true,"materialized_attribute":materialized,"materialized_property_value":materialized_property_value,"vector_declared":vector,"vector_kinds":vector_kinds,"query_runtime":if self.session.cached_cpu{"available_cached_cpu"}else{"unavailable_without_loaded_model"},"readiness":"unknown; declaration is not a ready proof"});
                    if !budget.include(&item)? {
                        projections_complete = false;
                        break;
                    }
                    projections.push(item);
                }
            }
        }
        Ok(
            json!({"status":if budget.partial{"partial"}else{"complete"},"links":links,"attributes":attributes,"property_values":property_values,"projections":projections,"attributes_complete":attributes_complete,"property_values_complete":property_values_complete,"projections_complete":projections_complete,"context":Self::finished(context),"scope":{"limit":200,"derived_limit":d_limit,"derived_after":derived_after,"derived_page_only":derived_only,"returned":budget.returned,"examined":budget.examined,"item_bytes_with_handle_reserve":budget.bytes,"reason":if oversized_reason{Some("oversized_artifact_revision_id")}else if budget.partial{Some("shared_item_or_byte_or_link_scan_cap")}else{None},"ordering":"recorded_links_then_attribute_rowid_then_property_value_name_then_declaration_name","policy":self.session.policy}}),
        )
    }
    #[allow(clippy::type_complexity)]
    pub(crate) fn classify_receipt_row(
        c: &crate::session::ReadConnection,
        row_scope: &str,
        operation_id: &str,
        policy: crate::policy::Policy,
        deadline: std::time::Instant,
        scope_erasure_cache: &mut HashMap<String, bool>,
    ) -> Result<bool, &'static str> {
        const MAX_SOURCE_REFS: usize = 1024;
        let map_err = |err: rusqlite::Error| {
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
                "budget_exhausted"
            } else {
                "storage"
            }
        };
        if std::time::Instant::now() >= deadline {
            return Err("budget_exhausted");
        }
        let fetched: Option<(
            Option<String>,
            Option<i64>,
            Option<i64>,
            String,
            Option<i64>,
            Option<String>,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i64>,
        )> = c
            .query_row(
                "SELECT \
                    CASE WHEN request_sha256 IS NULL OR octet_length(request_sha256)<=128 THEN request_sha256 END,\
                    octet_length(request_sha256),\
                    operations_count,\
                    outcome,\
                    refused_operation_index,\
                    CASE WHEN refused_field_path IS NULL OR octet_length(refused_field_path)<=65536 THEN refused_field_path END,\
                    octet_length(refused_field_path),\
                    CASE WHEN octet_length(reason_codes_json)<=1048576 THEN reason_codes_json END,\
                    CASE WHEN octet_length(affected_revision_ids_json)<=1048576 THEN affected_revision_ids_json END,\
                    resulting_write_boundary,\
                    resulting_dependency_generation,\
                    CASE WHEN octet_length(pending_projection_write_cursors_json)<=1048576 THEN pending_projection_write_cursors_json END,\
                    CASE WHEN octet_length(closure_operation_ids_json)<=1048576 THEN closure_operation_ids_json END,\
                    CASE WHEN projection_generation_id IS NULL OR octet_length(projection_generation_id)<=65536 THEN projection_generation_id END,\
                    octet_length(projection_generation_id) \
                 FROM _fathomdb_actuation_receipts \
                 WHERE scope=?1 AND operation_id=?2",
                params![row_scope, operation_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                        r.get(12)?,
                        r.get(13)?,
                        r.get(14)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| "storage")?;
        let Some((
            request_sha256,
            request_sha256_len,
            operations_count,
            row_outcome,
            refused_operation_index,
            refused_field_path,
            refused_field_path_len,
            reason_codes_json,
            affected_revision_ids_json,
            resulting_write_boundary,
            resulting_dependency_generation,
            pending_cursors_json,
            closure_ops_json,
            projection_generation_id,
            projection_generation_id_len,
        )) = fetched
        else {
            return Ok(false);
        };

        if row_outcome == "erased" {
            let child_exists: bool = c
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_actuation_receipt_source_refs WHERE scope=?1 AND operation_id=?2)",
                    params![row_scope, operation_id],
                    |r| r.get(0),
                )
                .map_err(|_| "storage")?;
            let empty_array = |raw: &Option<String>| -> bool {
                raw.as_deref()
                    .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
                    .is_some_and(|v| v.is_empty())
            };
            let valid_tombstone = !child_exists
                && request_sha256_len.is_none()
                && request_sha256.is_none()
                && operations_count.is_none()
                && refused_operation_index.is_none()
                && refused_field_path_len.is_none()
                && refused_field_path.is_none()
                && empty_array(&reason_codes_json)
                && empty_array(&affected_revision_ids_json)
                && resulting_write_boundary.is_none()
                && resulting_dependency_generation.is_none()
                && empty_array(&pending_cursors_json)
                && empty_array(&closure_ops_json)
                && projection_generation_id_len.is_none()
                && projection_generation_id.is_none();
            return Ok(policy.show_erased && valid_tombstone);
        }

        if !matches!(row_outcome.as_str(), "committed" | "committed_closure_pending" | "refused")
            || request_sha256_len.is_some_and(|n| n > 128)
            || refused_field_path_len.is_some_and(|n| n > 65536)
            || projection_generation_id_len.is_some_and(|n| n > 65536)
        {
            return Ok(false);
        }

        let parse_str_vec = |raw: Option<String>| -> Option<Vec<String>> {
            raw.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        };
        let (
            Some(_reason_codes),
            Some(affected_revision_ids),
            Some(pending_cursors),
            Some(_closure_ops),
        ) = (
            parse_str_vec(reason_codes_json),
            parse_str_vec(affected_revision_ids_json),
            parse_str_vec(pending_cursors_json),
            parse_str_vec(closure_ops_json),
        )
        else {
            return Ok(false);
        };

        let mut all_source_refs: Vec<(String, String)> = Vec::new();
        {
            let mut ref_stmt = c
                .prepare_cached(
                    "SELECT ref_kind, CASE WHEN octet_length(ref_value)<=65536 THEN ref_value END \
                     FROM _fathomdb_actuation_receipt_source_refs \
                     WHERE scope=?1 AND operation_id=?2 \
                     ORDER BY ref_kind, ref_value LIMIT 1025",
                )
                .map_err(map_err)?;
            let mut ref_rows = ref_stmt.query(params![row_scope, operation_id]).map_err(map_err)?;
            while let Some(r) = ref_rows.next().map_err(map_err)? {
                if std::time::Instant::now() >= deadline {
                    return Err("budget_exhausted");
                }
                let kind: String = r.get(0).map_err(|_| "storage")?;
                let val: Option<String> = r.get(1).map_err(|_| "storage")?;
                let Some(val) = val else {
                    return Ok(false);
                };
                if !matches!(
                    kind.as_str(),
                    "source_id" | "source_revision_id" | "artifact_revision_id"
                ) {
                    return Ok(false);
                }
                all_source_refs.push((kind, val));
                if all_source_refs.len() > MAX_SOURCE_REFS {
                    return Ok(false);
                }
            }
        }

        if !policy.show_erased
            && (!all_source_refs.is_empty()
                || !affected_revision_ids.is_empty()
                || !pending_cursors.is_empty())
        {
            let non_terminal = if let Some(&cached) = scope_erasure_cache.get(row_scope) {
                cached
            } else {
                let exists: bool = c
                    .query_row(
                        "SELECT EXISTS(\
                            SELECT 1 FROM _fathomdb_erasure_requests \
                            WHERE phase NOT IN ('complete','withdrawn_before_removal') \
                              AND scope=?1\
                        )",
                        [row_scope],
                        |r| r.get(0),
                    )
                    .map_err(|_| "storage")?;
                scope_erasure_cache.insert(row_scope.to_string(), exists);
                exists
            };
            if non_terminal {
                return Ok(false);
            }
        }

        let check_closure = |root_kind: &str,
                             root_value: &str|
         -> Result<Classification, &'static str> {
            let mut stmt = c
                .prepare_cached(
                    "SELECT cause FROM _fathomdb_dependency_closures \
                     WHERE scope=?1 AND phase!='complete' AND root_kind=?2 AND root_value=?3 LIMIT 1001",
                )
                .map_err(|_| "storage")?;
            let mut cls =
                Classification { inactive: false, erased: false, telemetry: false, known: true };
            let mut count = 0usize;
            let mut r = stmt.query(params![row_scope, root_kind, root_value]).map_err(map_err)?;
            while let Some(row) = r.next().map_err(map_err)? {
                count += 1;
                if count > 1000 {
                    cls.known = false;
                    break;
                }
                let cause: String = row.get(0).map_err(|_| "storage")?;
                match cause.as_str() {
                    "purged" | "source_erased" => cls.erased = true,
                    "soft_deleted" | "superseded" => cls.inactive = true,
                    _ => cls.known = false,
                }
            }
            Ok(cls)
        };

        let resolve_revision = |rev_id: &str| -> Result<Option<Classification>, &'static str> {
            let rev_row: Option<(String, i64, i64)> = c
                .query_row(
                    "SELECT artifact_class, write_cursor, rowid \
                     FROM _fathomdb_artifact_revisions \
                     WHERE scope=?1 AND revision_id=?2",
                    params![row_scope, rev_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|_| "storage")?;
            let Some((class_str, cursor, revision_rowid)) = rev_row else {
                return Ok(None);
            };
            let class = match class_str.as_str() {
                "node" => Class::Node,
                "edge" => Class::Edge,
                _ => return Ok(None),
            };
            let rowid: Option<i64> = c
                .query_row(
                    &format!(
                        "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2",
                        class.table()
                    ),
                    params![row_scope, cursor],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "storage")?;
            let Some(rowid) = rowid else {
                return Ok(None);
            };
            let locator = Locator { class, rowid, cursor, revision_rowid: Some(revision_rowid) };
            let (_, cls) = Self::summary(c, &locator, policy)?;
            Ok(Some(cls))
        };

        for raw_cursor in &pending_cursors {
            if std::time::Instant::now() >= deadline {
                return Err("budget_exhausted");
            }
            let Ok(cursor_val) = raw_cursor.parse::<i64>() else {
                return Ok(false);
            };
            if cursor_val < 0 {
                return Ok(false);
            }
            let mut cur_stmt = c
                .prepare_cached(
                    "SELECT artifact_class, rowid FROM _fathomdb_artifact_revisions \
                     WHERE scope=?1 AND write_cursor=?2 LIMIT 2",
                )
                .map_err(|_| "storage")?;
            let found: Vec<(String, i64)> = cur_stmt
                .query_map(params![row_scope, cursor_val], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(|_| "storage")?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|_| "storage")?;
            if found.len() != 1 {
                return Ok(false);
            }
            let class = match found[0].0.as_str() {
                "node" => Class::Node,
                "edge" => Class::Edge,
                _ => return Ok(false),
            };
            let rowid: Option<i64> = c
                .query_row(
                    &format!(
                        "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2",
                        class.table()
                    ),
                    params![row_scope, cursor_val],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "storage")?;
            let Some(rowid) = rowid else {
                return Ok(false);
            };
            let loc =
                Locator { class, rowid, cursor: cursor_val, revision_rowid: Some(found[0].1) };
            let (_, cls) = Self::summary(c, &loc, policy)?;
            if !policy.permits(cls) {
                return Ok(false);
            }
        }

        for rev_id in &affected_revision_ids {
            if std::time::Instant::now() >= deadline {
                return Err("budget_exhausted");
            }
            let Some(cls) = resolve_revision(rev_id)? else {
                return Ok(false);
            };
            if !policy.permits(cls) || !policy.permits(check_closure("source_revision", rev_id)?) {
                return Ok(false);
            }
        }

        for (ref_kind, ref_value) in &all_source_refs {
            if std::time::Instant::now() >= deadline {
                return Err("budget_exhausted");
            }
            match ref_kind.as_str() {
                "artifact_revision_id" | "source_revision_id" => {
                    let Some(cls) = resolve_revision(ref_value)? else {
                        return Ok(false);
                    };
                    if !policy.permits(cls)
                        || !policy.permits(check_closure("source_revision", ref_value)?)
                    {
                        return Ok(false);
                    }
                }
                "source_id" => {
                    if !policy.permits(check_closure("source_bucket", ref_value)?) {
                        return Ok(false);
                    }
                }
                _ => return Ok(false),
            }
        }

        Ok(true)
    }
    pub(crate) fn actuation_receipts(
        &mut self,
        after: Option<&str>,
        limit: Option<usize>,
        scope: Option<&str>,
        outcome: Option<&str>,
    ) -> Result<Value, &'static str> {
        const MAX_EXAMINED_ROWS: usize = 100_000;
        const MAX_SOURCE_REFS: usize = 1024;
        const MAX_DISPLAY_SOURCE_REFS: usize = 256;

        let limit = limit.unwrap_or(50);
        if !(1..=200).contains(&limit) {
            return Err("invalid_range");
        }
        if let Some(s) = scope {
            if !crate::session::valid_engine_scope(s) {
                return Err("invalid_range");
            }
        }
        if let Some(o) = outcome {
            if !matches!(o, "committed" | "committed_closure_pending" | "refused" | "erased") {
                return Err("invalid_range");
            }
        }
        let after_key: Option<(String, String)> = if let Some(cursor_handle) = after {
            let valid_shape = cursor_handle.len() == 33
                && cursor_handle.starts_with('r')
                && cursor_handle[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            if !valid_shape {
                return Err("reference_expired");
            }
            let entry = self.receipt_cursors.get(cursor_handle).ok_or("reference_expired")?;
            if entry.scope_filter.as_deref() != scope
                || entry.outcome_filter.as_deref() != outcome
                || entry.policy != self.session.policy
            {
                return Err("reference_expired");
            }
            Some((entry.after_scope.clone(), entry.after_operation_id.clone()))
        } else {
            None
        };

        let deadline = std::time::Instant::now() + WORK_TIME;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let policy = self.session.policy;

        let select_cols = "\
            CASE WHEN octet_length(scope)<=65536 THEN scope END,\
            CASE WHEN octet_length(operation_id)<=65536 THEN operation_id END,\
            CASE WHEN request_sha256 IS NULL OR octet_length(request_sha256)<=128 THEN request_sha256 END,\
            octet_length(request_sha256),\
            operations_count,\
            outcome,\
            refused_operation_index,\
            CASE WHEN refused_field_path IS NULL OR octet_length(refused_field_path)<=65536 THEN refused_field_path END,\
            octet_length(refused_field_path),\
            CASE WHEN octet_length(reason_codes_json)<=1048576 THEN reason_codes_json END,\
            CASE WHEN octet_length(affected_revision_ids_json)<=1048576 THEN affected_revision_ids_json END,\
            resulting_write_boundary,\
            resulting_dependency_generation,\
            CASE WHEN octet_length(pending_projection_write_cursors_json)<=1048576 THEN pending_projection_write_cursors_json END,\
            CASE WHEN octet_length(closure_operation_ids_json)<=1048576 THEN closure_operation_ids_json END,\
            CASE WHEN projection_generation_id IS NULL OR octet_length(projection_generation_id)<=65536 THEN projection_generation_id END,\
            octet_length(projection_generation_id)";

        let (sql, sql_params): (String, Vec<rusqlite::types::Value>) = match (scope, &after_key) {
            (Some(s), None) => (
                format!(
                    "SELECT {select_cols} FROM _fathomdb_actuation_receipts \
                     WHERE scope=?1 ORDER BY operation_id LIMIT 100001"
                ),
                vec![rusqlite::types::Value::Text(s.to_string())],
            ),
            (Some(s), Some((_, after_op))) => (
                format!(
                    "SELECT {select_cols} FROM _fathomdb_actuation_receipts \
                     WHERE scope=?1 AND operation_id>?2 ORDER BY operation_id LIMIT 100001"
                ),
                vec![
                    rusqlite::types::Value::Text(s.to_string()),
                    rusqlite::types::Value::Text(after_op.clone()),
                ],
            ),
            (None, None) => (
                format!(
                    "SELECT {select_cols} FROM _fathomdb_actuation_receipts \
                     ORDER BY scope, operation_id LIMIT 100001"
                ),
                vec![],
            ),
            (None, Some((after_s, after_op))) => (
                format!(
                    "SELECT {select_cols} FROM _fathomdb_actuation_receipts \
                     WHERE (scope, operation_id) > (?1, ?2) ORDER BY scope, operation_id LIMIT 100001"
                ),
                vec![
                    rusqlite::types::Value::Text(after_s.clone()),
                    rusqlite::types::Value::Text(after_op.clone()),
                ],
            ),
        };

        let mut statement = c.prepare(&sql).map_err(|_| "storage")?;
        let mut rows = statement
            .query(rusqlite::params_from_iter(sql_params.iter()))
            .map_err(|_| "storage")?;

        const MAX_REF_WORK: usize = 50_000;
        let mut scope_erasure_cache: HashMap<String, bool> = HashMap::new();
        let mut items = Vec::new();
        let mut bytes = 16384_usize;
        let mut examined = 0_usize;
        let mut ref_work = 0_usize;
        let mut withheld = 0_usize;
        let mut redacted = 0_usize;
        let mut partial = false;
        let mut time_capped = false;
        let mut last_processed: Option<(String, String)> = None;

        let map_err = |err: rusqlite::Error| {
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
                "budget_exhausted"
            } else {
                "storage"
            }
        };
        let check_closure = |root_kind: &str,
                             row_scope: &str,
                             root_value: &str|
         -> Result<Classification, &'static str> {
            let mut stmt = c
                .prepare_cached(
                    "SELECT cause FROM _fathomdb_dependency_closures \
                     WHERE scope=?1 AND phase!='complete' AND root_kind=?2 AND root_value=?3 LIMIT 1001",
                )
                .map_err(|_| "storage")?;
            let mut cls =
                Classification { inactive: false, erased: false, telemetry: false, known: true };
            let mut count = 0usize;
            let mut r = stmt.query(params![row_scope, root_kind, root_value]).map_err(map_err)?;
            while let Some(row) = r.next().map_err(map_err)? {
                count += 1;
                if count > 1000 {
                    cls.known = false;
                    break;
                }
                let cause: String = row.get(0).map_err(|_| "storage")?;
                match cause.as_str() {
                    "purged" | "source_erased" => cls.erased = true,
                    "soft_deleted" | "superseded" => cls.inactive = true,
                    _ => cls.known = false,
                }
            }
            Ok(cls)
        };

        let resolve_revision =
            |row_scope: &str,
             rev_id: &str|
             -> Result<Option<(Locator, Value, Classification)>, &'static str> {
                let rev_row: Option<(String, i64, i64)> = c
                    .query_row(
                        "SELECT artifact_class, write_cursor, rowid \
                         FROM _fathomdb_artifact_revisions \
                         WHERE scope=?1 AND revision_id=?2",
                        params![row_scope, rev_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .map_err(|_| "storage")?;
                let Some((class_str, cursor, revision_rowid)) = rev_row else {
                    return Ok(None);
                };
                let class = match class_str.as_str() {
                    "node" => Class::Node,
                    "edge" => Class::Edge,
                    _ => return Ok(None),
                };
                let rowid: Option<i64> = c
                    .query_row(
                        &format!(
                            "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2",
                            class.table()
                        ),
                        params![row_scope, cursor],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|_| "storage")?;
                let Some(rowid) = rowid else {
                    return Ok(None);
                };
                let locator =
                    Locator { class, rowid, cursor, revision_rowid: Some(revision_rowid) };
                let (record, cls) = Self::summary(&c, &locator, policy)?;
                Ok(Some((locator, record, cls)))
            };

        while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
            if std::time::Instant::now() >= deadline {
                partial = true;
                time_capped = true;
                break;
            }
            if examined >= MAX_EXAMINED_ROWS {
                partial = true;
                break;
            }
            examined += 1;
            let row_scope: Option<String> = row.get(0).map_err(|_| "storage")?;
            let operation_id: Option<String> = row.get(1).map_err(|_| "storage")?;
            let (Some(row_scope), Some(operation_id)) = (row_scope, operation_id) else {
                return Err("budget_exhausted");
            };
            let request_sha256: Option<String> = row.get(2).map_err(|_| "storage")?;
            let request_sha256_len: Option<i64> = row.get(3).map_err(|_| "storage")?;
            let operations_count: Option<i64> = row.get(4).map_err(|_| "storage")?;
            let row_outcome: String = row.get(5).map_err(|_| "storage")?;
            let refused_operation_index: Option<i64> = row.get(6).map_err(|_| "storage")?;
            let refused_field_path: Option<String> = row.get(7).map_err(|_| "storage")?;
            let refused_field_path_len: Option<i64> = row.get(8).map_err(|_| "storage")?;
            let reason_codes_json: Option<String> = row.get(9).map_err(|_| "storage")?;
            let affected_revision_ids_json: Option<String> = row.get(10).map_err(|_| "storage")?;
            let resulting_write_boundary: Option<i64> = row.get(11).map_err(|_| "storage")?;
            let resulting_dependency_generation: Option<i64> =
                row.get(12).map_err(|_| "storage")?;
            let pending_cursors_json: Option<String> = row.get(13).map_err(|_| "storage")?;
            let closure_ops_json: Option<String> = row.get(14).map_err(|_| "storage")?;
            let projection_generation_id: Option<String> = row.get(15).map_err(|_| "storage")?;
            let projection_generation_id_len: Option<i64> = row.get(16).map_err(|_| "storage")?;

            if outcome.is_some_and(|wanted| wanted != row_outcome) {
                last_processed = Some((row_scope, operation_id));
                continue;
            }

            if row_outcome == "erased" {
                let child_exists: bool = c
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM _fathomdb_actuation_receipt_source_refs WHERE scope=?1 AND operation_id=?2)",
                        params![&row_scope, &operation_id],
                        |r| r.get(0),
                    )
                    .map_err(|_| "storage")?;
                let empty_array = |raw: &Option<String>| -> bool {
                    raw.as_deref()
                        .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
                        .is_some_and(|v| v.is_empty())
                };
                let valid_tombstone = !child_exists
                    && request_sha256_len.is_none()
                    && request_sha256.is_none()
                    && operations_count.is_none()
                    && refused_operation_index.is_none()
                    && refused_field_path_len.is_none()
                    && refused_field_path.is_none()
                    && empty_array(&reason_codes_json)
                    && empty_array(&affected_revision_ids_json)
                    && resulting_write_boundary.is_none()
                    && resulting_dependency_generation.is_none()
                    && empty_array(&pending_cursors_json)
                    && empty_array(&closure_ops_json)
                    && projection_generation_id_len.is_none()
                    && projection_generation_id.is_none();
                if !policy.show_erased || !valid_tombstone {
                    withheld += 1;
                    last_processed = Some((row_scope, operation_id));
                    continue;
                }
                if items.len() == limit {
                    partial = true;
                    break;
                }
                let item = json!({
                    "scope": row_scope,
                    "operation_id": operation_id,
                    "outcome": "erased",
                    "operations_count": Value::Null,
                    "request_sha256": Value::Null,
                    "refused_operation_index": Value::Null,
                    "refused_field_path": Value::Null,
                    "reason_codes": [],
                    "affected_revision_ids": [],
                    "affected_targets": [],
                    "resulting_write_boundary": Value::Null,
                    "resulting_dependency_generation": Value::Null,
                    "pending_projection_write_cursors": [],
                    "closure_operation_ids": [],
                    "projection_generation_id": Value::Null,
                    "source_refs": [],
                    "source_refs_total": 0,
                    "source_refs_truncated": false,
                    "redacted_by_policy": false,
                });
                let size = serde_json::to_vec(&item).map_err(|_| "storage")?.len() + 100;
                if bytes + size > RESPONSE - 16384 {
                    if items.is_empty() {
                        return Err("budget_exhausted");
                    }
                    partial = true;
                    break;
                }
                bytes += size;
                last_processed = Some((row_scope, operation_id));
                items.push(item);
                continue;
            }

            if items.len() == limit {
                partial = true;
                break;
            }

            let mut permitted = matches!(
                row_outcome.as_str(),
                "committed" | "committed_closure_pending" | "refused"
            );
            if request_sha256_len.is_some_and(|n| n > 128)
                || refused_field_path_len.is_some_and(|n| n > 65536)
                || projection_generation_id_len.is_some_and(|n| n > 65536)
            {
                permitted = false;
            }
            let parse_str_vec = |raw: Option<String>| -> Option<Vec<String>> {
                raw.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            };
            let reason_codes = parse_str_vec(reason_codes_json);
            let affected_revision_ids = parse_str_vec(affected_revision_ids_json);
            let pending_cursors = parse_str_vec(pending_cursors_json);
            let closure_ops = parse_str_vec(closure_ops_json);
            if reason_codes.is_none()
                || affected_revision_ids.is_none()
                || pending_cursors.is_none()
                || closure_ops.is_none()
            {
                permitted = false;
            }

            let mut all_source_refs: Vec<(String, String)> = Vec::new();
            let mut inner_budget_hit = false;
            if permitted {
                let mut ref_stmt = c
                    .prepare_cached(
                        "SELECT ref_kind, CASE WHEN octet_length(ref_value)<=65536 THEN ref_value END \
                         FROM _fathomdb_actuation_receipt_source_refs \
                         WHERE scope=?1 AND operation_id=?2 \
                         ORDER BY ref_kind, ref_value LIMIT 1025",
                    )
                    .map_err(|_| "storage")?;
                let mut ref_rows =
                    ref_stmt.query(params![&row_scope, &operation_id]).map_err(|_| "storage")?;
                while let Some(r) = ref_rows.next().map_err(|_| "budget_exhausted")? {
                    if std::time::Instant::now() >= deadline {
                        time_capped = true;
                        inner_budget_hit = true;
                        break;
                    }
                    ref_work += 1;
                    if ref_work > MAX_REF_WORK {
                        inner_budget_hit = true;
                        break;
                    }
                    let kind: String = r.get(0).map_err(|_| "storage")?;
                    let val: Option<String> = r.get(1).map_err(|_| "storage")?;
                    let Some(val) = val else {
                        permitted = false;
                        break;
                    };
                    if !matches!(
                        kind.as_str(),
                        "source_id" | "source_revision_id" | "artifact_revision_id"
                    ) {
                        permitted = false;
                        break;
                    }
                    all_source_refs.push((kind, val));
                    if all_source_refs.len() > MAX_SOURCE_REFS {
                        permitted = false;
                        break;
                    }
                }
            }
            if inner_budget_hit {
                partial = true;
                break;
            }

            // P2-4: When !show_erased, any non-erased receipt referencing any artifact/source/cursor
            // fails closed while a non-terminal erasure exists in the receipt's scope (including
            // revision-only refused receipts during executing/sanitizing/finalizing phases).
            if permitted
                && !policy.show_erased
                && (!all_source_refs.is_empty()
                    || !affected_revision_ids.as_deref().unwrap_or(&[]).is_empty()
                    || !pending_cursors.as_deref().unwrap_or(&[]).is_empty())
            {
                let non_terminal = if let Some(&cached) = scope_erasure_cache.get(&row_scope) {
                    cached
                } else {
                    let exists: bool = c
                        .query_row(
                            "SELECT EXISTS(\
                                SELECT 1 FROM _fathomdb_erasure_requests \
                                WHERE phase NOT IN ('complete','withdrawn_before_removal') \
                                  AND scope=?1\
                            )",
                            [&row_scope],
                            |r| r.get(0),
                        )
                        .map_err(|_| "storage")?;
                    scope_erasure_cache.insert(row_scope.clone(), exists);
                    exists
                };
                if non_terminal {
                    permitted = false;
                }
            }

            // Classify pending_projection_write_cursors_json.
            if permitted {
                for raw_cursor in pending_cursors.as_deref().unwrap_or(&[]) {
                    if std::time::Instant::now() >= deadline {
                        time_capped = true;
                        inner_budget_hit = true;
                        break;
                    }
                    ref_work += 1;
                    if ref_work > MAX_REF_WORK {
                        inner_budget_hit = true;
                        break;
                    }
                    let Ok(cursor_val) = raw_cursor.parse::<i64>() else {
                        permitted = false;
                        break;
                    };
                    if cursor_val < 0 {
                        permitted = false;
                        break;
                    }
                    let mut cur_stmt = c
                        .prepare_cached(
                            "SELECT artifact_class, rowid FROM _fathomdb_artifact_revisions \
                             WHERE scope=?1 AND write_cursor=?2 LIMIT 2",
                        )
                        .map_err(|_| "storage")?;
                    let found: Vec<(String, i64)> = cur_stmt
                        .query_map(params![&row_scope, cursor_val], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                        })
                        .map_err(|_| "storage")?
                        .collect::<rusqlite::Result<Vec<_>>>()
                        .map_err(|_| "storage")?;
                    if found.len() != 1 {
                        permitted = false;
                        break;
                    }
                    let class = match found[0].0.as_str() {
                        "node" => Class::Node,
                        "edge" => Class::Edge,
                        _ => {
                            permitted = false;
                            break;
                        }
                    };
                    let rowid: Option<i64> = c
                        .query_row(
                            &format!(
                                "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2",
                                class.table()
                            ),
                            params![&row_scope, cursor_val],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(|_| "storage")?;
                    let Some(rowid) = rowid else {
                        permitted = false;
                        break;
                    };
                    let loc = Locator {
                        class,
                        rowid,
                        cursor: cursor_val,
                        revision_rowid: Some(found[0].1),
                    };
                    let (_, cls) = Self::summary(&c, &loc, policy)?;
                    if !policy.permits(cls) {
                        permitted = false;
                        break;
                    }
                }
            }
            if inner_budget_hit {
                partial = true;
                break;
            }

            // Classify affected_revision_ids_json and cache resolved targets for handle minting.
            let mut resolved_affected: Vec<(String, Locator, Value)> = Vec::new();
            if permitted {
                for rev_id in affected_revision_ids.as_deref().unwrap_or(&[]) {
                    if std::time::Instant::now() >= deadline {
                        time_capped = true;
                        inner_budget_hit = true;
                        break;
                    }
                    ref_work += 1;
                    if ref_work > MAX_REF_WORK {
                        inner_budget_hit = true;
                        break;
                    }
                    let Some((loc, rec, cls)) = resolve_revision(&row_scope, rev_id)? else {
                        permitted = false;
                        break;
                    };
                    if !policy.permits(cls) {
                        permitted = false;
                        break;
                    }
                    let dep_cls = check_closure("source_revision", &row_scope, rev_id)?;
                    if !policy.permits(dep_cls) {
                        permitted = false;
                        break;
                    }
                    resolved_affected.push((rev_id.clone(), loc, rec));
                }
            }
            if inner_budget_hit {
                partial = true;
                break;
            }

            // Classify ALL <= 1024 source_refs before any display truncation.
            if permitted {
                for (ref_kind, ref_value) in &all_source_refs {
                    if std::time::Instant::now() >= deadline {
                        time_capped = true;
                        inner_budget_hit = true;
                        break;
                    }
                    ref_work += 1;
                    if ref_work > MAX_REF_WORK {
                        inner_budget_hit = true;
                        break;
                    }
                    match ref_kind.as_str() {
                        "artifact_revision_id" | "source_revision_id" => {
                            let Some((_, _, cls)) = resolve_revision(&row_scope, ref_value)? else {
                                permitted = false;
                                break;
                            };
                            if !policy.permits(cls) {
                                permitted = false;
                                break;
                            }
                            let dep_cls = check_closure("source_revision", &row_scope, ref_value)?;
                            if !policy.permits(dep_cls) {
                                permitted = false;
                                break;
                            }
                        }
                        "source_id" => {
                            let dep_cls = check_closure("source_bucket", &row_scope, ref_value)?;
                            if !policy.permits(dep_cls) {
                                permitted = false;
                                break;
                            }
                        }
                        _ => {
                            permitted = false;
                            break;
                        }
                    }
                }
            }
            if inner_budget_hit {
                partial = true;
                break;
            }

            let item = if permitted {
                let total_refs = all_source_refs.len();
                let displayed_refs: Vec<Value> = all_source_refs
                    .into_iter()
                    .take(MAX_DISPLAY_SOURCE_REFS)
                    .map(|(k, v)| json!({"ref_kind": k, "ref_value": v}))
                    .collect();
                let mut affected_targets = Vec::with_capacity(resolved_affected.len());
                // Estimate size with placeholder handle first so we only mint handles if item fits.
                let placeholder_handle = "0".repeat(64);
                for (rev_id, _, rec) in &resolved_affected {
                    affected_targets.push(json!({
                        "revision_id": rev_id,
                        "handle": placeholder_handle,
                        "record": rec,
                    }));
                }
                let mut candidate = json!({
                    "scope": row_scope,
                    "operation_id": operation_id,
                    "outcome": row_outcome,
                    "operations_count": operations_count,
                    "request_sha256": request_sha256,
                    "refused_operation_index": refused_operation_index,
                    "refused_field_path": refused_field_path,
                    "reason_codes": reason_codes.unwrap_or_default(),
                    "affected_revision_ids": affected_revision_ids.unwrap_or_default(),
                    "affected_targets": affected_targets,
                    "resulting_write_boundary": resulting_write_boundary.map(|v| v.to_string()),
                    "resulting_dependency_generation": resulting_dependency_generation.map(|v| v.to_string()),
                    "pending_projection_write_cursors": pending_cursors.unwrap_or_default(),
                    "closure_operation_ids": closure_ops.unwrap_or_default(),
                    "projection_generation_id": projection_generation_id,
                    "source_refs": displayed_refs,
                    "source_refs_total": total_refs,
                    "source_refs_truncated": total_refs > MAX_DISPLAY_SOURCE_REFS,
                    "redacted_by_policy": false,
                });
                let size = serde_json::to_vec(&candidate).map_err(|_| "storage")?.len() + 100;
                if bytes + size > RESPONSE - 16384 {
                    if items.is_empty() {
                        return Err("budget_exhausted");
                    }
                    partial = true;
                    break;
                }
                if let Some(arr) = candidate["affected_targets"].as_array_mut() {
                    for (entry, (_, loc, _)) in arr.iter_mut().zip(resolved_affected) {
                        entry["handle"] = json!(self.mint(loc));
                    }
                }
                bytes += size;
                candidate
            } else {
                let candidate = json!({
                    "scope": if scope.is_none() { Value::Null } else { json!(row_scope) },
                    "operation_id": operation_id,
                    "outcome": row_outcome,
                    "operations_count": operations_count,
                    "resulting_write_boundary": resulting_write_boundary.map(|v| v.to_string()),
                    "request_sha256": Value::Null,
                    "refused_operation_index": Value::Null,
                    "refused_field_path": Value::Null,
                    "reason_codes": [],
                    "affected_revision_ids": [],
                    "affected_targets": [],
                    "source_refs": [],
                    "source_refs_total": 0,
                    "source_refs_truncated": false,
                    "pending_projection_write_cursors": [],
                    "closure_operation_ids": [],
                    "projection_generation_id": Value::Null,
                    "resulting_dependency_generation": Value::Null,
                    "redacted_by_policy": true,
                });
                let size = serde_json::to_vec(&candidate).map_err(|_| "storage")?.len() + 100;
                if bytes + size > RESPONSE - 16384 {
                    if items.is_empty() {
                        return Err("budget_exhausted");
                    }
                    partial = true;
                    break;
                }
                bytes += size;
                redacted += 1;
                candidate
            };

            last_processed = Some((row_scope, operation_id));
            items.push(item);
        }

        let continuation = if partial {
            last_processed.map(|(after_scope, after_operation_id)| {
                self.insert_receipt_cursor(ReceiptCursorEntry {
                    scope_filter: scope.map(str::to_string),
                    outcome_filter: outcome.map(str::to_string),
                    policy,
                    after_scope,
                    after_operation_id,
                })
            })
        } else {
            None
        };
        let reason = if time_capped {
            Some("operation_work_deadline")
        } else if partial {
            Some("page_or_work_or_byte_cap")
        } else {
            None
        };
        let result = json!({
            "status": if partial { "partial" } else { "complete" },
            "items": items,
            "context": Self::finished(context),
            "scope": {
                "scope_filter": scope,
                "outcome_filter": outcome,
                "limit": limit,
                "examined": examined,
                "returned": items.len(),
                "withheld": withheld,
                "redacted": redacted,
                "continuation": continuation,
                "ordering": if scope.is_some() { "operation_id_ascending" } else { "scope_then_operation_id_ascending" },
                "policy": policy,
                "response_byte_cap": RESPONSE,
                "work_deadline_millis": WORK_TIME.as_millis(),
                "reason": reason,
            },
        });
        if serde_json::to_vec(&result).map_err(|_| "storage")?.len() > RESPONSE {
            return Err("budget_exhausted");
        }
        Ok(result)
    }
    pub(crate) fn validate_path_exclusions(
        &self,
        raw: &str,
    ) -> Result<(std::path::PathBuf, u64, u64), &'static str> {
        use std::os::unix::fs::MetadataExt;
        if raw.is_empty()
            || raw.contains('\0')
            || raw.ends_with('/')
            || raw.ends_with('\\')
            || raw.split(['/', '\\']).any(|seg| seg == "." || seg == "..")
        {
            return Err("invalid_destination");
        }
        let raw_path = std::path::Path::new(raw);
        if !raw_path.is_absolute() {
            return Err("invalid_destination");
        }
        let file_name = raw_path.file_name().ok_or("invalid_destination")?;
        let parent = raw_path
            .parent()
            .ok_or("invalid_destination")?
            .canonicalize()
            .map_err(|_| "invalid_destination")?;
        if !parent.is_dir() {
            return Err("invalid_destination");
        }
        let destination = parent.join(file_name);
        let live_db =
            self.session.path.canonicalize().unwrap_or_else(|_| self.session.path.clone());
        for base in [&self.session.path, &live_db] {
            let product = base.as_os_str().to_string_lossy();
            if ["", ".lock", ".rlock", "-wal", "-shm", "-journal"]
                .iter()
                .any(|suffix| destination == std::path::Path::new(&format!("{product}{suffix}")))
            {
                return Err("invalid_destination");
            }
        }
        let components = destination
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        if components.iter().any(|s| s == "huggingface")
            || components.windows(2).any(|w| w == ["fathomdb", "embedders"])
        {
            return Err("invalid_destination");
        }
        let canon_private = self.session.private_root.as_ref().and_then(|p| p.canonicalize().ok());
        let canon_source_cache =
            self.session.source_cache.as_ref().and_then(|p| p.canonicalize().ok());
        let current_cache =
            self.session.source_cache_hint.as_ref().and_then(|p| p.canonicalize().ok());
        if self.session.private_root.as_ref().is_some_and(|p| destination.starts_with(p))
            || canon_private.as_ref().is_some_and(|p| destination.starts_with(p))
            || self.session.source_cache.as_ref().is_some_and(|p| destination.starts_with(p))
            || canon_source_cache.as_ref().is_some_and(|p| destination.starts_with(p))
            || current_cache.as_ref().is_some_and(|p| destination.starts_with(p))
        {
            return Err("invalid_destination");
        }
        let parent_meta = parent.metadata().map_err(|_| "invalid_destination")?;
        Ok((destination, parent_meta.dev(), parent_meta.ino()))
    }
    pub(crate) fn export_destination(
        &self,
        destination: &std::path::Path,
    ) -> Result<std::path::PathBuf, &'static str> {
        let raw = destination.to_str().ok_or("invalid_destination")?;
        let (canonical, _, _) = self.validate_path_exclusions(raw)?;
        Ok(canonical)
    }
    pub(crate) fn check_destination_safe_for_read(
        &self,
        raw: &str,
    ) -> Result<SafeReadPath, &'static str> {
        use std::os::unix::fs::MetadataExt;
        let (canonical, parent_dev, parent_ino) = self.validate_path_exclusions(raw)?;
        let mut db_identities = Vec::new();
        let live_db =
            self.session.path.canonicalize().unwrap_or_else(|_| self.session.path.clone());
        for base in [&self.session.path, &live_db] {
            let product = base.as_os_str().to_string_lossy();
            for suffix in ["", ".lock", ".rlock", "-wal", "-shm", "-journal"] {
                let candidate = format!("{product}{suffix}");
                for meta in
                    [std::fs::symlink_metadata(&candidate).ok(), std::fs::metadata(&candidate).ok()]
                        .into_iter()
                        .flatten()
                {
                    let id = (meta.dev(), meta.ino());
                    if !db_identities.contains(&id) {
                        db_identities.push(id);
                    }
                }
            }
        }
        Ok(SafeReadPath {
            path: canonical,
            parent_device: parent_dev,
            parent_inode: parent_ino,
            db_identities,
        })
    }
    pub(crate) fn authorize_export(
        &mut self,
        handle: &str,
        destination: &std::path::Path,
    ) -> Result<Value, &'static str> {
        use std::os::unix::fs::MetadataExt;
        let locator = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        let c = self.session.connection()?;
        let (_, classification) = Self::summary(&c, &locator, self.session.policy)?;
        if !classification.known {
            return Err("unknown_classification");
        }
        if !classification.erased {
            return Err("unavailable");
        }
        if !self.session.policy.permits(classification) {
            return Err("refused");
        }
        let content = crate::window::Column::open(
            &c,
            locator.class.table(),
            locator.class.body(),
            locator.rowid,
        )?;
        if content.len().is_none() {
            return Err("unavailable");
        }
        let identity = crate::window::Column::open(
            &c,
            locator.class.table(),
            if locator.class.canonical() { "logical_id" } else { "record_key" },
            locator.rowid,
        )?;
        if identity.len().is_some_and(|n| n > CHUNK) {
            return Err("budget_exhausted");
        }
        let destination = self.export_destination(destination)?;
        let parent = destination.parent().ok_or("invalid_destination")?;
        let metadata = parent.metadata().map_err(|_| "invalid_destination")?;
        Ok(
            json!({"status":"complete","destination":destination,"parent_device":metadata.dev().to_string(),"parent_inode":metadata.ino().to_string()}),
        )
    }
    pub(crate) fn export_to(
        &mut self,
        handle: &str,
        destination: &std::path::Path,
    ) -> Result<Value, &'static str> {
        self.export_to_sink(handle, destination, None)
    }
    pub(crate) fn export_to_sink(
        &mut self,
        handle: &str,
        destination: &std::path::Path,
        sink: Option<std::fs::File>,
    ) -> Result<Value, &'static str> {
        use std::os::unix::fs::OpenOptionsExt;
        let locator = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        let c = self.session.connection()?;
        let (record, classification) = Self::summary(&c, &locator, self.session.policy)?;
        if !classification.known {
            return Err("unknown_classification");
        }
        if !classification.erased {
            return Err("unavailable");
        }
        if !self.session.policy.permits(classification) {
            return Err("refused");
        }
        let context = self.context(&c)?;
        let identity_column = if locator.class.canonical() { "logical_id" } else { "record_key" };
        let identity_value =
            crate::window::Column::open(&c, locator.class.table(), identity_column, locator.rowid)?;
        if identity_value.len().is_some_and(|n| n > CHUNK) {
            return Err("budget_exhausted");
        }
        let identity = identity_value
            .read(0, CHUNK)?
            .map(|bytes| String::from_utf8(bytes).map_err(|_| "invalid_utf8"))
            .transpose()?;
        drop(identity_value);
        let content = crate::window::Column::open(
            &c,
            locator.class.table(),
            locator.class.body(),
            locator.rowid,
        )?;
        let total = content.len().ok_or("unavailable")?;
        drop(content);
        drop(c);
        let destination = self.export_destination(destination)?;
        let scope = crate::export::ExportScope {
            database: self.session.database_id.clone(),
            attachment: self.attachment.clone(),
            class: locator.class,
            cursor: locator.cursor.to_string(),
            revision: record["revision_id"].as_str().map(String::from),
            identity: if locator.class.canonical() { identity.clone() } else { None },
            collection: record["collection_name"].as_str().map(String::from),
            key: if locator.class.canonical() { None } else { identity },
            observation: json!({"initial_read":Self::finished(context),"snapshot":"separate_authorized_chunk_transactions"}),
        };
        let mut output = match sink {
            Some(file) => file,
            None => std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&destination)
                .map_err(|_| "destination_unavailable")?,
        };
        let policy = self.session.policy;
        let mut offset = 0;
        let mut empty = total == 0;
        let chunks = std::iter::from_fn(|| {
            if offset >= total && !empty {
                return None;
            }
            empty = false;
            let result = (|| {
                let c = self.session.connection()?;
                let (_, classification) = Self::summary(&c, &locator, policy)?;
                if !classification.known
                    || !classification.erased
                    || !policy.permits(classification)
                {
                    return Ok(crate::export::CheckedChunk {
                        bytes: vec![],
                        classification,
                        available: true,
                    });
                }
                let value = crate::window::Column::open(
                    &c,
                    locator.class.table(),
                    locator.class.body(),
                    locator.rowid,
                )?;
                let bytes = value.read(offset, CHUNK)?.ok_or("unavailable")?;
                if bytes.is_empty() && offset < total {
                    return Err("unavailable");
                }
                offset += bytes.len();
                Ok(crate::export::CheckedChunk { bytes, classification, available: true })
            })();
            Some(result.unwrap_or_else(|_| {
                offset = total;
                crate::export::CheckedChunk {
                    bytes: vec![],
                    classification: Classification {
                        inactive: false,
                        erased: true,
                        telemetry: false,
                        known: false,
                    },
                    available: false,
                }
            }))
        });
        let mut result = crate::export::stream(&mut output, &scope, policy, chunks, || false);
        if result.status == "complete" && output.sync_all().is_err() {
            result.status = "partial";
            result.error = Some("sync_failed");
        }
        Ok(
            json!({"status":result.status,"bytes_written":result.bytes_written.to_string(),"payload_bytes":result.payload_bytes.to_string(),"error":result.error,"scope":scope}),
        )
    }
    fn has_pending_erasure(c: &crate::session::ReadConnection) -> Result<bool, &'static str> {
        let map_err = |err: rusqlite::Error| {
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
                "budget_exhausted"
            } else {
                "storage"
            }
        };
        let pending_closures: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM _fathomdb_dependency_closures WHERE cause IN ('purged','source_erased') AND phase!='complete')",
                [],
                |r| r.get(0),
            )
            .map_err(map_err)?;
        if pending_closures {
            return Ok(true);
        }
        let active_physical: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure' OR (key='_fathomdb_fts_sanitation' AND json_extract(value,'$.phase') IN ('cleaning','finalizing')))",
                [],
                |r| r.get(0),
            )
            .map_err(map_err)?;
        if active_physical {
            return Ok(true);
        }
        let non_terminal_requests: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM _fathomdb_erasure_requests WHERE phase NOT IN ('complete','withdrawn_before_removal'))",
                [],
                |r| r.get(0),
            )
            .map_err(map_err)?;
        if non_terminal_requests {
            return Ok(true);
        }
        let pending_redactions: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM operational_mutations WHERE collection_name='erasure_pending_redaction')",
                [],
                |r| r.get(0),
            )
            .map_err(map_err)?;
        Ok(pending_redactions)
    }
    pub(crate) fn check_nonexistent_path(path: &std::path::Path) -> Result<(), &'static str> {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => Err("invalid_destination"),
            Ok(_) => Err("destination_unavailable"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("invalid_destination"),
        }
    }
    fn validate_maintenance_destination(
        &self,
        raw: &str,
        companions: &[&str],
        refuse_db_parent: bool,
    ) -> Result<std::path::PathBuf, &'static str> {
        if raw.is_empty()
            || raw.contains('\0')
            || raw.ends_with('/')
            || raw.ends_with('\\')
            || raw.split(['/', '\\']).any(|seg| seg == "." || seg == "..")
        {
            return Err("invalid_destination");
        }
        let raw_path = std::path::Path::new(raw);
        if !raw_path.is_absolute() {
            return Err("invalid_destination");
        }
        let file_name = raw_path.file_name().ok_or("invalid_destination")?;
        let parent = raw_path
            .parent()
            .ok_or("invalid_destination")?
            .canonicalize()
            .map_err(|_| "invalid_destination")?;
        if !parent.is_dir() {
            return Err("invalid_destination");
        }
        let destination = parent.join(file_name);
        let live_db =
            self.session.path.canonicalize().unwrap_or_else(|_| self.session.path.clone());
        let product = live_db.as_os_str().to_string_lossy();
        if ["", ".lock", ".rlock", "-wal", "-shm", "-journal"]
            .iter()
            .any(|suffix| destination == std::path::Path::new(&format!("{product}{suffix}")))
        {
            return Err("invalid_destination");
        }
        if refuse_db_parent && live_db.parent().is_some_and(|p| destination == p) {
            return Err("invalid_destination");
        }
        let components = destination
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        if components.iter().any(|s| s == "huggingface")
            || components.windows(2).any(|w| w == ["fathomdb", "embedders"])
        {
            return Err("invalid_destination");
        }
        let canon_private = self.session.private_root.as_ref().and_then(|p| p.canonicalize().ok());
        let canon_source_cache =
            self.session.source_cache.as_ref().and_then(|p| p.canonicalize().ok());
        let current_cache =
            self.session.source_cache_hint.as_ref().and_then(|p| p.canonicalize().ok());
        if self.session.private_root.as_ref().is_some_and(|p| destination.starts_with(p))
            || canon_private.as_ref().is_some_and(|p| destination.starts_with(p))
            || self.session.source_cache.as_ref().is_some_and(|p| destination.starts_with(p))
            || canon_source_cache.as_ref().is_some_and(|p| destination.starts_with(p))
            || current_cache.as_ref().is_some_and(|p| destination.starts_with(p))
        {
            return Err("invalid_destination");
        }
        Self::check_nonexistent_path(raw_path)?;
        Self::check_nonexistent_path(&destination)?;
        for suffix in companions {
            let mut os = destination.as_os_str().to_os_string();
            os.push(suffix);
            Self::check_nonexistent_path(std::path::Path::new(&os))?;
        }
        Ok(destination)
    }
    pub(crate) fn prepare_database_backup(
        &mut self,
        destination: &str,
    ) -> Result<Value, &'static str> {
        use std::os::unix::fs::MetadataExt;
        if self.session.policy.no_show_inactive {
            return Err("refused");
        }
        let destination = self.validate_maintenance_destination(
            destination,
            &[".part", ".sha256", ".sha256.part"],
            false,
        )?;
        let c = self.session.connection()?;
        if !self.session.policy.show_erased && Self::has_pending_erasure(&c)? {
            return Err("queued_erasure_pending");
        }
        drop(c);
        if !self.session.cached_cpu {
            let report = self.session.engine()?.backup(&destination).map_err(|err| match err {
                fathomdb_engine::EngineError::Closing => "attachment_expired",
                _ => "backup_failed",
            })?;
            let sha256_path = format!("{}.sha256", report.path.display());
            return Ok(json!({
                "status": "complete",
                "staged": false,
                "path": report.path,
                "sha256_path": sha256_path,
                "sha256": report.sha256,
                "bytes": report.bytes,
                "schema_version": report.schema_version,
            }));
        }
        let private_root = self.session.private_root.as_ref().ok_or("backup_failed")?;
        let stage_dir = private_root.join("work").join(format!("backup-{}", nonce()));
        std::fs::create_dir(&stage_dir).map_err(|_| "backup_failed")?;
        let file_name = destination.file_name().ok_or("invalid_destination")?;
        let stage_target = stage_dir.join(file_name);
        let report = match self.session.engine()?.backup(&stage_target) {
            Ok(report) => report,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&stage_dir);
                return Err(match err {
                    fathomdb_engine::EngineError::Closing => "attachment_expired",
                    _ => "backup_failed",
                });
            }
        };
        let parent = destination.parent().ok_or("invalid_destination")?;
        let metadata = match parent.metadata() {
            Ok(meta) => meta,
            Err(_) => {
                let _ = std::fs::remove_dir_all(&stage_dir);
                return Err("invalid_destination");
            }
        };
        let staged_sha256_path = format!("{}.sha256", report.path.display());
        let final_sha256_path = format!("{}.sha256", destination.display());
        Ok(json!({
            "status": "complete",
            "staged": true,
            "stage_dir": stage_dir,
            "staged_path": report.path,
            "staged_sha256_path": staged_sha256_path,
            "parent_device": metadata.dev().to_string(),
            "parent_inode": metadata.ino().to_string(),
            "path": destination,
            "sha256_path": final_sha256_path,
            "sha256": report.sha256,
            "bytes": report.bytes,
            "schema_version": report.schema_version,
        }))
    }
    pub(crate) fn prepare_database_export(
        &mut self,
        destination: &str,
        format: &str,
        include_vectors: bool,
        include_audit: bool,
    ) -> Result<Value, &'static str> {
        if !matches!(format, "dir" | "tar") {
            return Err("invalid_range");
        }
        if self.session.policy.no_show_inactive {
            return Err("refused");
        }
        if include_audit && !self.session.policy.show_erased {
            return Err("refused");
        }
        let has_tar_ext =
            std::path::Path::new(destination).extension().and_then(|e| e.to_str()) == Some("tar");
        if (format == "tar") != has_tar_ext {
            return Err("invalid_destination");
        }
        let companions: &[&str] = if format == "tar" { &[".part", ".stage.d"] } else { &[".part"] };
        let destination = self.validate_maintenance_destination(destination, companions, true)?;
        let c = self.session.connection()?;
        if Self::has_pending_erasure(&c)? {
            return Err("queued_erasure_pending");
        }
        drop(c);
        self.clear_graph_cursors();
        self.session.release_engine()?;
        Ok(json!({
            "status": "complete",
            "db_path": self.session.path,
            "db_device": self.session.fingerprint.device.to_string(),
            "db_inode": self.session.fingerprint.inode.to_string(),
            "destination": destination,
            "format": format,
            "include_vectors": include_vectors,
            "include_audit": include_audit,
        }))
    }
    pub(crate) fn resume_engine(&mut self) -> Result<Value, &'static str> {
        self.session.resume_engine()?;
        Ok(json!({"status": "complete"}))
    }
    pub(crate) fn metrics(&mut self, scope: Option<&str>) -> Result<Value, &'static str> {
        fn capped_map(
            map: &std::collections::BTreeMap<String, u64>,
        ) -> serde_json::Map<String, Value> {
            let mut out = serde_json::Map::new();
            for (k, &v) in map.iter().take(256) {
                if k.len() <= 256 {
                    out.insert(k.clone(), json!(v));
                }
            }
            out
        }
        fn histogram_json(h: &fathomdb_engine::HistogramSnapshot) -> Value {
            json!({
                "count": h.count,
                "sum_us": h.sum_us,
                "max_us": h.max_us,
                "p50_us": h.percentile_upper_us(0.50),
                "p95_us": h.percentile_upper_us(0.95),
                "p99_us": h.percentile_upper_us(0.99),
                "buckets": h.buckets,
            })
        }

        if scope.is_some_and(|s| s.len() > 65536) {
            return Err("unsupported_constraint");
        }
        let target_scope = scope.unwrap_or("");
        self.switch_engine_scope(target_scope).map_err(|f| f.error)?;
        let started = crate::session::epoch_ms();
        let snap = self.session.engine()?.metrics_snapshot().map_err(|_| "storage")?;
        let c = self.session.connection()?;
        let vector_retention = Self::read_vector_retention(&c)?;
        let vector_chunks = Self::read_vector_chunks(&c, scope)?;
        let ended = crate::session::epoch_ms();
        let fragmentation_ratio = snap.fragmentation_ratio.filter(|v| v.is_finite());
        let value = json!({
            "status": "complete",
            "vector_retention": vector_retention,
            "vector_chunks": vector_chunks,
            "scope": {
                "engine_scope": self.session.engine_scope,
                "storage_gauges_available": snap.storage_gauges_available,
                "counter_semantics": "per_engine_handle_in_process; reset_on_attach_or_scope_switch",
                "policy": self.session.policy,
            },
            "timing": {
                "read_started_epoch_ms": started.to_string(),
                "read_ended_epoch_ms": ended.to_string(),
            },
            "engine_status": {
                "wal_bytes": snap.status.wal_bytes,
                "wal_exists": snap.status.wal_exists,
                "wal_warning_threshold_bytes": snap.status.wal_warning_threshold_bytes,
                "wal_growth_warning": snap.status.wal_growth_warning,
                "is_readonly": snap.status.is_readonly,
                "immutable": self.session.immutable,
            },
            "storage_gauges": {
                "db_bytes": snap.db_bytes,
                "page_count": snap.page_count,
                "freelist_count": snap.freelist_count,
                "page_size": snap.page_size,
                "fragmentation_ratio": fragmentation_ratio,
                "projection_lag_rows": snap.projection_lag_rows,
                "owed_physical_erasures_count": snap.owed_physical_erasures_count,
                "erasure_incomplete_by_stage": capped_map(&snap.erasure_incomplete_by_stage),
            },
            "queues_and_devices": {
                "projection_queue_depth": snap.projection_queue_depth,
                "projection_commit_failures": snap.projection_commit_failures,
                "embed_dispatch_queue_depth": snap.embed_dispatch_queue_depth,
                "embed_dispatch_active": snap.embed_dispatch_active,
                "overloaded_rejections": snap.overloaded_rejections,
                "wal_checkpoint_busy_count": snap.wal_checkpoint_busy_count,
                "incremental_vacuum_pages_reclaimed": snap.incremental_vacuum_pages_reclaimed,
                "reader_pool_busy_count": snap.reader_pool_busy_count,
                "dropped_events": snap.dropped_events,
                "mean_device": snap.mean_device.as_label(),
                "cls_device": snap.cls_device.as_label(),
                "reranker_device": snap.reranker_device.as_label(),
                "models_loaded_bitmap": snap.models_loaded_bitmap,
                "release_models_calls": snap.release_models_calls,
                "release_models_busy_rejections": snap.release_models_busy_rejections,
                "tegra_pool_used_bytes": snap.tegra_pool_used_bytes,
                "tegra_pool_reserved_bytes": snap.tegra_pool_reserved_bytes,
                "cuda_pool_exhausted_count": snap.cuda_pool_exhausted_count,
                "cuda_context_lost_count": snap.cuda_context_lost_count,
            },
            "counters": {
                "queries": snap.counters.queries,
                "writes": snap.counters.writes,
                "write_rows": snap.counters.write_rows,
                "admin_ops": snap.counters.admin_ops,
                "cache_hit": snap.counters.cache_hit,
                "cache_miss": snap.counters.cache_miss,
                "errors_by_code": capped_map(&snap.counters.errors_by_code),
                "degradations_by_reason": capped_map(&snap.degradations_by_reason),
                "soft_fallback_count": snap.soft_fallback_count,
                "rerank_fallback_count": snap.rerank_fallback_count,
                "frozen_read_state_drifted_count": snap.frozen_read_state_drifted_count,
                "actuation_idempotent_replay_count": snap.actuation_idempotent_replay_count,
            },
            "histograms": {
                "write_commit": histogram_json(&snap.write_commit),
                "writer_lock_wait": histogram_json(&snap.writer_lock_wait),
                "embed_dispatch_wait": histogram_json(&snap.embed_dispatch_wait),
                "reader_pool_wait": histogram_json(&snap.reader_pool_wait),
            },
        });
        if serde_json::to_vec(&value).map_err(|_| "storage")?.len() > RESPONSE {
            return Err("budget_exhausted");
        }
        Ok(value)
    }
    fn detail_facts(&self, representation: &str, total: Option<usize>) -> Value {
        json!({
            "storage":{"state":if total.is_none(){"null"}else{"present"},"representation":representation,"bytes":total.map(|n|n.to_string()),"source":"inspector_current_layout","scope":"exact_representation","observation":"detail_context"},
            "eligibility":{"inspection":"allowed","retrieval":"unknown","reason":"retrieval_not_evaluated_by_this_route","source":"inspector_current_layout","scope":"exact_representation","observation":"detail_context"},
            "readiness":{"representation_read":"ready","retrieval":"unknown","reason":"successful_exact_read_is_not_a_retrieval_readiness_proof","source":"inspector_current_layout","scope":"exact_representation","observation":"detail_context"},
            "runtime":{"record_inspection":"available","dense_query":if self.session.cached_cpu{"available"}else{"unavailable"},"reason":if self.session.cached_cpu{"production_default_sealed_cache_cpu"}else{"session_opened_with_embedder_none"},"scope":"inspector_session","source":"Session::attach"}
        })
    }
    pub(crate) fn detail(&mut self, handle: &str) -> Result<Value, &'static str> {
        self.detail_field(handle, "body")
    }
    pub(crate) fn detail_field(
        &mut self,
        handle: &str,
        field: &str,
    ) -> Result<Value, &'static str> {
        if self.attributes.contains_key(handle) {
            let origin = self.attributes.get(handle).ok_or("reference_expired")?.origin.clone();
            let part = self.attribute_chunk(handle, field, 0, 65536)?;
            let origin_handle = self.mint(origin);
            let mut record = part["attribute"].clone();
            record["handle"] = json!(handle);
            return Ok(
                json!({"status":"complete","record":record,"selected_field":field,"origin_reference":{"class":part["attribute"]["origin"]["class"],"handle":origin_handle},"context":part["context"],"facts":self.detail_facts("scalar_attribute",part["total_bytes"].as_str().and_then(|n|n.parse().ok())),"content":{"state":part["state"],"text":part["text"],"offset":"0","total_bytes":part["total_bytes"],"continuation":part["continuation"]}}),
            );
        }
        let locator = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        let (table, column, rowid) = Self::field(&locator, field)?;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (mut record, class) = Self::summary(&c, &locator, self.session.policy)?;
        if !self.session.policy.permits(class) {
            return Err("refused");
        }
        record["handle"] = json!(handle);
        if locator.class.canonical() {
            record["display_preview"] = Self::display_preview(
                &c,
                &locator,
                std::time::Instant::now() + WORK_TIME,
                &mut 8192,
            )?;
        }
        let value = crate::window::Column::open(&c, table, column, rowid)?;
        let total = value.len();
        let body = value.read(0, 65536)?;
        let (text, next) = utf8_prefix(body.as_deref().unwrap_or_default(), 65536)?;
        let state = if total.is_none() {
            "null"
        } else if total == Some(0) {
            "empty"
        } else {
            "value"
        };
        Ok(
            json!({"status":"complete","record":record,"selected_field":field,"context":Self::finished(context),"facts":self.detail_facts(if field!="body"{"metadata_field"}else if locator.class.canonical(){"canonical_document"}else{"operational_payload"},total),"content":{"state":state,"text":text,"offset":"0","total_bytes":total.map(|n|n.to_string()),"continuation":if next<total.unwrap_or(0){Some(next.to_string())}else{None}}}),
        )
    }
}
fn utf8_prefix(bytes: &[u8], limit: usize) -> Result<(String, usize), &'static str> {
    let end = limit.min(bytes.len());
    let n = match std::str::from_utf8(&bytes[..end]) {
        Ok(_) => end,
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        Err(_) => return Err("invalid_utf8_boundary"),
    };
    Ok((std::str::from_utf8(&bytes[..n]).map_err(|_| "invalid_utf8")?.to_string(), n))
}

#[cfg(test)]
#[path = "../tests/integration/eligibility.rs"]
mod eligibility_tests;

#[path = "predicates.rs"]
pub(crate) mod predicates;

#[path = "lexical.rs"]
pub(crate) mod lexical;

#[path = "vector.rs"]
pub(crate) mod vector;

#[path = "graph.rs"]
pub(crate) mod graph;

#[path = "diagnostics.rs"]
pub(crate) mod diagnostics;

#[path = "distributions.rs"]
pub(crate) mod distributions;

#[path = "workspace.rs"]
pub(crate) mod workspace;

#[path = "filtered_export.rs"]
pub(crate) mod filtered_export;
