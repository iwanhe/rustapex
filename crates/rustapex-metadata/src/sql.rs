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
//!   or access beyond the query (`pg_*`, `lo_*`, `dblink*`, `set_config`, `nextval`, …), among
//!   them functions that run SQL or read tables named in a string (`query_to_xml`,
//!   `table_to_xml`, `ts_stat`, `crosstab`, …);
//! - no `TABLE name` command (write `SELECT * FROM name`).
//!
//! [`restrict`] rewrites a checked statement for row policies (E07-012, ADR-0029).
//!
//! The statement is metadata written by the application developer — never user input — and is
//! the allowlist: only statements stored in a published version can run. The checks here are
//! the first line of defence; the runtime adds a read-only transaction and the datasource
//! user's own privileges.

use std::ops::ControlFlow;

use sqlparser::ast::{
    Expr, Ident, ObjectName, Query, Select, SetExpr, Statement, TableAlias, TableFactor, Value,
    ValueWithSpan, Visit, VisitMut, Visitor, VisitorMut,
};
use sqlparser::dialect::{OracleDialect, PostgreSqlDialect};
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
    "ts_stat",
    "ts_rewrite",
    "connectby",
    "xpath_table",
    "txid_current",
    "lock_timeout",
];

/// Function / relation name prefixes that are never allowed.
const DENIED_PREFIXES: &[&str] = &[
    "pg_",
    "lo_",
    "dblink",
    "crosstab",
    "table_to_xml",
    "schema_to_xml",
    "database_to_xml",
];

/// Oracle: packages and functions that reach beyond the query (network, files, locks, other
/// sessions, dynamic SQL), by prefix.
const ORACLE_DENIED_PREFIXES: &[&str] = &[
    "dbms_",
    "utl_",
    "owa_",
    "ctx_",
    "apex_web_service",
    "apex_util",
    "apex_mail",
    "httpuritype",
    "dburitype",
    "xdburitype",
    // Dictionary and dynamic performance views.
    "v$",
    "gv$",
    "x$",
    "dba_",
    "cdb_",
    "all_",
];

/// Oracle: schemas and names that are never allowed, by exact (lowercase) name.
const ORACLE_DENIED_NAMES: &[&str] = &[
    "sys",
    "system",
    "xdb",
    "ctxsys",
    "mdsys",
    "lbacsys",
    "dvsys",
    "ordsys",
    "outln",
    "dictionary",
    "dict",
    "htp",
    "htf",
];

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
    let query = parse_checked(dialect, statement)?;
    Ok(CheckedSql {
        normalized: query.0.to_string(),
        binds: query.1,
    })
}

/// Rows of one table a statement may read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restriction {
    /// `None`: every table of this name.
    pub schema: Option<String>,
    pub table: String,
    /// SQL conditions over [`ROW_SOURCE`]`.<column>`; all must hold.
    pub predicates: Vec<String>,
}

/// Alias of the protected table inside a rewritten reference.
pub const ROW_SOURCE: &str = "row_source";

/// Checks `statement` and replaces every reference to a restricted table, at any depth, by
/// `(select * from <table> as row_source where <predicates>) as <alias or table>`. A reference
/// without a schema is restricted whatever schema the restriction names, so the rewrite never
/// lets a row through because a name was written differently. Common table expressions may not
/// take a restricted table's name, which would make references ambiguous.
pub fn restrict(
    dialect: SqlDialect,
    statement: &str,
    restrictions: &[Restriction],
) -> Result<CheckedSql, String> {
    let (mut query, binds) = parse_checked(dialect, statement)?;
    if !restrictions.is_empty()
        && let ControlFlow::Break(reason) = VisitMut::visit(
            &mut query,
            &mut Restrictor {
                dialect,
                restrictions,
            },
        )
    {
        return Err(reason);
    }
    Ok(CheckedSql {
        normalized: query.to_string(),
        binds,
    })
}

struct Restrictor<'a> {
    dialect: SqlDialect,
    restrictions: &'a [Restriction],
}

/// An identifier the way metadata names it. PostgreSQL: unquoted names in lowercase, at most 63
/// bytes. Oracle: unquoted names, and quoted names without a lower-case letter, in lowercase
/// (Oracle stores them in upper case, metadata names them in lower case; ADR-0041), at most 128
/// bytes.
fn folded(dialect: SqlDialect, ident: &Ident) -> String {
    let quoted = ident.quote_style.is_some();
    let (mut name, max) = match dialect {
        SqlDialect::Postgres if quoted => (ident.value.clone(), 63),
        SqlDialect::Postgres => (ident.value.to_ascii_lowercase(), 63),
        SqlDialect::Oracle if quoted && ident.value.chars().any(|c| c.is_ascii_lowercase()) => {
            (ident.value.clone(), 128)
        }
        SqlDialect::Oracle => (ident.value.to_ascii_lowercase(), 128),
    };
    let mut end = name.len().min(max);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name.truncate(end);
    name
}

impl VisitorMut for Restrictor<'_> {
    type Break = String;

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<String> {
        for cte in query.with.iter().flat_map(|w| &w.cte_tables) {
            let name = folded(self.dialect, &cte.alias.name);
            if self.restrictions.iter().any(|r| r.table == name) {
                return ControlFlow::Break(format!(
                    "`WITH {name}` hides the table `{name}`, which has a row policy; use another name"
                ));
            }
        }
        ControlFlow::Continue(())
    }

    // After its children, so the new subquery is not visited (and rewritten) again.
    fn post_visit_table_factor(&mut self, factor: &mut TableFactor) -> ControlFlow<String> {
        let TableFactor::Table {
            name, args: None, ..
        } = &*factor
        else {
            return ControlFlow::Continue(());
        };
        let parts: Vec<&Ident> = name.0.iter().filter_map(|p| p.as_ident()).collect();
        let Some((table, qualifiers)) = parts.split_last() else {
            return ControlFlow::Continue(());
        };
        let table = (*table).clone();
        let schema = qualifiers.last().map(|q| folded(self.dialect, q));
        let predicates: Vec<&str> = self
            .restrictions
            .iter()
            .filter(|r| {
                r.table == folded(self.dialect, &table)
                    && match (&r.schema, &schema) {
                        (Some(a), Some(b)) => a == b,
                        _ => true,
                    }
            })
            .flat_map(|r| r.predicates.iter().map(String::as_str))
            .collect();
        if predicates.is_empty() {
            return ControlFlow::Continue(());
        }
        let mut inner = factor.clone();
        let mut outer = None;
        if let TableFactor::Table { alias, .. } = &mut inner {
            outer = alias.replace(alias_named(self.dialect, Ident::new(ROW_SOURCE)));
        }
        let sql = format!(
            "SELECT * FROM {inner} WHERE {}",
            predicates
                .iter()
                .map(|p| format!("({p})"))
                .collect::<Vec<_>>()
                .join(" AND ")
        );
        match parse(self.dialect, &sql) {
            Ok(subquery) => {
                *factor = TableFactor::Derived {
                    lateral: false,
                    subquery: Box::new(subquery),
                    alias: Some(outer.unwrap_or_else(|| alias_named(self.dialect, table))),
                    sample: None,
                };
                ControlFlow::Continue(())
            }
            Err(e) => ControlFlow::Break(format!("the row policy cannot be applied: {e}")),
        }
    }
}

/// A table alias. Oracle does not accept `AS` before a table alias.
fn alias_named(dialect: SqlDialect, name: Ident) -> TableAlias {
    TableAlias {
        explicit: dialect == SqlDialect::Postgres,
        name,
        columns: Vec::new(),
        at: None,
    }
}

/// Parses exactly one query.
fn parse(dialect: SqlDialect, statement: &str) -> Result<Query, String> {
    let mut statements = match dialect {
        SqlDialect::Postgres => Parser::new(&PostgreSqlDialect {})
            .with_recursion_limit(RECURSION_LIMIT)
            .try_with_sql(statement)
            .and_then(|mut p| p.parse_statements()),
        SqlDialect::Oracle => Parser::new(&OracleDialect {})
            .with_recursion_limit(RECURSION_LIMIT)
            .try_with_sql(statement)
            .and_then(|mut p| p.parse_statements()),
    }
    .map_err(|e| format!("SQL does not parse: {e}"))?;

    if statements.len() > 1 {
        return Err(format!(
            "exactly one statement is allowed, found {}",
            statements.len()
        ));
    }
    match statements.pop() {
        None => Err("SQL source is empty".to_owned()),
        Some(Statement::Query(q)) => Ok(*q),
        Some(_) => Err("only a SELECT query is allowed (no DDL or DML)".to_owned()),
    }
}

/// The parsed statement and its bind names, once it passed every check.
fn parse_checked(dialect: SqlDialect, statement: &str) -> Result<(Query, Vec<String>), String> {
    let query = parse(dialect, statement)?;
    let mut checker = Checker {
        dialect,
        binds: Vec::new(),
    };
    if let ControlFlow::Break(reason) = query.visit(&mut checker) {
        return Err(reason);
    }
    Ok((query, checker.binds))
}

/// Whether a query body uses the `TABLE name` command, whose name the visitor does not report.
fn has_table_command(body: &SetExpr) -> bool {
    match body {
        SetExpr::Table(_) => true,
        SetExpr::SetOperation { left, right, .. } => {
            has_table_command(left) || has_table_command(right)
        }
        _ => false,
    }
}

struct Checker {
    dialect: SqlDialect,
    binds: Vec<String>,
}

fn denied_name(dialect: SqlDialect, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    match dialect {
        SqlDialect::Postgres => {
            DENIED_FUNCTIONS.contains(&name.as_str())
                || DENIED_PREFIXES.iter().any(|p| name.starts_with(p))
                || name == "information_schema"
        }
        SqlDialect::Oracle => {
            ORACLE_DENIED_NAMES.contains(&name.as_str())
                || ORACLE_DENIED_PREFIXES.iter().any(|p| name.starts_with(p))
        }
    }
}

fn denied_object(dialect: SqlDialect, name: &ObjectName) -> Option<String> {
    name.0
        .iter()
        .filter_map(|part| part.as_ident())
        .find(|ident| denied_name(dialect, &ident.value))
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
        if has_table_command(&query.body) {
            return ControlFlow::Break(
                "`TABLE name` is not allowed; write `SELECT * FROM name`".into(),
            );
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
        match denied_object(self.dialect, relation) {
            Some(name) => ControlFlow::Break(format!(
                "`{name}` is not allowed: system catalogues and server functions cannot be queried"
            )),
            None => ControlFlow::Continue(()),
        }
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<String> {
        if let TableFactor::Function { name, .. } = factor
            && let Some(name) = denied_object(self.dialect, name)
        {
            return ControlFlow::Break(format!("function `{name}` is not allowed"));
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<String> {
        if let Expr::Function(f) = expr
            && let Some(name) = denied_object(self.dialect, &f.name)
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
            // Names in a `TABLE` command or in a string are system access too.
            "select * from (table pg_shadow) x",
            "with x as (table pg_shadow) select * from x",
            "select 1 union all table pg_shadow",
            "select 1 where 1 in (table pg_shadow)",
            "select table_to_xml('pg_shadow', true, true, '')",
            "select schema_to_xml('pg_catalog', true, true, '')",
            "select * from ts_stat('select 1')",
            "select * from crosstab('select 1') as c(a int)",
        ] {
            assert!(err(sql).contains("not allowed"), "{sql}");
        }
    }

    fn restricted(sql: &str) -> Result<String, String> {
        restrict(
            SqlDialect::Postgres,
            sql,
            &[Restriction {
                schema: Some("public".to_owned()),
                table: "req".to_owned(),
                predicates: vec!["row_source.\"dept\" = :D".to_owned()],
            }],
        )
        .map(|c| c.normalized)
    }

    #[test]
    fn every_reference_to_a_restricted_table_is_rewritten() {
        let sub = |from: &str| format!("(SELECT * FROM {from} WHERE (row_source.\"dept\" = :D))");
        let plain = sub("req AS row_source");
        for (sql, want) in [
            ("select * from req", format!("SELECT * FROM {plain} AS req")),
            (
                "select r.id from Req r join t on t.id = r.id",
                format!(
                    "SELECT r.id FROM {} r JOIN t ON t.id = r.id",
                    sub("Req AS row_source")
                ),
            ),
            (
                "select * from \"req\"",
                format!("SELECT * FROM {} AS \"req\"", sub("\"req\" AS row_source")),
            ),
            (
                "select * from public.req as r(a, b)",
                format!(
                    "SELECT * FROM {} AS r (a, b)",
                    sub("public.req AS row_source")
                ),
            ),
            (
                "select * from only req",
                format!("SELECT * FROM {} AS req", sub("ONLY req AS row_source")),
            ),
        ] {
            assert_eq!(restricted(sql).unwrap(), want, "{sql}");
        }
        // Subqueries, CTE bodies, set operations, lateral joins and nested joins.
        for (sql, times) in [
            ("select (select count(*) from req) from t", 1),
            ("with x as (select * from req) select * from x, req", 2),
            ("select id from req union select id from req r2", 2),
            (
                "select 1 from t where exists (select 1 from req where req.id = t.id)",
                1,
            ),
            (
                "select * from t, lateral (select * from req where req.id = t.id) l",
                1,
            ),
            ("select * from (t join req on true)", 1),
            ("select id from t order by (select max(id) from req)", 1),
            (
                "select id from t group by id having id in (select id from req)",
                1,
            ),
            ("select id from t limit (select count(*) from req)", 1),
            (
                "select sum(id) filter (where id in (select id from req)) from t",
                1,
            ),
        ] {
            let out = restricted(sql).unwrap();
            assert_eq!(out.matches("AS row_source").count(), times, "{out}");
        }
        // Other tables, other schemas and quoted names that differ stay as they are.
        for sql in [
            "SELECT * FROM t",
            "SELECT * FROM hr.req",
            "SELECT * FROM \"REQ\"",
        ] {
            assert_eq!(restricted(sql).unwrap(), sql);
        }
    }

    #[test]
    fn a_cte_may_not_hide_a_restricted_table() {
        assert!(
            restricted("with req as (select 1 as id) select * from req")
                .unwrap_err()
                .contains("row policy")
        );
        assert!(restricted("select * from (table req) x").is_err());
        assert!(restricted("select table_to_xml('req', true, true, '')").is_err());
    }

    #[test]
    fn deep_nesting_is_rejected_without_overflowing() {
        let sql = format!("select {}1{}", "(".repeat(500), ")".repeat(500));
        assert!(err(&sql).contains("does not parse"));
    }
}

#[cfg(test)]
mod oracle_tests {
    use super::*;

    fn ok(sql: &str) -> CheckedSql {
        check(SqlDialect::Oracle, sql).unwrap_or_else(|e| panic!("{sql}: {e}"))
    }

    fn err(sql: &str) -> String {
        check(SqlDialect::Oracle, sql).expect_err(sql)
    }

    #[test]
    fn oracle_selects_are_accepted() {
        let c = ok(
            "select ename, nvl(comm, 0) from emp where deptno = :P1_DEPT and hiredate >= to_date(:P1_FROM, 'YYYY-MM-DD') or deptno = :p1_dept",
        );
        assert_eq!(c.binds, ["P1_DEPT", "P1_FROM"]);
        ok(
            "select d.dname, count(*) from dept d join emp e on e.deptno = d.deptno group by d.dname order by 2 desc fetch first 10 rows only",
        );
        ok("select decode(status, 'A', 'Active', 'Other') s, sysdate from dual");
        ok("with t as (select level n from dual connect by level <= 5) select n from t");
        ok(
            "select * from hr.employees e where e.department_id in (select department_id from hr.departments)",
        );
    }

    #[test]
    fn oracle_writes_locks_and_system_access_are_rejected() {
        for sql in [
            "delete from emp",
            "update emp set sal = 0",
            "insert into emp (empno) values (1)",
            "drop table emp",
            "select 1 from dual; select 2 from dual",
            "select * from emp for update",
            "select * from emp where empno = :1",
        ] {
            err(sql);
        }
        for (sql, name) in [
            (
                "select dbms_xmlgen.getxml('select * from emp') from dual",
                "dbms_xmlgen",
            ),
            ("select utl_http.request('http://x') from dual", "utl_http"),
            ("select * from sys.dba_users", "sys"),
            ("select * from dba_users", "dba_users"),
            ("select * from v$session", "v$session"),
            ("select * from all_tab_columns", "all_tab_columns"),
            (
                "select httpuritype('http://x').getclob() from dual",
                "httpuritype",
            ),
        ] {
            let e = err(sql);
            assert!(e.to_lowercase().contains(name), "{sql}: {e}");
        }
    }

    #[test]
    fn oracle_restrictions_fold_names_and_use_no_as() {
        let r = Restriction {
            schema: None,
            table: "emp".to_owned(),
            predicates: vec!["row_source.\"DEPTNO\" = :APP_ROW_POLICY_1".to_owned()],
        };
        let out = restrict(
            SqlDialect::Oracle,
            "select e.ename from emp e join dept d on d.deptno = e.deptno",
            std::slice::from_ref(&r),
        )
        .unwrap()
        .normalized;
        assert!(out.contains("FROM emp row_source WHERE"), "{out}");
        assert!(out.contains(") e JOIN"), "{out}");
        assert!(!out.contains(" AS "), "{out}");
        // `EMP` and `"EMP"` are the same table in Oracle.
        for sql in [
            "select * from EMP",
            "select * from \"EMP\"",
            "select * from hr.Emp",
        ] {
            let out = restrict(SqlDialect::Oracle, sql, std::slice::from_ref(&r))
                .unwrap()
                .normalized;
            assert!(out.contains("row_source"), "{sql}: {out}");
        }
        // A quoted mixed-case name is another table.
        let other = restrict(SqlDialect::Oracle, "select * from \"Emp\"", &[r])
            .unwrap()
            .normalized;
        assert!(!other.contains("row_source"), "{other}");
    }
}
