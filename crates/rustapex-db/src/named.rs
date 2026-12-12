//! Named bind variables (`:P10_AMOUNT`) → positional placeholders.
//!
//! Metadata SQL refers to page items APEX-style (`where dept = :P10_DEPARTMENT`). Drivers want
//! positional placeholders (`$1` for PostgreSQL). [`NamedQuery`] tokenises the statement just
//! enough to find bind variables **outside** string literals, quoted identifiers, comments and
//! dollar-quoted bodies, and rewrites them. Values themselves never enter the SQL text.

use std::collections::BTreeMap;

use crate::{DatabaseError, Dialect, QueryRequest, Value};

/// A statement with named bind variables, parsed once and rendered per dialect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedQuery {
    /// Literal SQL fragments; `parts.len() == slots.len() + 1`.
    parts: Vec<String>,
    /// Index into `names` for each placeholder occurrence.
    slots: Vec<usize>,
    /// Distinct bind names (uppercase) in order of first appearance.
    names: Vec<String>,
}

impl NamedQuery {
    /// Parses `sql`, collecting `:NAME` bind variables. Names are case-insensitive and
    /// normalised to uppercase. Every occurrence becomes its own positional parameter (with
    /// the same value), so the database infers each one's type from its own context.
    pub fn parse(sql: &str) -> Result<Self, DatabaseError> {
        let bytes = sql.as_bytes();
        let mut parts = Vec::new();
        let mut slots = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut start = 0;
        let mut i = 0;

        while i < bytes.len() {
            match bytes[i] {
                b'\'' => i = skip_quoted(bytes, i, b'\'')?,
                b'"' => i = skip_quoted(bytes, i, b'"')?,
                b'-' if bytes.get(i + 1) == Some(&b'-') => {
                    i = bytes[i..]
                        .iter()
                        .position(|&b| b == b'\n')
                        .map_or(bytes.len(), |p| i + p + 1);
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i = find(bytes, i + 2, b"*/")
                        .map(|p| p + 2)
                        .ok_or_else(|| invalid("unterminated block comment"))?;
                }
                // `$` inside an identifier (`col$1`) is part of the name, not a quote/placeholder.
                b'$' if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') => {
                    i += 1
                }
                b'$' => i = skip_dollar(bytes, i)?,
                b':' if bytes.get(i + 1) == Some(&b':') => i += 2, // `::type` cast
                b':' if bytes
                    .get(i + 1)
                    .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_') =>
                {
                    let name_start = i + 1;
                    let mut end = name_start;
                    while end < bytes.len()
                        && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                    {
                        end += 1;
                    }
                    let name = sql[name_start..end].to_ascii_uppercase();
                    let slot = match names.iter().position(|n| *n == name) {
                        Some(p) => p,
                        None => {
                            names.push(name);
                            names.len() - 1
                        }
                    };
                    parts.push(sql[start..i].to_owned());
                    slots.push(slot);
                    start = end;
                    i = end;
                }
                _ => i += 1,
            }
        }
        parts.push(sql[start..].to_owned());
        Ok(Self {
            parts,
            slots,
            names,
        })
    }

    /// Distinct bind variable names, uppercase, in order of first appearance.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The bind name of each placeholder occurrence, in order (uppercase). Positional
    /// parameter `n` of [`render`](Self::render) takes the value of the `n`-th name.
    pub fn occurrences(&self) -> impl Iterator<Item = &str> {
        self.slots.iter().map(|&slot| self.names[slot].as_str())
    }

    /// SQL text with the dialect's positional placeholders, one per occurrence.
    #[must_use]
    pub fn render(&self, dialect: Dialect) -> String {
        let mut sql = String::with_capacity(
            self.parts.iter().map(String::len).sum::<usize>() + 4 * self.slots.len(),
        );
        for (index, part) in self.parts.iter().take(self.slots.len()).enumerate() {
            sql.push_str(part);
            sql.push_str(&dialect.placeholder(index + 1));
        }
        if let Some(last) = self.parts.last() {
            sql.push_str(last);
        }
        sql
    }

    /// SQL text with one positional placeholder per distinct bind name (`$n` is the `n`-th
    /// of [`names`](Self::names)), the way APEX binds by name: every occurrence of a name
    /// shares one parameter, so `(:P10_X is null or col = :P10_X)` lets the database infer
    /// the parameter's type from `col`.
    #[must_use]
    pub fn render_by_name(&self, dialect: Dialect) -> String {
        let mut sql = String::with_capacity(
            self.parts.iter().map(String::len).sum::<usize>() + 4 * self.slots.len(),
        );
        for (part, &slot) in self.parts.iter().zip(&self.slots) {
            sql.push_str(part);
            sql.push_str(&dialect.placeholder(slot + 1));
        }
        if let Some(last) = self.parts.last() {
            sql.push_str(last);
        }
        sql
    }

    /// Builds a positional request, taking each bind value by (case-insensitive) name.
    /// Every bind variable must have a value; extra values are ignored.
    pub fn bind(
        &self,
        dialect: Dialect,
        values: &BTreeMap<String, Value>,
    ) -> Result<QueryRequest, DatabaseError> {
        let upper: BTreeMap<String, &Value> = values
            .iter()
            .map(|(k, v)| (k.to_ascii_uppercase(), v))
            .collect();
        for name in &self.names {
            if !upper.contains_key(name) {
                return Err(invalid(format!("no value for bind variable :{name}")));
            }
        }
        let params = self
            .slots
            .iter()
            .map(|&slot| (*upper[&self.names[slot]]).clone())
            .collect();
        Ok(QueryRequest::new(self.render(dialect), params))
    }
}

fn invalid(msg: impl Into<String>) -> DatabaseError {
    DatabaseError::InvalidRequest(msg.into())
}

fn find(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| from + p)
}

/// Skips a quoted literal/identifier starting at `i`; a doubled quote is an escape.
fn skip_quoted(bytes: &[u8], i: usize, quote: u8) -> Result<usize, DatabaseError> {
    let mut j = i + 1;
    while j < bytes.len() {
        if bytes[j] == quote {
            if bytes.get(j + 1) == Some(&quote) {
                j += 2;
                continue;
            }
            return Ok(j + 1);
        }
        j += 1;
    }
    Err(invalid(if quote == b'\'' {
        "unterminated string literal"
    } else {
        "unterminated quoted identifier"
    }))
}

/// Handles `$`: a dollar-quoted body (`$$…$$`, `$tag$…$tag$`) is skipped; a positional
/// placeholder (`$1`) is rejected so named and positional parameters cannot be mixed.
fn skip_dollar(bytes: &[u8], i: usize) -> Result<usize, DatabaseError> {
    let mut j = i + 1;
    if bytes.get(j).is_some_and(u8::is_ascii_digit) {
        return Err(invalid(
            "positional placeholders ($1) are not allowed; use :NAME bind variables",
        ));
    }
    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    if bytes.get(j) != Some(&b'$') {
        return Ok(i + 1); // a lone `$` (e.g. inside an identifier) — not a quote
    }
    let tag = &bytes[i..=j];
    find(bytes, j + 1, tag)
        .map(|p| p + tag.len())
        .ok_or_else(|| invalid("unterminated dollar-quoted string"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_by_name_shares_one_placeholder_per_name() {
        let q = NamedQuery::parse(
            "select 1 where (:p10_x is null or a = :P10_X) and b = :P10_Y and ':P10_Z' = c",
        )
        .unwrap();
        assert_eq!(
            q.render_by_name(Dialect::Postgres),
            "select 1 where ($1 is null or a = $1) and b = $2 and ':P10_Z' = c"
        );
        assert_eq!(q.names(), ["P10_X", "P10_Y"]);
    }

    fn pg(sql: &str) -> (String, Vec<String>) {
        let q = NamedQuery::parse(sql).unwrap();
        (q.render(Dialect::Postgres), q.names().to_vec())
    }

    #[test]
    fn rewrites_named_binds_to_positional() {
        let (sql, names) = pg("select * from t where dept = :P10_DEPARTMENT and amt > :p10_amount");
        assert_eq!(sql, "select * from t where dept = $1 and amt > $2");
        assert_eq!(names, ["P10_DEPARTMENT", "P10_AMOUNT"]);
    }

    #[test]
    fn each_occurrence_gets_its_own_parameter_with_the_same_value() {
        let q = NamedQuery::parse("select :X, :x, :Y, :X").unwrap();
        assert_eq!(q.render(Dialect::Postgres), "select $1, $2, $3, $4");
        assert_eq!(q.names(), ["X", "Y"]);
        let values = BTreeMap::from([
            ("X".to_owned(), Value::Int(1)),
            ("Y".to_owned(), Value::Int(2)),
        ]);
        let req = q.bind(Dialect::Postgres, &values).unwrap();
        assert_eq!(
            req.params,
            [Value::Int(1), Value::Int(1), Value::Int(2), Value::Int(1)]
        );
    }

    #[test]
    fn ignores_casts_literals_identifiers_and_comments() {
        let input = "select ':NOT_A' as a, \":ALSO_NOT\", 'it''s :NOPE', x::text, \
                     $$ :IN_DOLLAR $$, $tag$ :IN_TAG $tag$ -- :IN_LINE_COMMENT\n\
                     /* :IN_BLOCK */ from t where id = :ID";
        let (sql, names) = pg(input);
        assert_eq!(names, ["ID"]);
        assert!(sql.ends_with("where id = $1"));
        assert!(
            sql.contains("'it''s :NOPE'")
                && sql.contains("x::text")
                && sql.contains("$tag$ :IN_TAG $tag$")
        );
    }

    #[test]
    fn dollar_inside_identifier_is_not_a_placeholder() {
        let (sql, names) = pg("select col$1 from t where a = :A");
        assert_eq!(sql, "select col$1 from t where a = $1");
        assert_eq!(names, ["A"]);
    }

    #[test]
    fn no_binds_is_fine() {
        let (sql, names) = pg("select 1");
        assert_eq!(sql, "select 1");
        assert!(names.is_empty());
    }

    #[test]
    fn rejects_positional_placeholders_and_unterminated_tokens() {
        for bad in [
            "select $1",
            "select 'open",
            "select \"open",
            "select /* open",
            "select $q$ open",
        ] {
            assert!(NamedQuery::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn bind_requires_every_name_and_matches_case_insensitively() {
        let q = NamedQuery::parse("select :A, :b").unwrap();
        let mut values = BTreeMap::new();
        values.insert("a".to_owned(), Value::Int(1));
        assert!(q.bind(Dialect::Postgres, &values).is_err());
        values.insert("B".to_owned(), Value::Text("x".into()));
        values.insert("UNUSED".to_owned(), Value::Null);
        let req = q.bind(Dialect::Postgres, &values).unwrap();
        assert_eq!(req.sql, "select $1, $2");
        assert_eq!(req.params, [Value::Int(1), Value::Text("x".into())]);
    }

    #[test]
    fn injection_payload_in_a_value_never_reaches_sql_text() {
        let q = NamedQuery::parse("select * from t where name = :NAME").unwrap();
        let payload = "x'; drop table t; --";
        let mut values = BTreeMap::new();
        values.insert("NAME".to_owned(), Value::Text(payload.into()));
        let req = q.bind(Dialect::Postgres, &values).unwrap();
        assert!(!req.sql.contains("drop"));
        assert_eq!(req.params, [Value::Text(payload.into())]);
    }
}
