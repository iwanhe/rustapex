//! Single-record CRUD for form regions (E05-006) and batch saves of editable grids (E06-010).

use std::collections::{BTreeMap, HashSet};

use rustapex_db::{
    DatabaseAdapter, DatabaseError, DatabaseTransaction, Dialect, QueryRequest, QueryResult,
    TableMetadata, TransactionOptions, Value,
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
    /// Of those, the rows write-only policies let them change (E07-015).
    writes: RowFilter,
    /// Editable grids (E06-010): the column that ties a row to its master record.
    parent: Option<Col>,
}

/// One update of an editable grid's batch: the row's key, the values that change and, for
/// optimistic locking, the row as the caller read it.
#[derive(Debug, Clone)]
pub struct GridUpdate {
    pub key: Value,
    pub values: Record,
    pub expected: Option<Expected>,
}

/// One delete of an editable grid's batch.
#[derive(Debug, Clone)]
pub struct GridDelete {
    pub key: Value,
    pub expected: Option<Expected>,
}

/// An editable grid's batch: deleted first, then updated, then inserted, in one transaction.
#[derive(Debug, Clone, Default)]
pub struct GridChanges {
    pub insert: Vec<Record>,
    pub update: Vec<GridUpdate>,
    pub delete: Vec<GridDelete>,
}

impl GridChanges {
    /// How many rows the batch touches.
    #[must_use]
    pub fn len(&self) -> usize {
        self.insert.len() + self.update.len() + self.delete.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The batch entry an error belongs to: its list and its index there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(tag = "change", content = "index", rename_all = "snake_case")]
pub enum GridRow {
    Insert(usize),
    Update(usize),
    Delete(usize),
}

/// Why a batch was not saved; nothing was written.
#[derive(Debug)]
pub struct GridError {
    /// The entry that failed, when one did.
    pub row: Option<GridRow>,
    pub error: DataError,
}

impl From<DataError> for GridError {
    fn from(error: DataError) -> Self {
        Self { row: None, error }
    }
}

impl From<DatabaseError> for GridError {
    fn from(error: DatabaseError) -> Self {
        Self {
            row: None,
            error: error.into(),
        }
    }
}

/// What a saved batch did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct GridSaved {
    pub inserted: usize,
    pub updated: usize,
    pub deleted: usize,
}

impl FormAccess {
    /// Plans CRUD for `region` (which must have a table `source`) over `table`,
    /// limited to the rows `rules` admit: others are not found. A change to a row the viewer
    /// may read but not change, or one that would put a record outside their rows, is refused
    /// and audited (E07-015).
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
            writes: RowFilter::writes_only(rules, table)?,
            parent: None,
        })
    }

    /// Editable grids (E06-010): scopes every read and change to the rows whose
    /// `parent_column` equals the master key given to [`list`](Self::list) and
    /// [`save_grid`](Self::save_grid); inserted rows get that key. The column must not be
    /// one the grid's items write.
    pub fn with_parent(
        mut self,
        table: &TableMetadata,
        parent_column: &str,
    ) -> Result<Self, DataError> {
        let meta = table
            .columns
            .iter()
            .find(|c| c.name == parent_column)
            .ok_or_else(|| {
                DataError::Unsupported(format!(
                    "column `{parent_column}` does not exist in `{}.{}`",
                    table.schema, table.name
                ))
            })?;
        if self.writable.values().any(|c| c.name == meta.name) || self.pk.name == meta.name {
            return Err(DataError::Unsupported(format!(
                "`{parent_column}` is the parent column and cannot be edited"
            )));
        }
        self.parent = Some(Col {
            name: meta.name.clone(),
            data_type: meta.data_type.clone(),
            quoted: self.dialect.quote_ident(&meta.name)?,
        });
        Ok(self)
    }

    /// Coerces a master key from text for the parent column.
    pub fn parent_key(&self, raw: &str) -> Result<Value, DataError> {
        let col = self
            .parent
            .as_ref()
            .ok_or_else(|| DataError::Unsupported("the grid has no parent column".to_owned()))?;
        crate::coerce_str(&col.name, &col.data_type, raw)
    }

    /// The grid's rows (of `parent` when the grid has a parent column), in primary key order,
    /// at most `limit`.
    pub async fn list(
        &self,
        db: &dyn DatabaseAdapter,
        parent: Option<&Value>,
        limit: usize,
    ) -> Result<Vec<Record>, DataError> {
        let mut params = Vec::new();
        let scope = self.parent_scope(parent, &mut params)?;
        let rows = self.rows.and(self.dialect, &mut params)?;
        let sql = format!(
            "select {} from {} where 1 = 1{scope}{rows} order by {}",
            self.select_list(),
            self.table_sql,
            self.pk.quoted,
        );
        let result = db
            .query(QueryRequest::new(sql, params).with_max_rows(limit))
            .await?;
        Ok(result
            .rows
            .into_iter()
            .map(|row| {
                self.readable
                    .iter()
                    .map(|(item, _)| item.clone())
                    .zip(row)
                    .collect()
            })
            .collect())
    }

    /// Saves an editable grid's batch in one transaction (E06-010): deletes, then updates,
    /// then inserts. Every row is locked and checked against what the caller read, and must
    /// stay inside the viewer's rows (and the master's, with a parent column). Each change
    /// is audited before the commit; the first failure rolls back the whole batch.
    pub async fn save_grid(
        &self,
        db: &dyn DatabaseAdapter,
        audit: &dyn AuditSink,
        parent: Option<&Value>,
        changes: &GridChanges,
    ) -> Result<GridSaved, GridError> {
        if self.parent.is_some() && parent.is_none() {
            return Err(DataError::Unsupported("the grid needs its master key".to_owned()).into());
        }
        let mut tx = db.begin(self.options).await?;
        let mut audited: Vec<DataChange> = Vec::with_capacity(changes.len());
        let at = |row: GridRow| {
            move |error: DataError| GridError {
                row: Some(row),
                error,
            }
        };

        for (i, d) in changes.delete.iter().enumerate() {
            let old = self
                .lock_scoped(tx.as_mut(), &d.key, parent)
                .await
                .map_err(at(GridRow::Delete(i)))?;
            if let Some(changed) = self.changed_since(&old, d.expected.as_ref()) {
                let error = self.refuse(tx, audit, &old, None, changed).await;
                return Err(at(GridRow::Delete(i))(error));
            }
            if !self
                .writable(tx.as_mut(), &d.key)
                .await
                .map_err(at(GridRow::Delete(i)))?
            {
                let error = self.deny(tx, audit, &old, Some(&old), None).await;
                return Err(at(GridRow::Delete(i))(error));
            }
            let sql = format!(
                "delete from {} where {} = {}",
                self.table_sql,
                self.pk.quoted,
                self.dialect.placeholder(1)
            );
            tx.execute(QueryRequest::new(sql, vec![d.key.clone()]))
                .await
                .map_err(|e| at(GridRow::Delete(i))(e.into()))?;
            audited.push(self.change(DataOperation::Delete, &old, Some(&old), None));
        }

        for (i, u) in changes.update.iter().enumerate() {
            let old = self
                .lock_scoped(tx.as_mut(), &u.key, parent)
                .await
                .map_err(at(GridRow::Update(i)))?;
            if let Some(changed) = self.changed_since(&old, u.expected.as_ref()) {
                let error = self.refuse(tx, audit, &old, Some(&u.values), changed).await;
                return Err(at(GridRow::Update(i))(error));
            }
            if !self
                .writable(tx.as_mut(), &u.key)
                .await
                .map_err(at(GridRow::Update(i)))?
            {
                let error = self
                    .deny(tx, audit, &old, Some(&old), Some(&u.values))
                    .await;
                return Err(at(GridRow::Update(i))(error));
            }
            let (cols, mut params) = self
                .assignments(&u.values)
                .map_err(at(GridRow::Update(i)))?;
            if cols.is_empty() {
                continue;
            }
            let sets: Vec<String> = cols
                .iter()
                .enumerate()
                .map(|(n, c)| format!("{c} = {}", self.dialect.placeholder(n + 1)))
                .collect();
            params.push(u.key.clone());
            let sql = format!(
                "update {} set {} where {} = {} returning {}",
                self.table_sql,
                sets.join(", "),
                self.pk.quoted,
                self.dialect.placeholder(params.len()),
                self.select_list()
            );
            let new = tx
                .query(QueryRequest::new(sql, params))
                .await
                .map_err(|e| at(GridRow::Update(i))(e.into()))
                .and_then(|r| self.single(r).map_err(at(GridRow::Update(i))))?;
            let inside = self
                .inside(tx.as_mut(), &u.key, parent)
                .await
                .map_err(at(GridRow::Update(i)))?;
            if !inside {
                let error = self.deny(tx, audit, &new, Some(&old), Some(&new)).await;
                return Err(at(GridRow::Update(i))(error));
            }
            audited.push(self.change(DataOperation::Update, &new, Some(&old), Some(&new)));
        }

        for (i, values) in changes.insert.iter().enumerate() {
            let (mut cols, mut params) =
                self.assignments(values).map_err(at(GridRow::Insert(i)))?;
            if let (Some(col), Some(key)) = (&self.parent, parent) {
                cols.push(col.quoted.clone());
                params.push(key.clone());
            }
            let sql = if cols.is_empty() {
                format!(
                    "insert into {} default values returning {}",
                    self.table_sql,
                    self.select_list()
                )
            } else {
                let placeholders: Vec<String> = (1..=params.len())
                    .map(|n| self.dialect.placeholder(n))
                    .collect();
                format!(
                    "insert into {} ({}) values ({}) returning {}",
                    self.table_sql,
                    cols.join(", "),
                    placeholders.join(", "),
                    self.select_list()
                )
            };
            let new = tx
                .query(QueryRequest::new(sql, params))
                .await
                .map_err(|e| at(GridRow::Insert(i))(e.into()))
                .and_then(|r| self.single(r).map_err(at(GridRow::Insert(i))))?;
            let key = new.get(&self.pk.name).cloned().unwrap_or(Value::Null);
            let inside = self
                .inside(tx.as_mut(), &key, parent)
                .await
                .map_err(at(GridRow::Insert(i)))?;
            if !inside {
                let error = self.deny(tx, audit, &new, None, Some(&new)).await;
                return Err(at(GridRow::Insert(i))(error));
            }
            audited.push(self.change(DataOperation::Create, &new, None, Some(&new)));
        }

        // Audit first: if any record fails, `tx` is dropped and the batch rolls back (ADR-0010).
        for change in &audited {
            audit.record(change).await.map_err(DataError::AuditFailed)?;
        }
        if let Err(e) = tx.commit().await {
            for change in &mut audited {
                change.operation = DataOperation::CommitFailed;
                if let Err(audit_err) = audit.record(change).await {
                    tracing::error!(error = %audit_err, table = %change.table, "could not audit a failed commit");
                }
            }
            return Err(DataError::from(e).into());
        }
        Ok(GridSaved {
            inserted: changes.insert.len(),
            updated: changes.update.len(),
            deleted: changes.delete.len(),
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
        let tx = self.still_accessible(tx, audit, &new, None).await?;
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
        if !self.writable(tx.as_mut(), pk).await? {
            return Err(self.deny(tx, audit, &old, Some(&old), Some(values)).await);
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
        let tx = self.still_accessible(tx, audit, &new, Some(&old)).await?;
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
        if !self.writable(tx.as_mut(), pk).await? {
            return Err(self.deny(tx, audit, &old, Some(&old), None).await);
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
        self.lock_scoped(tx, pk, None).await
    }

    /// [`lock`](Self::lock), limited to the master's rows when a parent key is given.
    async fn lock_scoped(
        &self,
        tx: &mut dyn DatabaseTransaction,
        pk: &Value,
        parent: Option<&Value>,
    ) -> Result<Record, DataError> {
        let mut params = vec![pk.clone()];
        let scope = self.parent_scope(parent, &mut params)?;
        let sql = format!(
            "select {} from {} where {} = {}{scope}{} for update",
            self.select_list(),
            self.table_sql,
            self.pk.quoted,
            self.dialect.placeholder(1),
            self.rows.and(self.dialect, &mut params)?
        );
        self.single(tx.query(QueryRequest::new(sql, params)).await?)
    }

    /// ` and <parent> = $n` for a grid with a parent column and a master key, else nothing.
    fn parent_scope(
        &self,
        parent: Option<&Value>,
        params: &mut Vec<Value>,
    ) -> Result<String, DataError> {
        match (&self.parent, parent) {
            (Some(col), Some(key)) => {
                params.push(key.clone());
                Ok(format!(
                    " and {} = {}",
                    col.quoted,
                    self.dialect.placeholder(params.len())
                ))
            }
            (Some(_), None) => Err(DataError::Unsupported(
                "the grid needs its master key".to_owned(),
            )),
            (None, _) => Ok(String::new()),
        }
    }

    fn change(
        &self,
        operation: DataOperation,
        record: &Record,
        old: Option<&Record>,
        new: Option<&Record>,
    ) -> DataChange {
        DataChange {
            operation,
            table: self.table_name.clone(),
            record_id: record_id(record.get(&self.pk.name)),
            old: old.map(to_json),
            new: new.map(to_json),
        }
    }

    /// Rolls back, audits and refuses when the record as just written is outside the rows
    /// the viewer may read or change: nobody creates a record for, or moves one to, rows they
    /// cannot access. Reads the stored row, so columns the form does not have and values set
    /// by defaults or triggers count.
    async fn still_accessible(
        &self,
        mut tx: Box<dyn DatabaseTransaction>,
        audit: &dyn AuditSink,
        record: &Record,
        old: Option<&Record>,
    ) -> Result<Box<dyn DatabaseTransaction>, DataError> {
        let key = record.get(&self.pk.name).cloned().unwrap_or(Value::Null);
        if self.inside(tx.as_mut(), &key, None).await? {
            Ok(tx)
        } else {
            Err(self.deny(tx, audit, record, old, Some(record)).await)
        }
    }

    /// Whether the stored row `key` (of the master, with a parent key) is one the viewer may
    /// read and change. No rules: yes, without a query.
    async fn inside(
        &self,
        tx: &mut dyn DatabaseTransaction,
        key: &Value,
        parent: Option<&Value>,
    ) -> Result<bool, DataError> {
        if self.rows.is_empty() && self.writes.is_empty() && parent.is_none() {
            return Ok(true);
        }
        match self.lock_scoped(tx, key, parent).await {
            Ok(_) => self.writable(tx, key).await,
            Err(DataError::NotFound) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Whether write-only policies let the viewer change the row `key`, which they can read.
    async fn writable(
        &self,
        tx: &mut dyn DatabaseTransaction,
        key: &Value,
    ) -> Result<bool, DataError> {
        if self.writes.is_empty() {
            return Ok(true);
        }
        let mut params = vec![key.clone()];
        let sql = format!(
            "select 1 from {} where {} = {}{}",
            self.table_sql,
            self.pk.quoted,
            self.dialect.placeholder(1),
            self.writes.and(self.dialect, &mut params)?
        );
        let found = tx
            .query(QueryRequest::new(sql, params).with_max_rows(1))
            .await?;
        Ok(!found.rows.is_empty())
    }

    /// Rolls back a write outside the viewer's rows and audits the attempt (E07-015): `record`
    /// names it, `old` is the row as the viewer could read it, `attempted` what they tried to
    /// write. The audit is best effort: the change did not happen either way.
    async fn deny(
        &self,
        tx: Box<dyn DatabaseTransaction>,
        audit: &dyn AuditSink,
        record: &Record,
        old: Option<&Record>,
        attempted: Option<&Record>,
    ) -> DataError {
        if let Err(e) = tx.rollback().await {
            tracing::warn!(error = %e, table = %self.table_name, "rollback after a denied write failed");
        }
        let change = self.change(DataOperation::RowDenied, record, old, attempted);
        if let Err(e) = audit.record(&change).await {
            tracing::error!(error = %e, table = %change.table, "could not audit a denied write");
        }
        DataError::RowDenied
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
