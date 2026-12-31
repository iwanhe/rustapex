//! Schema discovery from the `ALL_*` dictionary views: what the datasource user can see.
//!
//! Oracle stores unquoted names in upper case. Names go in and come out the RustAPEX way, in
//! lower case like metadata (`ORDERS` is `orders`); a name with a lower-case letter in Oracle
//! (created quoted) keeps its case ([`rustapex_db::oracle_name`]).

use oracledb::{Connection, Row, ToDbValue};
use rustapex_db::{
    ColumnMetadata, ColumnReference, DatabaseError, TableKind, TableMetadata, TableSummary,
    from_oracle_name, oracle_name,
};

use crate::codec::map_error;

const TABLES_OF_SCHEMA: &str = "
    select owner, table_name, 'TABLE'
      from all_tables
     where owner = :1
       and nested = 'NO' and secondary = 'N' and dropped = 'NO'
       and (iot_type is null or iot_type = 'IOT')
    union all
    select owner, view_name, 'VIEW'
      from all_views
     where owner = :2
     order by 1, 2";

const TABLES_OF_USER_SCHEMAS: &str = "
    select owner, table_name, 'TABLE'
      from all_tables
     where owner not in (select username from all_users where oracle_maintained = 'Y')
       and nested = 'NO' and secondary = 'N' and dropped = 'NO'
       and (iot_type is null or iot_type = 'IOT')
    union all
    select owner, view_name, 'VIEW'
      from all_views
     where owner not in (select username from all_users where oracle_maintained = 'Y')
     order by 1, 2";

const CURRENT_SCHEMA: &str = "select sys_context('USERENV', 'CURRENT_SCHEMA') from dual";

const COLUMNS: &str = "
    select column_name, data_type, data_precision, data_scale, char_length, data_length,
           nullable, default_length, identity_column, virtual_column
      from all_tab_cols
     where owner = :1 and table_name = :2 and hidden_column = 'NO'
     order by column_id";

const PRIMARY_KEY: &str = "
    select cc.column_name
      from all_constraints c
      join all_cons_columns cc
        on cc.owner = c.owner and cc.constraint_name = c.constraint_name
     where c.owner = :1 and c.table_name = :2 and c.constraint_type = 'P'";

/// Single-column foreign keys and the column each points to.
const FOREIGN_KEYS: &str = "
    select cc.column_name, rc.owner, rc.table_name, rcc.column_name
      from all_constraints c
      join all_cons_columns cc
        on cc.owner = c.owner and cc.constraint_name = c.constraint_name
      join all_constraints rc
        on rc.owner = c.r_owner and rc.constraint_name = c.r_constraint_name
      join all_cons_columns rcc
        on rcc.owner = rc.owner and rcc.constraint_name = rc.constraint_name
     where c.owner = :1 and c.table_name = :2 and c.constraint_type = 'R'
       and (select count(*)
              from all_cons_columns x
             where x.owner = c.owner and x.constraint_name = c.constraint_name) = 1
     order by c.constraint_name";

fn rows(
    conn: &Connection,
    sql: &str,
    params: &[&dyn ToDbValue],
) -> Result<Vec<Row>, DatabaseError> {
    conn.query(sql, params)
        .map_err(|e| map_error(&e))?
        .map(|row| row.map_err(|e| map_error(&e)))
        .collect()
}

/// A name read from the dictionary, the RustAPEX way.
fn name(row: &Row, index: usize) -> Result<String, DatabaseError> {
    text(row, index).map(|n| from_oracle_name(&n))
}

fn text(row: &Row, index: usize) -> Result<String, DatabaseError> {
    row.get::<Option<String>>(index)
        .map(Option::unwrap_or_default)
        .map_err(|e| map_error(&e))
}

fn number(row: &Row, index: usize) -> Result<Option<i64>, DatabaseError> {
    row.get::<Option<i64>>(index).map_err(|e| map_error(&e))
}

pub(crate) fn list_tables(
    conn: &Connection,
    schema: Option<&str>,
) -> Result<Vec<TableSummary>, DatabaseError> {
    let found = match schema {
        Some(s) => {
            let s = oracle_name(s);
            rows(conn, TABLES_OF_SCHEMA, &[&s, &s])?
        }
        None => rows(conn, TABLES_OF_USER_SCHEMAS, &[])?,
    };
    found
        .iter()
        .map(|row| {
            Ok(TableSummary {
                schema: name(row, 0)?,
                name: name(row, 1)?,
                kind: if text(row, 2)? == "VIEW" {
                    TableKind::View
                } else {
                    TableKind::Table
                },
            })
        })
        .collect()
}

pub(crate) fn describe_table(
    conn: &Connection,
    schema: Option<&str>,
    table_name: &str,
) -> Result<TableMetadata, DatabaseError> {
    let owner = match schema {
        Some(s) => oracle_name(s),
        None => {
            let row = conn
                .query_row(CURRENT_SCHEMA, &[])
                .map_err(|e| map_error(&e))?;
            text(&row, 0)?
        }
    };
    let table = oracle_name(table_name);
    let key: [&dyn ToDbValue; 2] = [&owner, &table];

    let columns = rows(conn, COLUMNS, &key)?;
    if columns.is_empty() {
        return Err(DatabaseError::NotFound(format!(
            "{}.{}",
            from_oracle_name(&owner),
            from_oracle_name(&table)
        )));
    }
    let primary: Vec<String> = rows(conn, PRIMARY_KEY, &key)?
        .iter()
        .map(|r| name(r, 0))
        .collect::<Result<_, _>>()?;
    let foreign: Vec<(String, ColumnReference)> = rows(conn, FOREIGN_KEYS, &key)?
        .iter()
        .map(|r| {
            Ok((
                name(r, 0)?,
                ColumnReference {
                    schema: name(r, 1)?,
                    table: name(r, 2)?,
                    column: name(r, 3)?,
                },
            ))
        })
        .collect::<Result<_, DatabaseError>>()?;

    let columns = columns
        .iter()
        .map(|r| {
            let column = name(r, 0)?;
            let data_type = spell_type(
                &text(r, 1)?,
                number(r, 2)?,
                number(r, 3)?,
                number(r, 4)?,
                number(r, 5)?,
            );
            let identity = text(r, 8)? == "YES";
            Ok(ColumnMetadata {
                nullable: text(r, 6)? == "Y",
                primary_key: primary.contains(&column),
                has_default: number(r, 7)?.is_some_and(|n| n > 0) || identity,
                generated: text(r, 9)? == "YES",
                references: foreign
                    .iter()
                    .find(|(c, _)| *c == column)
                    .map(|(_, target)| target.clone()),
                name: column,
                data_type,
            })
        })
        .collect::<Result<_, DatabaseError>>()?;

    Ok(TableMetadata {
        schema: from_oracle_name(&owner),
        name: from_oracle_name(&table),
        columns,
    })
}

/// Spells a column type the way the driver's result metadata does (`NUMBER(10,2)`,
/// `VARCHAR2(50)`), so a table's columns and a query's columns compare equal.
fn spell_type(
    data_type: &str,
    precision: Option<i64>,
    scale: Option<i64>,
    char_length: Option<i64>,
    data_length: Option<i64>,
) -> String {
    match data_type {
        "NUMBER" => match (precision, scale) {
            (Some(p), Some(0) | None) => format!("NUMBER({p})"),
            (Some(p), Some(s)) => format!("NUMBER({p},{s})"),
            // `INTEGER` and `NUMBER(*,0)`: 38 digits, no decimals.
            (None, Some(0)) => "NUMBER(38)".to_owned(),
            _ => "NUMBER".to_owned(),
        },
        "VARCHAR2" | "NVARCHAR2" | "CHAR" | "NCHAR" => {
            format!("{data_type}({})", char_length.unwrap_or(0))
        }
        "RAW" => format!("RAW({})", data_length.unwrap_or(0)),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::spell_type;

    #[test]
    fn types_are_spelled_like_result_metadata() {
        assert_eq!(
            spell_type("NUMBER", Some(10), Some(0), None, Some(22)),
            "NUMBER(10)"
        );
        assert_eq!(
            spell_type("NUMBER", Some(12), Some(2), None, Some(22)),
            "NUMBER(12,2)"
        );
        assert_eq!(
            spell_type("NUMBER", None, Some(0), None, Some(22)),
            "NUMBER(38)"
        );
        assert_eq!(spell_type("NUMBER", None, None, None, Some(22)), "NUMBER");
        assert_eq!(
            spell_type("VARCHAR2", None, None, Some(50), Some(200)),
            "VARCHAR2(50)"
        );
        assert_eq!(spell_type("RAW", None, None, None, Some(16)), "RAW(16)");
        assert_eq!(
            spell_type("TIMESTAMP(6)", None, Some(6), None, Some(11)),
            "TIMESTAMP(6)"
        );
        assert_eq!(spell_type("DATE", None, None, None, Some(7)), "DATE");
    }
}
