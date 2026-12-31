//! Paged, sorted, filtered and searched rows for report regions (E05-007, E06-009).

use std::collections::BTreeMap;

use rustapex_db::{DatabaseAdapter, DescribedColumn, Dialect, QueryRequest, TableMetadata, Value};
use rustapex_metadata::model::{OrderBy, QuerySource, SortDirection, TableSource};
use serde::{Deserialize, Serialize};

use crate::rows::{RowFilter, RowRule};
use crate::{DEFAULT_PAGE_SIZE, DataError, MAX_PAGE_SIZE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    /// Exact match (typed).
    Eq,
    /// Case-insensitive substring match on the column's text form.
    Contains,
    /// Greater than or equal (typed).
    Gte,
    /// Less than or equal (typed).
    Lte,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Filter {
    pub column: String,
    pub op: FilterOp,
    /// Raw user input; coerced with the column's catalogue type and always bound.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SortSpec {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct ReportRequest {
    /// 1-based page number; 0 is treated as 1.
    #[serde(default)]
    pub page: u32,
    /// Rows per page; defaults to the region's `page_size`, capped at [`MAX_PAGE_SIZE`].
    pub page_size: Option<u32>,
    #[serde(default)]
    pub sort: Vec<SortSpec>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// Also count all matching rows (an extra query; off by default for large tables).
    #[serde(default)]
    pub include_total: bool,
    /// Simple search: rows where any returned column contains this text (case-insensitive).
    #[serde(default)]
    pub search: Option<String>,
    /// Also return each row's primary key (for row links to a form page).
    #[serde(default)]
    pub include_keys: bool,
    /// Columns to return (interactive reports, E06-013), a subset of the source's columns;
    /// empty returns them all. They are returned in the source's order, and the search looks
    /// only at them. Sorting and filtering may still use any of the source's columns.
    #[serde(default)]
    pub columns: Vec<String>,
}

/// Longest search text a report accepts (characters).
pub const MAX_SEARCH_LEN: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportPage {
    /// Returned columns, in the source's order.
    pub columns: Vec<String>,
    /// Every column the report can return, sort and filter by, in the source's order.
    pub available: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub page: u32,
    pub page_size: u32,
    pub has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
    /// Primary key of each row as text, when requested and the source has a single-column key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<Option<String>>>,
}

#[derive(Debug, Clone)]
struct Col {
    data_type: String,
    quoted: String,
}

/// Report plan for one table or query source. Only the source's columns can be returned,
/// sorted or filtered; everything else is rejected.
#[derive(Debug, Clone)]
pub struct ReportAccess {
    dialect: Dialect,
    /// `"schema"."table"`, or `(<query>) as q` for a query source.
    from_sql: String,
    /// Parameters of a query source ($1..$n), bound before any search or filter value.
    query_params: usize,
    /// Returned columns in order.
    columns: Vec<String>,
    /// Allowlist: column → type/quoted name.
    allowed: BTreeMap<String, Col>,
    default_sort: Vec<SortSpec>,
    /// Primary key columns, appended to every ORDER BY so pages are stable.
    tiebreak: Vec<String>,
    /// Quoted single-column primary key, returned as the row key for row links.
    key_column: Option<String>,
    page_size: u32,
    /// Rows the viewer may access (E07-012). A query source is limited when it is rendered.
    rows: RowFilter,
}

impl ReportAccess {
    /// Report plan for a table source, limited to the rows `rules` admit.
    pub fn new(
        dialect: Dialect,
        source: &TableSource,
        table: &TableMetadata,
        rules: &[RowRule],
    ) -> Result<Self, DataError> {
        let columns: Vec<String> = if source.columns.is_empty() {
            table.columns.iter().map(|c| c.name.clone()).collect()
        } else {
            source.columns.clone()
        };
        let mut allowed = BTreeMap::new();
        for name in &columns {
            let meta = table
                .columns
                .iter()
                .find(|c| &c.name == name)
                .ok_or_else(|| {
                    DataError::Unsupported(format!(
                        "column `{name}` does not exist in `{}.{}`",
                        table.schema, table.name
                    ))
                })?;
            allowed.insert(
                name.clone(),
                Col {
                    data_type: meta.data_type.clone(),
                    quoted: dialect.quote_ident(name)?,
                },
            );
        }
        let mut tiebreak: Vec<String> = match &source.primary_key {
            Some(pk) => vec![pk.clone()],
            None => table
                .columns
                .iter()
                .filter(|c| c.primary_key)
                .map(|c| c.name.clone())
                .collect(),
        };
        for pk in &tiebreak {
            if !table.columns.iter().any(|c| &c.name == pk) {
                return Err(DataError::Unsupported(format!(
                    "primary key `{pk}` does not exist"
                )));
            }
        }
        let key_column = match tiebreak.as_slice() {
            [one] => Some(dialect.quote_ident(one)?),
            _ => None,
        };
        if tiebreak.is_empty() {
            // Views without a key: order by every returned column for a deterministic page order.
            tiebreak = columns
                .iter()
                .filter(|c| allowed.get(*c).is_some_and(|col| orderable(&col.data_type)))
                .cloned()
                .collect();
        }
        Ok(Self {
            dialect,
            from_sql: dialect.quote_qualified(Some(&table.schema), &table.name)?,
            rows: RowFilter::new(rules, table)?,
            query_params: 0,
            default_sort: default_sort(&source.order_by),
            columns,
            allowed,
            tiebreak,
            key_column,
            page_size: source
                .page_size
                .unwrap_or(DEFAULT_PAGE_SIZE)
                .clamp(1, MAX_PAGE_SIZE),
        })
    }

    /// Report plan for a query source (#123). `rendered_sql` is the source rendered for this
    /// dialect ([`crate::render_query`]) and `columns` its output columns as the database
    /// describes them: they are what can be returned, sorted, filtered and searched. Rows are
    /// ordered by the primary key, or by every column that can be ordered, after any sort.
    pub fn for_query(
        dialect: Dialect,
        source: &QuerySource,
        rendered_sql: &str,
        param_count: usize,
        columns: &[DescribedColumn],
    ) -> Result<Self, DataError> {
        let mut allowed = BTreeMap::new();
        for c in columns {
            let plain = c
                .name
                .starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '_')
                && c.name
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_');
            if !plain {
                return Err(DataError::Unsupported(format!(
                    "query column `{}` needs a plain name (lowercase letters, digits and `_`); give it an alias",
                    c.name
                )));
            }
            let col = Col {
                data_type: c.data_type.clone(),
                quoted: dialect.quote_ident(&c.name).map_err(|_| {
                    DataError::Unsupported(format!(
                        "query column `{}` needs a plain name (lowercase letters, digits and `_`); give it an alias",
                        c.name
                    ))
                })?,
            };
            if allowed.insert(c.name.clone(), col).is_some() {
                return Err(DataError::Unsupported(format!(
                    "the query returns two columns named `{}`; give them different aliases",
                    c.name
                )));
            }
        }
        let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
        let (tiebreak, key_column) = match &source.primary_key {
            Some(pk) => {
                let col = allowed.get(pk).ok_or_else(|| {
                    DataError::Unsupported(format!(
                        "primary key `{pk}` is not selected by the query"
                    ))
                })?;
                (vec![pk.clone()], Some(col.quoted.clone()))
            }
            None => (
                columns
                    .iter()
                    .filter(|c| orderable(&c.data_type))
                    .map(|c| c.name.clone())
                    .collect(),
                None,
            ),
        };
        for o in &source.order_by {
            if !allowed.contains_key(&o.column) {
                return Err(DataError::Unsupported(format!(
                    "column `{}` is not selected by the query",
                    o.column
                )));
            }
        }
        Ok(Self {
            dialect,
            from_sql: format!("({rendered_sql}) q"),
            rows: RowFilter::default(),
            query_params: param_count,
            default_sort: default_sort(&source.order_by),
            columns: names,
            allowed,
            tiebreak,
            key_column,
            page_size: source
                .page_size
                .unwrap_or(DEFAULT_PAGE_SIZE)
                .clamp(1, MAX_PAGE_SIZE),
        })
    }

    /// Rows of a table source.
    pub async fn fetch(
        &self,
        db: &dyn DatabaseAdapter,
        req: &ReportRequest,
    ) -> Result<ReportPage, DataError> {
        self.fetch_with(db, req, Vec::new()).await
    }

    /// Rows of a query source, with the values of its parameters ([`crate::bind_values`]).
    pub async fn fetch_with(
        &self,
        db: &dyn DatabaseAdapter,
        req: &ReportRequest,
        query_params: Vec<Value>,
    ) -> Result<ReportPage, DataError> {
        if query_params.len() != self.query_params {
            return Err(DataError::Unsupported(format!(
                "the query needs {} parameters, {} were given",
                self.query_params,
                query_params.len()
            )));
        }
        let page = req.page.max(1);
        let page_size = req
            .page_size
            .unwrap_or(self.page_size)
            .clamp(1, MAX_PAGE_SIZE);

        let shown = self.shown(&req.columns)?;
        let mut params = query_params;
        let where_sql =
            self.where_clause(&shown, &req.filters, req.search.as_deref(), &mut params)?;
        let order_sql = self.order_clause(&req.sort)?;
        let key_column = self.key_column.as_deref().filter(|_| req.include_keys);
        let select = shown
            .iter()
            .map(|c| self.allowed[c].quoted.as_str())
            .chain(key_column)
            .collect::<Vec<_>>()
            .join(", ");

        let offset = u64::from(page - 1) * u64::from(page_size);
        let offset = Value::Int(
            i64::try_from(offset).map_err(|_| DataError::NotAllowed("page".to_owned()))?,
        );
        let fetch = Value::Int(i64::from(page_size) + 1);
        let mut page_params = params.clone();
        let paging = match self.dialect {
            Dialect::Postgres => {
                page_params.extend([fetch, offset]);
                let n = page_params.len();
                format!(
                    "limit {} offset {}",
                    self.dialect.placeholder(n - 1),
                    self.dialect.placeholder(n)
                )
            }
            // Oracle 12c and later; placeholders in the order they appear.
            Dialect::Oracle => {
                page_params.extend([offset, fetch]);
                let n = page_params.len();
                format!(
                    "offset {} rows fetch next {} rows only",
                    self.dialect.placeholder(n - 1),
                    self.dialect.placeholder(n)
                )
            }
        };
        let sql = format!(
            "select {select} from {}{where_sql} order by {order_sql} {paging}",
            self.from_sql,
        );
        let result = db.query(QueryRequest::new(sql, page_params)).await?;
        let mut rows = result.rows;
        let has_more = rows.len() > page_size as usize;
        rows.truncate(page_size as usize);
        let keys = key_column.map(|_| {
            rows.iter_mut()
                .map(|row| match row.pop().map(|v| v.to_json()) {
                    None | Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(s)) => Some(s),
                    Some(other) => Some(other.to_string()),
                })
                .collect()
        });

        let total = if req.include_total {
            let sql = format!("select count(*) from {}{where_sql}", self.from_sql);
            match db
                .query(QueryRequest::new(sql, params))
                .await?
                .rows
                .first()
                .and_then(|r| r.first())
            {
                Some(Value::Int(n)) => Some(*n),
                // Oracle's `count(*)` is an unconstrained NUMBER.
                Some(Value::Decimal(d)) => i64::try_from(*d).ok(),
                _ => None,
            }
        } else {
            None
        };

        Ok(ReportPage {
            columns: shown,
            available: self.columns.clone(),
            rows,
            page,
            page_size,
            has_more,
            total,
            keys,
        })
    }

    /// The columns a request returns: the requested subset in the source's order, or all.
    fn shown(&self, requested: &[String]) -> Result<Vec<String>, DataError> {
        if requested.is_empty() {
            return Ok(self.columns.clone());
        }
        let mut seen = std::collections::BTreeSet::new();
        for name in requested {
            self.col(name)?;
            if !seen.insert(name.as_str()) {
                return Err(DataError::InvalidValue {
                    column: "columns".to_owned(),
                    message: format!("column `{name}` is listed twice"),
                });
            }
        }
        Ok(self
            .columns
            .iter()
            .filter(|c| seen.contains(c.as_str()))
            .cloned()
            .collect())
    }

    fn col(&self, name: &str) -> Result<&Col, DataError> {
        self.allowed
            .get(name)
            .ok_or_else(|| DataError::NotAllowed(name.to_owned()))
    }

    fn where_clause(
        &self,
        shown: &[String],
        filters: &[Filter],
        search: Option<&str>,
        params: &mut Vec<Value>,
    ) -> Result<String, DataError> {
        let mut parts = self.rows.parts(self.dialect, params)?;
        if let Some(search) = search.map(str::trim).filter(|s| !s.is_empty()) {
            if search.chars().count() > MAX_SEARCH_LEN {
                return Err(DataError::InvalidValue {
                    column: "search".to_owned(),
                    message: format!("search text is longer than {MAX_SEARCH_LEN} characters"),
                });
            }
            let pattern = Value::Text(format!("%{}%", escape_like(search)));
            params.push(pattern.clone());
            let shared = self.dialect.placeholder(params.len());
            let mut any = Vec::new();
            for (i, c) in shown.iter().enumerate() {
                // Oracle needs a value per placeholder occurrence.
                let p = if i == 0 || self.dialect.reuses_placeholders() {
                    shared.clone()
                } else {
                    params.push(pattern.clone());
                    self.dialect.placeholder(params.len())
                };
                any.push(self.dialect.like_text(&self.allowed[c].quoted, &p));
            }
            parts.push(format!("({})", any.join(" or ")));
        }
        for f in filters {
            let col = self.col(&f.column)?;
            match f.op {
                FilterOp::Contains => {
                    params.push(Value::Text(format!("%{}%", escape_like(&f.value))));
                    parts.push(
                        self.dialect
                            .like_text(&col.quoted, &self.dialect.placeholder(params.len())),
                    );
                }
                op => {
                    params.push(crate::coerce_str(&f.column, &col.data_type, &f.value)?);
                    let sym = match op {
                        FilterOp::Eq => "=",
                        FilterOp::Gte => ">=",
                        _ => "<=",
                    };
                    parts.push(format!(
                        "{} {sym} {}",
                        col.quoted,
                        self.dialect.placeholder(params.len())
                    ));
                }
            }
        }
        Ok(if parts.is_empty() {
            String::new()
        } else {
            format!(" where {}", parts.join(" and "))
        })
    }

    fn order_clause(&self, sort: &[SortSpec]) -> Result<String, DataError> {
        let requested = if sort.is_empty() {
            &self.default_sort
        } else {
            sort
        };
        let mut used = Vec::new();
        let mut parts = Vec::new();
        for s in requested {
            let col = self.col(&s.column)?;
            used.push(s.column.clone());
            parts.push(format!(
                "{} {}",
                col.quoted,
                if s.descending { "desc" } else { "asc" }
            ));
        }
        for t in &self.tiebreak {
            if !used.contains(t) {
                parts.push(format!("{} asc", self.dialect.quote_ident(t)?));
            }
        }
        Ok(parts.join(", "))
    }
}

/// Whether rows can be ordered by a column of this type: not JSON, and not an Oracle LOB or
/// `LONG`, which Oracle cannot sort (ORA-00932).
fn orderable(data_type: &str) -> bool {
    !matches!(
        data_type,
        "json" | "jsonb" | "JSON" | "CLOB" | "NCLOB" | "BLOB" | "BFILE" | "LONG" | "LONG RAW"
    )
}

fn default_sort(order_by: &[OrderBy]) -> Vec<SortSpec> {
    order_by
        .iter()
        .map(|o| SortSpec {
            column: o.column.clone(),
            descending: o.direction == Some(SortDirection::Desc),
        })
        .collect()
}

/// Escapes `\`, `%` and `_` so user input is matched literally by LIKE/ILIKE.
pub(crate) fn escape_like(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(escape_like(r"50%_off\"), r"50\%\_off\\");
    }
}
