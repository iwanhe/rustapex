//! Single-record CRUD for form regions (E05-006).

use std::collections::{BTreeMap, HashSet};

use rustapex_db::{
    DatabaseAdapter, DatabaseTransaction, Dialect, QueryRequest, QueryResult, TableMetadata,
    TransactionOptions, Value,
};
use rustapex_metadata::model::{Item, ItemType, Region};

use crate::rows::{RowFilter, RowRule};
use crate::{AuditSink, DataChange, DataError, DataOperation};

/// A record as item name → value. The primary key is included under its column name.
pub type Record = BTreeMap<String, Value>;

/// The record as the caller read it, item name → value as JSON ([`Value::to_json`]). An update
/// or delete given one is refused with [`DataError::Conflict`] when any readable item in it no
/// longer matches the stored row (optimistic locking, FR-DATA-012). Items it leaves out are not
/// compared.
pub type Expected = BTreeMap<String, serde_json::Value>;

#[derive(Debug, Clone)]
struct Col {
    /// Column name in the database (verified against the catalogue).
    name: String,
    data_type: String,
    quoted: String,
}

/// CRUD plan for one form region over one table.
///
/// Built from metadata + catalogue: which columns are read, which may be written (items with a
/// `source` that are not `read_only` and not `display_only`), and the primary key. The primary key
/// is never updated.
#[derive(Debug, Clone)]
pub struct FormAccess {
    dialect: Dialect,
    table_name: String,
    table_sql: String,
    pk: Col,
    /// (item name, column) read and returned.
    readable: Vec<(String, Col)>,
    /// item name → column that a submitted value may change.
    writable: BTreeMap<String, Col>,
    options: TransactionOptions,
    /// Rows the viewer may access (E07-012).
    rows: RowFilter,
}

impl FormAccess {
    /// Plans CRUD for `region` (which must have a table `source`) over `table`,
    /// limited to the rows `rules` admit: others are not found, and a change that would put a
    /// record outside them is refused.
    pub fn new(
        dialect: Dialect,
        region: &Region,
        table: &TableMetadata,
        rules: &[RowRule],
    ) -> Result<Self, DataError> {
        let source = region.table_source().ok_or_else(|| {
            DataError::Unsupported(format!("region `{}` has no table source", region.id))
        })?;
        let column = |name: &str| -> Result<Col, DataError> {
            let meta = table
                .columns
                .iter()
                .find(|c| c.name == name)
                .ok_or_else(|| {
                    DataError::Unsupported(format!(
                        "column `{name}` does not exist in `{}.{}`",
                        table.schema, table.name
                    ))
                })?;
            Ok(Col {
                name: meta.name.clone(),
                data_type: meta.data_type.clone(),
                quoted: dialect.quote_ident(&meta.name)?,
            })
        };

        let pk_name = match &source.primary_key {
            Some(pk) => pk.clone(),
            None => {
                let pks: Vec<_> = table.columns.iter().filter(|c| c.primary_key).collect();
                match pks.as_slice() {
                    [one] => one.name.clone(),
                    [] => {
                        return Err(DataError::Unsupported(format!(
                            "`{}.{}` has no primary key; set `source.primary_key`",
                            table.schema, table.name
                        )));
                    }
                    _ => {
                        return Err(DataError::Unsupported(format!(
                            "`{}.{}` has a composite primary key, which forms do not support yet",
                            table.schema, table.name
                        )));
                    }
                }
            }
        };
        let pk = column(&pk_name)?;

        let mut readable = vec![(pk.name.clone(), pk.clone())];
        let mut seen: HashSet<String> = HashSet::from([pk.name.clone()]);
        let mut writable = BTreeMap::new();
        for item in &region.items {
            let Some(col_name) = &item.source else {
                continue;
            };
            let col = column(col_name)?;
            if seen.insert(item.name.clone()) {
                readable.push((item.name.clone(), col.clone()));
            }
            if is_writable(item) {
                writable.insert(item.name.clone(), col);
            }
        }

        Ok(Self {
            dialect,
            table_name: format!("{}.{}", table.schema, table.name),
            table_sql: dialect.quote_qualified(Some(&table.schema), &table.name)?,
            pk,
            readable,
            writable,
            options: TransactionOptions {
                statement_timeout: Some(std::time::Duration::from_secs(30)),
            },
            rows: RowFilter::new(rules, table)?,
        })
    }

    /// Item names a submitted record may set.
    pub fn writable_items(&self) -> impl Iterator<Item = &str> {
        self.writable.keys().map(String::as_str)
    }

    /// The primary key of `record` as text (the form's record key); `None` when it is null.
    #[must_use]
    pub fn key_text(&self, record: &Record) -> Option<String> {
        match record.get(&self.pk.name)? {
            Value::Null => None,
            v => Some(record_id(Some(v))),
        }
    }

    /// Coerces a primary key from text (e.g. a URL segment) using the column's type.
    pub fn primary_key(&self, raw: &str) -> Result<Value, DataError> {
        crate::coerce_str(&self.pk.name, &self.pk.data_type, raw)
    }

    /// Coerces submitted JSON values (item name → JSON) to typed values, rejecting any item that
    /// may not be written. Use this on untrusted input before [`create`](Self::create) /
    /// [`update`](Self::update).
    pub fn coerce_input(
        &self,
        input: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Record, DataError> {
        input
            .iter()
            .map(|(item, raw)| {
                let col = self
                    .writable
                    .get(item)
                    .ok_or_else(|| DataError::NotAllowed(item.clone()))?;
                Ok((item.clone(), crate::coerce_json(item, &col.data_type, raw)?))
            })
            .collect()
    }

    pub async fn fetch(&self, db: &dyn DatabaseAdapter, pk: &Value) -> Result<Record, DataError> {
        let mut params = vec![pk.clone()];
        let sql = format!(
            "select {} from {} where {} = {}{}",
            self.select_list(),
            self.table_sql,
            self.pk.quoted,
            self.dialect.placeholder(1),
            self.rows.and(self.dialect, &mut params)?
        );
        let result = db
            .query(QueryRequest::new(sql, params).with_max_rows(1))
            .await?;
        self.single(result)
    }

    /// Inserts a record and returns it as stored (defaults and identity values included).
    pub async fn create(
        &self,
        db: &dyn DatabaseAdapter,
        audit: &dyn AuditSink,
        values: &Record,
    ) -> Result<Record, DataError> {
        let (cols, params) = self.assignments(values)?;
        let sql = if cols.is_empty() {
            format!(
                "insert into {} default values returning {}",
                self.table_sql,
                self.select_list()
            )
        } else {
            let placeholders: Vec<String> = (1..=params.len())
                .map(|i| self.dialect.placeholder(i))
                .collect();
            format!(
                "insert into {} ({}) values ({}) returning {}",
                self.table_sql,
                cols.join(", "),
                placeholders.join(", "),
                self.select_list()
            )
        };
        let mut tx = db.begin(self.options).await?;
        let new = self.single(tx.query(QueryRequest::new(sql, params)).await?)?;
        let tx = self.still_accessible(tx, &new).await?;
        self.audit_and_commit(tx, audit, DataOperation::Create, &new, None, Some(&new))
            .await?;
        Ok(new)
    }

    /// Updates the writable columns present in `values`; the primary key never changes.
    pub async fn update(
        &self,
        db: &dyn DatabaseAdapter,
        audit: &dyn AuditSink,
        pk: &Value,
        values: &Record,
        expected: Option<&Expected>,
    ) -> Result<Record, DataError> {
        let (cols, mut params) = self.assignments(values)?;
        let mut tx = db.begin(self.options).await?;
        let old = self.lock(tx.as_mut(), pk).await?;
        if let Some(changed) = self.changed_since(&old, expected) {
            return Err(self.refuse(tx, audit, &old, Some(values), changed).await);
        }
        if cols.is_empty() {
            tx.rollback().await?;
            return Ok(old);
        }
        let sets: Vec<String> = cols
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = {}", self.dialect.placeholder(i + 1)))
            .collect();
        params.push(pk.clone());
        let sql = format!(
            "update {} set {} where {} = {} returning {}",
            self.table_sql,
            sets.join(", "),
            self.pk.quoted,
            self.dialect.placeholder(params.len()),
            self.select_list()
        );
        let new = self.single(tx.query(QueryRequest::new(sql, params)).await?)?;
        let tx = self.still_accessible(tx, &new).await?;
        self.audit_and_commit(
            tx,
            audit,
            DataOperation::Update,
            &new,
            Some(&old),
            Some(&new),
        )
        .await?;
        Ok(new)
    }

    /// Deletes a record and returns it as it was.
    pub async fn delete(
        &self,
        db: &dyn DatabaseAdapter,
        audit: &dyn AuditSink,
        pk: &Value,
        expected: Option<&Expected>,
    ) -> Result<Record, DataError> {
        let mut tx = db.begin(self.options).await?;
        let old = self.lock(tx.as_mut(), pk).await?;
        if let Some(changed) = self.changed_since(&old, expected) {
            return Err(self.refuse(tx, audit, &old, None, changed).await);
        }
        let sql = format!(
            "delete from {} where {} = {}",
            self.table_sql,
            self.pk.quoted,
            self.dialect.placeholder(1)
        );
        tx.execute(QueryRequest::new(sql, vec![pk.clone()])).await?;
        self.audit_and_commit(tx, audit, DataOperation::Delete, &old, Some(&old), None)
            .await?;
        Ok(old)
    }

    // --- helpers -------------------------------------------------------------------------

    fn select_list(&self) -> String {
        self.readable
            .iter()
            .map(|(_, c)| c.quoted.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Quoted columns and values for the writable items present in `values`.
    fn assignments(&self, values: &Record) -> Result<(Vec<String>, Vec<Value>), DataError> {
        let mut cols = Vec::new();
        let mut params = Vec::new();
        for (item, value) in values {
            let col = self
                .writable
                .get(item)
                .ok_or_else(|| DataError::NotAllowed(item.clone()))?;
            cols.push(col.quoted.clone());
            params.push(value.clone());
        }
        Ok((cols, params))
    }

    /// Reads and row-locks the current record (the "old" values for audit).
    async fn lock(
        &self,
        tx: &mut dyn DatabaseTransaction,
        pk: &Value,
    ) -> Result<Record, DataError> {
        let mut params = vec![pk.clone()];
        let sql = format!(
            "select {} from {} where {} = {}{} for update",
            self.select_list(),
            self.table_sql,
            self.pk.quoted,
            self.dialect.placeholder(1),
            self.rows.and(self.dialect, &mut params)?
        );
        self.single(tx.query(QueryRequest::new(sql, params)).await?)
    }

    /// Rolls back and refuses when the record as just written is outside the viewer's rows:
    /// nobody creates a record for, or moves one to, rows they cannot access. Reads the stored
    /// row, so columns the form does not have and values set by defaults or triggers count.
    async fn still_accessible(
        &self,
        mut tx: Box<dyn DatabaseTransaction>,
        record: &Record,
    ) -> Result<Box<dyn DatabaseTransaction>, DataError> {
        if self.rows.is_empty() {
            return Ok(tx);
        }
        let key = record.get(&self.pk.name).cloned().unwrap_or(Value::Null);
        match self.lock(tx.as_mut(), &key).await {
            Ok(_) => Ok(tx),
            Err(DataError::NotFound) => {
                tx.rollback().await?;
                Err(DataError::RowDenied)
            }
            Err(e) => Err(e),
        }
    }

    /// The readable items whose stored value differs from what the caller read, or `None`
    /// when nothing it read has changed.
    fn changed_since(&self, current: &Record, expected: Option<&Expected>) -> Option<Vec<String>> {
        let expected = expected?;
        let changed: Vec<String> = self
            .readable
            .iter()
            .filter_map(|(item, _)| {
                let read = expected.get(item)?;
                let now = current
                    .get(item)
                    .map_or(serde_json::Value::Null, Value::to_json);
                (now != *read).then(|| item.clone())
            })
            .collect();
        (!changed.is_empty()).then_some(changed)
    }

    /// Rolls back a refused update or delete and audits the attempt (FR-DATA-012). The audit
    /// is best effort: the change did not happen either way.
    async fn refuse(
        &self,
        tx: Box<dyn DatabaseTransaction>,
        audit: &dyn AuditSink,
        current: &Record,
        attempted: Option<&Record>,
        changed: Vec<String>,
    ) -> DataError {
        if let Err(e) = tx.rollback().await {
            tracing::warn!(error = %e, table = %self.table_name, "rollback after a conflict failed");
        }
        let change = DataChange {
            operation: DataOperation::Conflict,
            table: self.table_name.clone(),
            record_id: record_id(current.get(&self.pk.name)),
            old: Some(to_json(current)),
            new: attempted.map(to_json),
        };
        if let Err(e) = audit.record(&change).await {
            tracing::error!(error = %e, table = %change.table, "could not audit a refused change");
        }
        DataError::Conflict(changed)
    }

    fn single(&self, result: QueryResult) -> Result<Record, DataError> {
        let row = result.rows.into_iter().next().ok_or(DataError::NotFound)?;
        Ok(self
            .readable
            .iter()
            .map(|(item, _)| item.clone())
            .zip(row)
            .collect())
    }

    async fn audit_and_commit(
        &self,
        tx: Box<dyn DatabaseTransaction>,
        audit: &dyn AuditSink,
        operation: DataOperation,
        record: &Record,
        old: Option<&Record>,
        new: Option<&Record>,
    ) -> Result<(), DataError> {
        let mut change = DataChange {
            operation,
            table: self.table_name.clone(),
            record_id: record_id(record.get(&self.pk.name)),
            old: old.map(to_json),
            new: new.map(to_json),
        };
        // Audit first: if it fails, `tx` is dropped here and the change rolls back (ADR-0010).
        audit
            .record(&change)
            .await
            .map_err(DataError::AuditFailed)?;
        if let Err(e) = tx.commit().await {
            change.operation = DataOperation::CommitFailed;
            if let Err(audit_err) = audit.record(&change).await {
                tracing::error!(error = %audit_err, table = %change.table, "could not audit a failed commit");
            }
            return Err(e.into());
        }
        Ok(())
    }
}

fn is_writable(item: &Item) -> bool {
    item.source.is_some() && !item.read_only.unwrap_or(false) && item.kind != ItemType::DisplayOnly
}

fn to_json(record: &Record) -> serde_json::Value {
    serde_json::Value::Object(
        record
            .iter()
            .map(|(k, v)| (k.clone(), v.to_json()))
            .collect(),
    )
}

fn record_id(value: Option<&Value>) -> String {
    match value.map(Value::to_json) {
        Some(serde_json::Value::String(s)) => s,
        Some(other) => other.to_string(),
        None => String::new(),
    }
}
