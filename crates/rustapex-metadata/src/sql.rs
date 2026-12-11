//! Validation of SQL query sources (schema 1.1, ADR-0008, ADR-0015).
//!
//! A SQL source is parsed with the grammar of its declared dialect and accepted only when it is
//! **one read-only SELECT**:
//!
//! - exactly one statement, and that statement is a query;
//! - no data-modifying statements anywhere (e.g. `WITH d AS (DELETE …) SELECT …`);
//! - no `SELECT … INTO` (creates a table in PostgreSQL) and no row locks (`FOR UPDATE`);
//! - no positional placeholders (`$1`); values only through `:NAME` bind variables;
//! - no system catalogues (`pg_*`, `information_schema`) and no functions with side effects
//!   or access beyond the query (`pg_*`, `lo_*`, `dblink*`, `set_config`, `nextval`, …).
//!
//! The statement is metadata written by the application developer — never user input — and is
//! the allowlist: only statements stored in a published version can run. The checks here are
//! the first line of defence; the runtime adds a read-only transaction and the datasource
//! user's own privileges.

use std::ops::ControlFlow;

use sqlparser::ast::{
    Expr, ObjectName, Query, Select, SetExpr, Statement, TableFactor, Value, ValueWithSpan, Visit,
    Visitor,
};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

use crate::model::SqlDialect;

/// Most nested parentheses / subqueries a statement may use.
const RECURSION_LIMIT: usize = 50;

/// Functions that are never allowed, by exact (lowercase) name.
const DENIED_FUNCTIONS: &[&str] = &[
    "set_config",
    "current_setting",
    "nextval",
    "setval",
    "currval",
    "lastval",
    "query_to_xml",
    "query_to_xmlschema",
    "query_to_xml_and_xmlschema",
    "cursor_to_xml",
    "cursor_to_xmlschema",
    "txid_current",
    "lock_timeout",
];

/// Function / relation name prefixes that are never allowed.
const DENIED_PREFIXES: &[&str] = &["pg_", "lo_", "dblink"];

/// A statement that passed validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSql {
    /// Normalised statement text (comments removed, keywords uppercase).
    pub normalized: String,
    /// Distinct bind variable names, uppercase, without the colon, in order of appearance.
    pub binds: Vec<String>,
}

/// Parses and validates a SQL source statement.
pub fn check(dialect: SqlDialect, statement: &str) -> Result<CheckedSql, String> {
    let statements = match dialect {
        SqlDialect::Postgres => Parser::new(&PostgreSqlDialect {})
            .with_recursion_limit(RECURSION_LIMIT)
            .try_with_sql(statement)
            .and_then(|mut p| p.parse_statements()),
    }
    .map_err(|e| format!("SQL does not parse: {e}"))?;

    let query = match statements.as_slice() {
        [] => return Err("SQL source is empty".to_owned()),
        [Statement::Query(q)] => q,
        [_] => return Err("only a SELECT query is allowed (no DDL or DML)".to_owned()),
        _ => {
            return Err(format!(
                "exactly one statement is allowed, found {}",
                statements.len()
            ));
        }
    };

    let mut checker = Checker::default();
    if let ControlFlow::Break(reason) = query.visit(&mut checker) {
        return Err(reason);
    }
    Ok(CheckedSql {
        normalized: query.to_string(),
        binds: checker.binds,
    })
}

#[derive(Default)]
struct Checker {
    binds: Vec<String>,
}

fn denied_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    DENIED_FUNCTIONS.contains(&name.as_str())
        || DENIED_PREFIXES.iter().any(|p| name.starts_with(p))
        || name == "information_schema"
}

fn denied_object(name: &ObjectName) -> Option<String> {
    name.0
        .iter()
        .filter_map(|part| part.as_ident())
        .find(|ident| denied_name(&ident.value))
        .map(|ident| ident.value.clone())
}

impl Visitor for Checker {
    type Break = String;

    fn pre_visit_statement(&mut self, _statement: &Statement) -> ControlFlow<String> {
        // Only nested statements reach this (the top-level query is visited as a `Query`):
        // data-modifying CTEs and similar.
        ControlFlow::Break("data-modifying statements are not allowed in a query".to_owned())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<String> {
        if !query.locks.is_empty() {
            return ControlFlow::Break("row locks (FOR UPDATE / FOR SHARE) are not allowed".into());
        }
        if matches!(
            query.body.as_ref(),
            SetExpr::Insert(_) | SetExpr::Update(_) | SetExpr::Delete(_) | SetExpr::Merge(_)
        ) {
            return ControlFlow::Break(
                "data-modifying statements are not allowed in a query".into(),
            );
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<String> {
        if select.into.is_some() {
            return ControlFlow::Break("SELECT … INTO is not allowed".into());
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_relation(&mut self, relation: &ObjectName) -> ControlFlow<String> {
        match denied_object(relation) {
            Some(name) => ControlFlow::Break(format!(
                "`{name}` is not allowed: system catalogues and server functions cannot be queried"
            )),
            None => ControlFlow::Continue(()),
        }
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<String> {
        if let TableFactor::Function { name, .. } = factor
            && let Some(name) = denied_object(name)
        {
            return ControlFlow::Break(format!("function `{name}` is not allowed"));
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<String> {
        if let Expr::Function(f) = expr
            && let Some(name) = denied_object(&f.name)
        {
            return ControlFlow::Break(format!("function `{name}` is not allowed"));
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_value(&mut self, value: &ValueWithSpan) -> ControlFlow<String> {
        if let Value::Placeholder(p) = &value.value {
            let Some(name) = p.strip_prefix(':').filter(|n| {
                n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            }) else {
                return ControlFlow::Break(format!(
                    "placeholder `{p}` is not allowed; use :NAME bind variables such as :P10_DEPARTMENT"
                ));
            };
            let name = name.to_ascii_uppercase();
            if !self.binds.contains(&name) {
                self.binds.push(name);
            }
        }
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(sql: &str) -> CheckedSql {
        check(SqlDialect::Postgres, sql).unwrap_or_else(|e| panic!("{sql}: {e}"))
    }

    fn err(sql: &str) -> String {
        check(SqlDialect::Postgres, sql).expect_err(sql)
    }

    #[test]
    fn select_with_binds_is_accepted() {
        let c = ok(
            "select id, amount from purchase_requests where dept = :P10_DEPARTMENT \
                    and amount > :p10_min_amount or dept = :P10_DEPARTMENT",
        );
        assert_eq!(c.binds, ["P10_DEPARTMENT", "P10_MIN_AMOUNT"]);
        ok(
            "select d.name, count(*) from departments d join purchase_requests r on r.dept = d.id \
            group by d.name having count(*) > 1 order by 2 desc",
        );
        ok(
            "with recent as (select * from purchase_requests where created_at > now() - interval '7 days') \
            select * from recent union all select * from purchase_requests where id = :P1_ID",
        );
        ok("select amount::numeric(12,2), 'it''s ; drop table x' as s, $$; delete$$ as d from t");
        ok("select * from t -- trailing comment ; drop table t");
        ok("select coalesce(max(amount), 0) from t where status in ('NEW', 'OPEN');");
    }

    #[test]
    fn statements_other_than_one_select_are_rejected() {
        assert!(err("select 1; drop table t").contains("exactly one statement"));
        assert!(err("select 1; select 2").contains("exactly one statement"));
        for sql in [
            "drop table t",
            "delete from t",
            "update t set a = 1",
            "insert into t values (1)",
            "create table x (a int)",
            "truncate t",
            "grant all on t to public",
            "set role postgres",
            "copy t to '/tmp/x'",
            "call p()",
        ] {
            assert!(err(sql).contains("only a SELECT"), "{sql}");
        }
        assert!(err("").contains("empty"));
        assert!(err("   -- nothing").contains("empty"));
        assert!(err("select from where").contains("does not parse"));
    }

    #[test]
    fn hidden_writes_and_locks_are_rejected() {
        assert!(
            err("with d as (delete from t returning *) select * from d").contains("data-modifying")
        );
        assert!(
            err("with u as (update t set a = 1 returning *) select * from u")
                .contains("data-modifying")
        );
        assert!(
            err("with i as (insert into t values (1) returning *) select * from i")
                .contains("data-modifying")
        );
        assert!(err("select * into copy_of_t from t").contains("INTO"));
        assert!(err("select * from t for update").contains("row locks"));
        assert!(err("select * from (select * from t for share) s").contains("row locks"));
    }

    #[test]
    fn positional_placeholders_are_rejected() {
        assert!(err("select * from t where id = $1").contains("bind variables"));
    }

    #[test]
    fn system_catalogues_and_dangerous_functions_are_rejected() {
        for sql in [
            "select pg_sleep(10)",
            "select * from pg_catalog.pg_authid",
            "select * from pg_shadow",
            "select * from information_schema.tables",
            "select * from pg_read_file('/etc/passwd')",
            "select pg_terminate_backend(1)",
            "select set_config('role', 'postgres', false)",
            "select nextval('seq')",
            "select query_to_xml('delete from t', true, true, '')",
            "select lo_import('/etc/passwd')",
            "select * from dblink('host=x', 'select 1') as t(a int)",
            "select (select pg_sleep(1)) from t",
            "select * from t where exists (select 1 from pg_user)",
        ] {
            assert!(err(sql).contains("not allowed"), "{sql}");
        }
    }

    #[test]
    fn deep_nesting_is_rejected_without_overflowing() {
        let sql = format!("select {}1{}", "(".repeat(500), ")".repeat(500));
        assert!(err(&sql).contains("does not parse"));
    }
}
