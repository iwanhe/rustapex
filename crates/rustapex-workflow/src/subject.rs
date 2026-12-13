//! The subject row of a workflow in its application datasource.
//!
//! Built from the workflow's `subject` and the table's catalogue entry, like `FormAccess`
//! (E05-006): every name in generated SQL is a catalogued column quoted with
//! `Dialect::quote_ident`, and every value is a bound parameter (ADR-0008).

use rustapex_data::{coerce_str, supported_type};
use rustapex_db::{DatabaseAdapter, Dialect, QueryRequest, TableMetadata, Value};
use rustapex_metadata::model::WorkflowSubject;
use serde_json::Map;

use crate::WorkflowError;

#[derive(Debug, Clone)]
struct Col {
    name: String,
    data_type: String,
    quoted: String,
}

/// Reads a subject row and writes its status column.
#[derive(Debug, Clone)]
pub struct SubjectAccess {
    dialect: Dialect,
    table_sql: String,
    pk: Col,
    status: Option<Col>,
    /// Columns read into the payload: every column of a type the runtime understands.
    readable: Vec<Col>,
}

impl SubjectAccess {
    /// Plans access to `subject` over `table` (its catalogue entry).
    pub fn new(
        dialect: Dialect,
        subject: &WorkflowSubject,
        table: &TableMetadata,
    ) -> Result<Self, WorkflowError> {
        let col = |name: &str| -> Result<Col, WorkflowError> {
            let meta = table
                .columns
                .iter()
                .find(|c| c.name == name)
                .ok_or_else(|| {
                    WorkflowError::NotFound(format!(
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
        let pk = col(&subject.primary_key)?;
        let status = subject.status_column.as_deref().map(col).transpose()?;
        let readable = table
            .columns
            .iter()
            .filter(|c| supported_type(&c.data_type))
            .map(|c| col(&c.name))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            dialect,
            table_sql: dialect.quote_qualified(Some(&table.schema), &table.name)?,
            pk,
            status,
            readable,
        })
    }

    fn key(&self, key: &str) -> Result<Value, WorkflowError> {
        coerce_str(&self.pk.name, &self.pk.data_type, key)
            .map_err(|e| WorkflowError::Invalid(format!("record key: {e}")))
    }

    /// The row as column → JSON value (the instance payload).
    pub async fn read(
        &self,
        db: &dyn DatabaseAdapter,
        key: &str,
    ) -> Result<Map<String, serde_json::Value>, WorkflowError> {
        let list: Vec<&str> = self.readable.iter().map(|c| c.quoted.as_str()).collect();
        let sql = format!(
            "select {} from {} where {} = {}",
            list.join(", "),
            self.table_sql,
            self.pk.quoted,
            self.dialect.placeholder(1)
        );
        let result = db
            .query(QueryRequest::new(sql, vec![self.key(key)?]).with_max_rows(1))
            .await?;
        let row = result
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| WorkflowError::NotFound(format!("record `{key}` does not exist")))?;
        Ok(self
            .readable
            .iter()
            .zip(row)
            .map(|(c, v)| (c.name.clone(), v.to_json()))
            .collect())
    }

    /// Writes `status` to the status column, if the workflow has one.
    pub async fn set_status(
        &self,
        db: &dyn DatabaseAdapter,
        key: &str,
        status: Option<&str>,
    ) -> Result<(), WorkflowError> {
        let (Some(col), Some(status)) = (&self.status, status) else {
            return Ok(());
        };
        let sql = format!(
            "update {} set {} = {} where {} = {}",
            self.table_sql,
            col.quoted,
            self.dialect.placeholder(1),
            self.pk.quoted,
            self.dialect.placeholder(2)
        );
        let done = db
            .execute(QueryRequest::new(
                sql,
                vec![Value::Text(status.to_owned()), self.key(key)?],
            ))
            .await?;
        if done.rows_affected == 0 {
            return Err(WorkflowError::NotFound(format!(
                "record `{key}` does not exist any more"
            )));
        }
        Ok(())
    }
}
