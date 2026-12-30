//! Create a report and form page from a table (E08-012, ADR-0020).
//!
//! [`crud_pages`] adds two pages to an application document: a report page listing the
//! table's rows, each linked to a form page that creates, updates and deletes one row, and a
//! menu entry for the report. Items follow the column types; a single-column foreign key to a
//! table the generator was shown becomes a table LOV. Given a detail table whose foreign key
//! points to the table's key (#134), the form page also lists the open record's detail rows:
//! a report whose query filters the detail table by the record's key. The result is a plain
//! document: callers validate it like any other (the server does before it saves the draft).
//!
//! Forms open one row by one key column, so a table with a composite primary key is refused
//! with that reason; a foreign key of several columns is not offered as a list of values
//! (a list binds one value), its columns become plain items.
//!
//! The generator is pure: the caller reads the table (and the tables its foreign keys point
//! to) from the datasource catalogue and passes their shape in.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

/// A column as schema discovery reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnShape {
    pub name: String,
    /// The database's type name, e.g. `integer` or `character varying`.
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    /// The database fills it when an insert leaves it out (a default or an identity).
    pub has_default: bool,
    /// Computed by the database; it cannot be written.
    pub generated: bool,
    /// `(schema, table, column)` of a single-column foreign key.
    pub references: Option<(String, String, String)>,
}

/// A table as schema discovery reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableShape {
    pub schema: String,
    pub name: String,
    pub columns: Vec<ColumnShape>,
}

/// What to generate from.
#[derive(Debug, Clone, Copy)]
pub struct CrudRequest<'a> {
    /// Datasource name in the application.
    pub datasource: &'a str,
    /// Connection secret to declare the datasource with, when the application has none of
    /// that name yet.
    pub connection_secret: Option<&'a str>,
    pub table: &'a TableShape,
    /// Tables the table's foreign keys point to, for their LOVs.
    pub lookups: &'a [TableShape],
    /// A table whose single-column foreign key points to `table`'s key: its rows are listed
    /// on the form page, for the open record (master-detail, #134).
    pub detail: Option<&'a TableShape>,
}

/// The generated document and the ids of the two new pages.
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    pub definition: Value,
    pub report_page: String,
    pub form_page: String,
    /// The report of detail rows on the form page, when a detail table was given.
    pub detail_region: Option<String>,
    /// Columns left out of the form, with the reason (e.g. a type no item can edit).
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GenerateError {
    #[error("the document is not an application definition")]
    NotADefinition,
    #[error("the application has no datasource `{0}`; give its connection secret to add it")]
    UnknownDatasource(String),
    #[error(
        "`{0}` is not a table name RustAPEX metadata can refer to (lowercase letters, digits and underscores)"
    )]
    InvalidName(String),
    #[error("table `{0}` has no primary key, so a form cannot open one of its rows")]
    NoPrimaryKey(String),
    #[error(
        "table `{0}` has a primary key of several columns; forms open a row by one key column, so generate from a view or a table with a single-column key"
    )]
    CompositePrimaryKey(String),
    #[error(
        "detail table `{detail}` has no single-column foreign key to `{master}`'s key `{key}`, so its rows cannot be listed for a `{master}` record"
    )]
    DetailNotLinked {
        detail: String,
        master: String,
        key: String,
    },
    #[error(
        "detail table `{detail}` has several foreign keys to `{master}` ({columns}); generate it without a detail table, or from a view with one"
    )]
    DetailAmbiguous {
        detail: String,
        master: String,
        columns: String,
    },
    #[error("detail table `{0}` has no column besides its key and the link to show")]
    DetailEmpty(String),
    #[error("table `{0}` has no column a form can edit")]
    NoEditableColumns(String),
    #[error("the application has no free page number left")]
    NoPageNumber,
}

/// How a column shows up in the form.
enum Field {
    Text,
    Textarea,
    Number,
    Date,
    Checkbox,
    /// A timestamp the database fills: shown, not edited.
    Shown,
    /// No item type edits it (JSON, binary, arrays, …).
    Unsupported,
}

fn field(column: &ColumnShape) -> Field {
    match column.data_type.as_str() {
        "smallint" | "integer" | "bigint" | "numeric" | "decimal" | "real" | "double precision" => {
            Field::Number
        }
        "boolean" => Field::Checkbox,
        "date" => Field::Date,
        "text" => Field::Textarea,
        "character varying" | "character" | "uuid" | "citext" => Field::Text,
        t if t.starts_with("timestamp") && column.has_default => Field::Shown,
        t if t.starts_with("timestamp") || t.starts_with("time") => Field::Text,
        _ => Field::Unsupported,
    }
}

fn is_text(column: &ColumnShape) -> bool {
    matches!(field(column), Field::Text | Field::Textarea) && column.data_type != "uuid"
}

const COLUMN_NAME_MAX: usize = 63;

fn column_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= COLUMN_NAME_MAX
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// `purchase_requests` → `Purchase Requests`.
fn title(name: &str) -> String {
    name.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |c| {
                c.to_ascii_uppercase().to_string() + chars.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A metadata identifier (`^[a-z][a-z0-9_]*$`) from a column name, at most `max` long.
fn identifier(name: &str, max: usize) -> String {
    let base = name.trim_start_matches('_');
    let id = if base.starts_with(|c: char| c.is_ascii_lowercase()) {
        base.to_owned()
    } else {
        format!("t{base}")
    };
    id.chars().take(max).collect()
}

/// `base`, or `base_2`, `base_3`, … : the first not in `taken` (kept at most 63 long).
fn unique(base: &str, taken: &HashSet<String>, sep: char) -> String {
    if !taken.contains(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| {
            let suffix = format!("{sep}{n}");
            let keep = 63usize.saturating_sub(suffix.len()).min(base.len());
            format!("{}{suffix}", &base[..keep])
        })
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| base.to_owned())
}

fn strings<'a>(values: impl Iterator<Item = &'a Value>, key: &str) -> HashSet<String> {
    values
        .filter_map(|v| v.get(key).and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

fn regions_of(page: &Value) -> Vec<&Value> {
    fn walk<'a>(regions: Option<&'a Value>, out: &mut Vec<&'a Value>) {
        for region in regions.and_then(Value::as_array).into_iter().flatten() {
            out.push(region);
            walk(region.get("regions"), out);
        }
    }
    let mut out = Vec::new();
    walk(page.get("regions"), &mut out);
    out
}

/// The column of `lookup` that names a row best: a text column called like a name, else the
/// first text column, else the key itself.
fn label_column(lookup: &TableShape, key: &str) -> String {
    const NAMES: [&str; 5] = ["name", "title", "label", "description", "code"];
    let texts: Vec<&ColumnShape> = lookup
        .columns
        .iter()
        .filter(|c| is_text(c) && c.name != key && column_name(&c.name))
        .collect();
    NAMES
        .iter()
        .find_map(|n| texts.iter().find(|c| c.name == *n))
        .or_else(|| texts.first())
        .map_or_else(|| key.to_owned(), |c| c.name.clone())
}

/// Adds a report page, a form page and a menu entry for `request.table` to `definition`.
///
/// # Errors
/// A [`GenerateError`] when the document or the table cannot give two valid pages.
pub fn crud_pages(
    definition: &Value,
    request: &CrudRequest<'_>,
) -> Result<Generated, GenerateError> {
    let mut doc = definition.clone();
    let root = doc.as_object_mut().ok_or(GenerateError::NotADefinition)?;
    let table = request.table;
    for name in [&table.schema, &table.name] {
        if !column_name(name) {
            return Err(GenerateError::InvalidName(name.clone()));
        }
    }

    // The datasource: declared already, or declared now with the secret given.
    let datasources = root
        .entry("datasources")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or(GenerateError::NotADefinition)?;
    if !datasources.contains_key(request.datasource) {
        let secret = request
            .connection_secret
            .ok_or_else(|| GenerateError::UnknownDatasource(request.datasource.to_owned()))?;
        datasources.insert(
            request.datasource.to_owned(),
            json!({ "type": "postgres", "connection_secret": secret }),
        );
    }

    let keys: Vec<&ColumnShape> = table.columns.iter().filter(|c| c.primary_key).collect();
    let key = match keys.as_slice() {
        [] => return Err(GenerateError::NoPrimaryKey(table.name.clone())),
        [key] => *key,
        _ => return Err(GenerateError::CompositePrimaryKey(table.name.clone())),
    };
    if !column_name(&key.name) {
        return Err(GenerateError::InvalidName(key.name.clone()));
    }

    // Form items, one per writable column; the key is the record's identity, not an item.
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    let mut item_names = HashSet::new();
    for column in table.columns.iter().filter(|c| !c.primary_key) {
        if !column_name(&column.name) {
            skipped.push(format!(
                "{}: not a plain lowercase column name",
                column.name
            ));
            continue;
        }
        let kind = field(column);
        if matches!(kind, Field::Unsupported) {
            skipped.push(format!(
                "{}: no item edits type `{}`",
                column.name, column.data_type
            ));
            continue;
        }
        let name = unique(&identifier(&column.name, 63), &item_names, '_');
        item_names.insert(name.clone());
        let mut item = Map::new();
        item.insert("name".into(), json!(name));
        let lookup = column.references.as_ref().and_then(|(schema, t, c)| {
            // A table LOV names no schema, so it reads the default one.
            (schema == "public" && column_name(t) && column_name(c))
                .then(|| {
                    request
                        .lookups
                        .iter()
                        .find(|l| l.schema == *schema && l.name == *t)
                })
                .flatten()
                .map(|l| (l, c))
        });
        let read_only = column.generated || matches!(kind, Field::Shown);
        let item_type = match (&kind, lookup) {
            _ if read_only => "display_only",
            (_, Some(_)) => "lov",
            (Field::Number, _) => "number",
            (Field::Date, _) => "date",
            (Field::Checkbox, _) => "checkbox",
            (Field::Textarea, _) => "textarea",
            _ => "text",
        };
        item.insert("type".into(), json!(item_type));
        item.insert("label".into(), json!(title(&column.name)));
        item.insert("source".into(), json!(column.name));
        if read_only {
            item.insert("read_only".into(), json!(true));
        } else if !column.nullable && !column.has_default && !matches!(kind, Field::Checkbox) {
            item.insert("required".into(), json!(true));
        }
        if let (Some((lookup, value_column)), false) = (lookup, read_only) {
            item.insert(
                "lov".into(),
                json!({
                    "datasource": request.datasource,
                    "table": lookup.name,
                    "value_column": value_column,
                    "label_column": label_column(lookup, value_column),
                }),
            );
        }
        items.push(Value::Object(item));
    }
    if items.is_empty() {
        return Err(GenerateError::NoEditableColumns(table.name.clone()));
    }
    let report_columns: Vec<&str> = table
        .columns
        .iter()
        .filter(|c| {
            !c.primary_key && column_name(&c.name) && !matches!(field(c), Field::Unsupported)
        })
        .map(|c| c.name.as_str())
        .take(8)
        .collect();

    // Free ids, numbers and paths.
    let pages = root
        .get("pages")
        .and_then(Value::as_array)
        .ok_or(GenerateError::NotADefinition)?;
    let page_ids = strings(pages.iter(), "id");
    let paths = strings(pages.iter(), "path");
    let region_ids = strings(pages.iter().flat_map(regions_of), "id");
    let highest = pages
        .iter()
        .filter_map(|p| p.get("page_number").and_then(Value::as_u64))
        .max()
        .unwrap_or(0);
    let list_number = (highest / 10 + 1) * 10;
    if list_number + 1 > 99_999 {
        return Err(GenerateError::NoPageNumber);
    }
    let base = identifier(&table.name, 50);
    let list_id = unique(&format!("{base}_list"), &page_ids, '_');
    let form_id = unique(&format!("{base}_form"), &page_ids, '_');
    let report_region = unique(&format!("{base}_report"), &region_ids, '_');
    let form_region = unique(&format!("{base}_detail"), &region_ids, '_');
    let slug: String = base
        .split('_')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let list_path = unique(&format!("/{slug}"), &paths, '-');
    let form_path = unique(&format!("{list_path}/edit"), &paths, '-');
    let heading = title(&table.name);

    let mut source = Map::new();
    source.insert("datasource".into(), json!(request.datasource));
    if table.schema != "public" {
        source.insert("schema".into(), json!(table.schema));
    }
    source.insert("table".into(), json!(table.name));
    source.insert("primary_key".into(), json!(key.name));
    let mut report_source = source.clone();
    report_source.insert("columns".into(), json!(report_columns));
    // Newest first by the first timestamp (else date) column shown. The runtime sorts only by
    // columns the report selects; the primary key always breaks ties.
    let newest = ["timestamp", "date"].iter().find_map(|kind| {
        table
            .columns
            .iter()
            .find(|c| report_columns.contains(&c.name.as_str()) && c.data_type.starts_with(kind))
    });
    if let Some(column) = newest {
        report_source.insert(
            "order_by".into(),
            json!([{ "column": column.name, "direction": "desc" }]),
        );
    }
    report_source.insert("page_size".into(), json!(25));

    let report = json!({
        "id": list_id,
        "page_number": list_number,
        "name": heading,
        "path": list_path,
        "type": "report",
        "regions": [{
            "id": report_region,
            "type": "interactive_report",
            "title": heading,
            "source": report_source,
            "row_link": { "page": form_id, "label": "Open" },
            "buttons": [{
                "name": "CREATE",
                "label": "Create",
                "action": "navigate",
                "target_page": form_id,
                "style": "primary",
            }],
        }],
    });
    // Master-detail (#134): the open record's detail rows, read by a query that filters the
    // detail table by the record's key, held in a hidden key item of the form.
    let mut form_regions = Vec::new();
    let mut detail_region = None;
    if let Some(detail) = request.detail {
        let (region, key_item) = detail_report(
            detail,
            table,
            key,
            request.datasource,
            list_number + 1,
            &item_names,
            &region_ids,
            [&report_region, &form_region],
        )?;
        items.insert(0, key_item);
        detail_region = region.get("id").and_then(Value::as_str).map(str::to_owned);
        form_regions.push(region);
    }
    form_regions.insert(
        0,
        json!({
            "id": form_region,
            "type": "form",
            "title": heading,
            "source": source,
            "items": items,
            "buttons": [
                { "name": "SAVE", "label": "Save", "action": "save", "style": "primary", "target_page": list_id },
                { "name": "DELETE", "label": "Delete", "action": "delete", "style": "danger", "target_page": list_id },
                { "name": "CANCEL", "label": "Cancel", "action": "navigate", "target_page": list_id },
            ],
        }),
    );
    let form = json!({
        "id": form_id,
        "page_number": list_number + 1,
        "name": format!("{heading} Form"),
        "path": form_path,
        "type": "form",
        "regions": form_regions,
    });
    root.get_mut("pages")
        .and_then(Value::as_array_mut)
        .ok_or(GenerateError::NotADefinition)?
        .extend([report, form]);

    let application = root
        .get_mut("application")
        .and_then(Value::as_object_mut)
        .ok_or(GenerateError::NotADefinition)?;
    let navigation = application
        .entry("navigation")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(GenerateError::NotADefinition)?;
    navigation
        .entry("items")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or(GenerateError::NotADefinition)?
        .push(json!({ "label": heading, "page": list_id }));

    Ok(Generated {
        definition: doc,
        report_page: list_id,
        form_page: form_id,
        detail_region,
        skipped,
    })
}

/// The report of `detail`'s rows for the open `master` record (#134), and the hidden item that
/// holds the record's key for its filter.
#[allow(clippy::too_many_arguments)]
fn detail_report(
    detail: &TableShape,
    master: &TableShape,
    key: &ColumnShape,
    datasource: &str,
    form_number: u64,
    item_names: &HashSet<String>,
    region_ids: &HashSet<String>,
    taken: [&String; 2],
) -> Result<(Value, Value), GenerateError> {
    for name in [&detail.schema, &detail.name] {
        if !column_name(name) {
            return Err(GenerateError::InvalidName(name.clone()));
        }
    }
    let links: Vec<&ColumnShape> = detail
        .columns
        .iter()
        .filter(|c| {
            column_name(&c.name)
                && c.references
                    .as_ref()
                    .is_some_and(|(schema, table, column)| {
                        *schema == master.schema && *table == master.name && *column == key.name
                    })
        })
        .collect();
    let link = match links.as_slice() {
        [] => {
            return Err(GenerateError::DetailNotLinked {
                detail: detail.name.clone(),
                master: master.name.clone(),
                key: key.name.clone(),
            });
        }
        [link] => *link,
        many => {
            return Err(GenerateError::DetailAmbiguous {
                detail: detail.name.clone(),
                master: master.name.clone(),
                columns: many
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            });
        }
    };
    // The detail's key first (it orders the rows), then what describes a row.
    let mut select: Vec<&ColumnShape> = detail
        .columns
        .iter()
        .filter(|c| c.primary_key && column_name(&c.name))
        .collect();
    select.extend(detail.columns.iter().filter(|c| {
        !c.primary_key
            && c.name != link.name
            && column_name(&c.name)
            && !matches!(field(c), Field::Unsupported)
    }));
    select.truncate(8);
    if select.iter().all(|c| c.primary_key) {
        return Err(GenerateError::DetailEmpty(detail.name.clone()));
    }
    let order: Vec<Value> = select
        .iter()
        .take_while(|c| c.primary_key)
        .map(|c| json!({ "column": c.name }))
        .collect();

    let key_item = unique(&identifier(&key.name, 63), item_names, '_');
    let bind = format!("P{form_number}_{}", key_item.to_ascii_uppercase());
    let mut taken_ids = region_ids.clone();
    taken_ids.extend(taken.into_iter().cloned());
    let id = unique(
        &format!("{}_report", identifier(&detail.name, 50)),
        &taken_ids,
        '_',
    );
    let mut from = Map::new();
    if detail.schema != "public" {
        from.insert("schema".into(), json!(detail.schema));
    }
    from.insert("table".into(), json!(detail.name));
    let mut source = json!({
        "datasource": datasource,
        "query": {
            "type": "query_builder",
            "source": from,
            "select": select.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            "filters": [ { "column": link.name, "operator": "equals", "bind": bind } ],
        },
        "page_size": 25,
    });
    if !order.is_empty() {
        source["order_by"] = json!(order);
    }
    let region = json!({
        "id": id,
        "type": "report",
        "title": title(&detail.name),
        "source": source,
    });
    // The record's key: not edited, only read by the detail report's filter.
    let item = json!({ "name": key_item, "type": "hidden", "source": key.name });
    Ok((region, item))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, data_type: &str) -> ColumnShape {
        ColumnShape {
            name: name.to_owned(),
            data_type: data_type.to_owned(),
            nullable: false,
            primary_key: false,
            has_default: false,
            generated: false,
            references: None,
        }
    }

    /// The Purchase Request demo's table, as discovery reports it.
    fn requests() -> TableShape {
        TableShape {
            schema: "public".to_owned(),
            name: "purchase_requests".to_owned(),
            columns: vec![
                ColumnShape {
                    primary_key: true,
                    has_default: true,
                    ..col("id", "bigint")
                },
                ColumnShape {
                    has_default: true,
                    ..col("request_number", "character varying")
                },
                ColumnShape {
                    has_default: true,
                    ..col("request_date", "date")
                },
                ColumnShape {
                    references: Some(("public".into(), "departments".into(), "code".into())),
                    ..col("department", "character varying")
                },
                col("description", "character varying"),
                col("amount", "numeric"),
                ColumnShape {
                    has_default: true,
                    ..col("status", "character varying")
                },
                ColumnShape {
                    has_default: true,
                    ..col("created_at", "timestamp with time zone")
                },
            ],
        }
    }

    fn departments() -> TableShape {
        TableShape {
            schema: "public".to_owned(),
            name: "departments".to_owned(),
            columns: vec![
                ColumnShape {
                    primary_key: true,
                    ..col("code", "character varying")
                },
                col("name", "character varying"),
            ],
        }
    }

    /// A new application from the Builder: one home page, no datasource.
    fn new_app() -> Value {
        json!({
            "schema_version": "1.1",
            "application": { "id": "app_shop", "name": "Shop", "slug": "shop", "version": "0.1.0", "home_page": "home" },
            "pages": [{ "id": "home", "page_number": 1, "name": "Home", "path": "/" }],
        })
    }

    fn request<'a>(table: &'a TableShape, lookups: &'a [TableShape]) -> CrudRequest<'a> {
        CrudRequest {
            datasource: "primary",
            connection_secret: Some("RUSTAPEX_DB_PRIMARY"),
            table,
            lookups,
            detail: None,
        }
    }

    /// The demo's request lines: a detail table of `purchase_requests`.
    fn lines() -> TableShape {
        TableShape {
            schema: "public".to_owned(),
            name: "purchase_request_lines".to_owned(),
            columns: vec![
                ColumnShape {
                    primary_key: true,
                    has_default: true,
                    ..col("id", "bigint")
                },
                ColumnShape {
                    references: Some(("public".into(), "purchase_requests".into(), "id".into())),
                    ..col("request_id", "bigint")
                },
                col("item", "character varying"),
                col("quantity", "numeric"),
                col("payload", "jsonb"),
            ],
        }
    }

    #[test]
    fn lists_the_detail_rows_of_the_open_record_on_the_form_page() {
        let lookups = [departments()];
        let detail = lines();
        let out = crud_pages(
            &new_app(),
            &CrudRequest {
                detail: Some(&detail),
                ..request(&requests(), &lookups)
            },
        )
        .unwrap();
        assert_eq!(
            out.detail_region.as_deref(),
            Some("purchase_request_lines_report")
        );
        let def = crate::validate(&out.definition).unwrap().definition;
        let form = def.page("purchase_requests_form").unwrap();
        // The record's key is a hidden item the detail report filters by.
        let key = &form.regions[0].items[0];
        assert_eq!(
            (key.name.as_str(), key.kind, key.source.as_deref()),
            ("id", crate::model::ItemType::Hidden, Some("id"))
        );
        let report = &form.regions[1];
        assert_eq!(report.kind, crate::model::RegionType::Report);
        assert_eq!(report.title.as_deref(), Some("Purchase Request Lines"));
        let generated = serde_json::to_value(report).unwrap();
        assert_eq!(
            generated["source"]["query"],
            json!({ "type": "query_builder", "source": { "table": "purchase_request_lines" },
                    "select": ["id", "item", "quantity"],
                    "filters": [ { "column": "request_id", "operator": "equals", "bind": "P11_ID" } ] })
        );
        assert_eq!(
            generated["source"]["order_by"],
            json!([ { "column": "id" } ])
        );
        // Without a detail table, the key stays out of the form.
        let plain = crud_pages(&new_app(), &request(&requests(), &lookups)).unwrap();
        let def = crate::validate(&plain.definition).unwrap().definition;
        let form = def.page("purchase_requests_form").unwrap();
        assert_eq!(form.regions.len(), 1);
        assert!(form.regions[0].items.iter().all(|i| i.name != "id"));
    }

    #[test]
    fn refuses_a_detail_table_it_cannot_link() {
        let master = requests();
        let unrelated = departments();
        assert_eq!(
            crud_pages(
                &new_app(),
                &CrudRequest {
                    detail: Some(&unrelated),
                    ..request(&master, &[])
                },
            ),
            Err(GenerateError::DetailNotLinked {
                detail: "departments".into(),
                master: "purchase_requests".into(),
                key: "id".into(),
            })
        );
        let mut twice = lines();
        twice.columns.push(ColumnShape {
            references: Some(("public".into(), "purchase_requests".into(), "id".into())),
            ..col("replaces_request_id", "bigint")
        });
        let err = crud_pages(
            &new_app(),
            &CrudRequest {
                detail: Some(&twice),
                ..request(&master, &[])
            },
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("request_id, replaces_request_id"),
            "{err}"
        );
        let mut bare = lines();
        bare.columns
            .retain(|c| c.primary_key || c.name == "request_id");
        assert_eq!(
            crud_pages(
                &new_app(),
                &CrudRequest {
                    detail: Some(&bare),
                    ..request(&master, &[])
                },
            ),
            Err(GenerateError::DetailEmpty("purchase_request_lines".into()))
        );
    }

    #[test]
    fn generates_a_valid_purchase_request_style_application() {
        let lookups = [departments()];
        let out = crud_pages(&new_app(), &request(&requests(), &lookups)).unwrap();
        let valid = crate::validate(&out.definition).unwrap();
        let def = &valid.definition;
        assert_eq!(
            (out.report_page.as_str(), out.form_page.as_str()),
            ("purchase_requests_list", "purchase_requests_form")
        );
        assert_eq!(
            def.datasources["primary"].connection_secret,
            "RUSTAPEX_DB_PRIMARY"
        );

        let list = def.page("purchase_requests_list").unwrap();
        assert_eq!(
            (list.page_number, list.path.as_str(), list.name.as_str()),
            (10, "/purchase-requests", "Purchase Requests")
        );
        let report = &list.regions[0];
        let source = report.table_source().unwrap();
        assert_eq!(source.primary_key.as_deref(), Some("id"));
        assert_eq!(source.columns.len(), 7);
        assert!(!source.columns.contains(&"id".to_owned()));
        // Newest first, by a column the report shows: the runtime sorts only by those.
        let order: Vec<_> = source
            .order_by
            .iter()
            .map(|o| (o.column.as_str(), o.direction))
            .collect();
        assert_eq!(
            order,
            [("created_at", Some(crate::model::SortDirection::Desc))]
        );
        assert_eq!(
            report.row_link.as_ref().unwrap().page,
            "purchase_requests_form"
        );
        assert_eq!(
            report.buttons[0].target_page.as_deref(),
            Some("purchase_requests_form")
        );

        let form = def.page("purchase_requests_form").unwrap();
        assert_eq!(
            (form.page_number, form.path.as_str()),
            (11, "/purchase-requests/edit")
        );
        let region = &form.regions[0];
        use crate::model::ItemType as T;
        let kinds: Vec<_> = region
            .items
            .iter()
            .map(|i| {
                (
                    i.name.as_str(),
                    i.kind,
                    i.required == Some(true),
                    i.read_only == Some(true),
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ("request_number", T::Text, false, false),
                ("request_date", T::Date, false, false),
                ("department", T::Lov, true, false),
                ("description", T::Text, true, false),
                ("amount", T::Number, true, false),
                ("status", T::Text, false, false),
                ("created_at", T::DisplayOnly, false, true),
            ]
        );
        let lov = serde_json::to_value(region.items[2].lov.as_ref().unwrap()).unwrap();
        assert_eq!(
            lov,
            json!({ "datasource": "primary", "table": "departments", "value_column": "code", "label_column": "name" })
        );
        let buttons: Vec<_> = region.buttons.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(buttons, ["SAVE", "DELETE", "CANCEL"]);

        let menu = def.application.navigation.as_ref().unwrap();
        assert_eq!(menu.items.len(), 1);
        assert_eq!(menu.items[0].page, "purchase_requests_list");
        assert!(out.skipped.is_empty());
    }

    #[test]
    fn avoids_ids_numbers_and_paths_already_taken() {
        let lookups = [departments()];
        let once = crud_pages(&new_app(), &request(&requests(), &lookups)).unwrap();
        // The same table again, into the same application.
        let twice = crud_pages(&once.definition, &request(&requests(), &lookups)).unwrap();
        let def = crate::validate(&twice.definition).unwrap().definition;
        assert_eq!(twice.report_page, "purchase_requests_list_2");
        let list = def.page("purchase_requests_list_2").unwrap();
        assert_eq!(
            (list.page_number, list.path.as_str()),
            (20, "/purchase-requests-2")
        );
        assert_eq!(list.regions[0].id, "purchase_requests_report_2");
        let form = def.page("purchase_requests_form_2").unwrap();
        assert_eq!(form.path, "/purchase-requests-2/edit");
        assert_eq!(def.application.navigation.unwrap().items.len(), 2);
    }

    #[test]
    fn uses_the_declared_datasource_and_names_a_schema_other_than_public() {
        let mut app = new_app();
        app["datasources"] =
            json!({ "sales": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_SALES" } });
        let mut table = requests();
        table.schema = "sales".to_owned();
        let req = CrudRequest {
            datasource: "sales",
            connection_secret: None,
            table: &table,
            lookups: &[],
            detail: None,
        };
        let out = crud_pages(&app, &req).unwrap();
        let def = crate::validate(&out.definition).unwrap().definition;
        let form = def.page(&out.form_page).unwrap();
        assert_eq!(
            form.regions[0].table_source().unwrap().schema.as_deref(),
            Some("sales")
        );
        // No lookup table was given, so the foreign key is a plain text item.
        let department = form.regions[0]
            .items
            .iter()
            .find(|i| i.name == "department")
            .unwrap();
        assert_eq!(department.kind, crate::model::ItemType::Text);
        assert!(department.lov.is_none());
    }

    #[test]
    fn maps_column_types_and_skips_what_no_item_edits() {
        let table = TableShape {
            schema: "public".to_owned(),
            name: "_tasks".to_owned(),
            columns: vec![
                ColumnShape {
                    primary_key: true,
                    ..col("id", "uuid")
                },
                col("notes", "text"),
                col("done", "boolean"),
                ColumnShape {
                    nullable: true,
                    ..col("due", "date")
                },
                ColumnShape {
                    generated: true,
                    ..col("score", "integer")
                },
                col("payload", "jsonb"),
                col("Weird", "text"),
            ],
        };
        let out = crud_pages(&new_app(), &request(&table, &[])).unwrap();
        let def = crate::validate(&out.definition).unwrap().definition;
        assert_eq!(out.report_page, "tasks_list");
        let items = &def.page("tasks_form").unwrap().regions[0].items;
        let kinds: Vec<_> = items
            .iter()
            .map(|i| (i.name.as_str(), i.kind, i.required))
            .collect();
        use crate::model::ItemType as T;
        assert_eq!(
            kinds,
            [
                ("notes", T::Textarea, Some(true)),
                ("done", T::Checkbox, None),
                ("due", T::Date, None),
                ("score", T::DisplayOnly, None),
            ]
        );
        assert_eq!(
            out.skipped,
            [
                "payload: no item edits type `jsonb`",
                "Weird: not a plain lowercase column name"
            ]
        );
        assert_eq!(def.page("tasks_list").unwrap().path, "/tasks");
        let source = def.page("tasks_list").unwrap().regions[0]
            .table_source()
            .unwrap();
        let order: Vec<_> = source.order_by.iter().map(|o| o.column.as_str()).collect();
        assert_eq!(order, ["due"]);
    }

    #[test]
    fn sorts_only_by_columns_the_report_shows() {
        // No date or timestamp to sort by: the primary key, which the report does not show,
        // must not become the sort column (the runtime refuses it); it only breaks ties.
        let table = TableShape {
            schema: "public".to_owned(),
            name: "tags".to_owned(),
            columns: vec![
                ColumnShape {
                    primary_key: true,
                    ..col("id", "bigint")
                },
                col("label", "text"),
            ],
        };
        let out = crud_pages(&new_app(), &request(&table, &[])).unwrap();
        let def = crate::validate(&out.definition).unwrap().definition;
        let source = def.page("tags_list").unwrap().regions[0]
            .table_source()
            .unwrap();
        assert_eq!(source.columns, ["label"]);
        assert!(source.order_by.is_empty());
        assert_eq!(source.primary_key.as_deref(), Some("id"));
    }

    #[test]
    fn refuses_tables_a_form_cannot_open() {
        let no_key = TableShape {
            schema: "public".into(),
            name: "log".into(),
            columns: vec![col("line", "text")],
        };
        assert_eq!(
            crud_pages(&new_app(), &request(&no_key, &[])),
            Err(GenerateError::NoPrimaryKey("log".into()))
        );

        let two_keys = TableShape {
            columns: vec![
                ColumnShape {
                    primary_key: true,
                    ..col("a", "integer")
                },
                ColumnShape {
                    primary_key: true,
                    ..col("b", "integer")
                },
            ],
            ..no_key.clone()
        };
        let refused = crud_pages(&new_app(), &request(&two_keys, &[]));
        assert_eq!(
            refused,
            Err(GenerateError::CompositePrimaryKey("log".into()))
        );
        // The message says why (#134): forms open a row by one key column.
        assert!(
            refused
                .unwrap_err()
                .to_string()
                .contains("forms open a row by one key column")
        );

        let only_key = TableShape {
            columns: vec![
                ColumnShape {
                    primary_key: true,
                    ..col("id", "integer")
                },
                col("blob", "bytea"),
            ],
            ..no_key.clone()
        };
        assert_eq!(
            crud_pages(&new_app(), &request(&only_key, &[])),
            Err(GenerateError::NoEditableColumns("log".into()))
        );

        // Names that cannot appear in metadata are refused, not quoted.
        let quoted = TableShape {
            name: "Orders".into(),
            ..requests()
        };
        assert_eq!(
            crud_pages(&new_app(), &request(&quoted, &[])),
            Err(GenerateError::InvalidName("Orders".into()))
        );
        let injected = TableShape {
            schema: "public; drop".into(),
            ..requests()
        };
        assert!(matches!(
            crud_pages(&new_app(), &request(&injected, &[])),
            Err(GenerateError::InvalidName(_))
        ));
    }

    #[test]
    fn refuses_an_unknown_datasource_without_a_secret_and_a_bad_document() {
        let table = requests();
        let req = CrudRequest {
            datasource: "primary",
            connection_secret: None,
            table: &table,
            lookups: &[],
            detail: None,
        };
        assert_eq!(
            crud_pages(&new_app(), &req),
            Err(GenerateError::UnknownDatasource("primary".into()))
        );
        assert_eq!(
            crud_pages(&json!([]), &request(&requests(), &[])),
            Err(GenerateError::NotADefinition)
        );
        assert_eq!(
            crud_pages(&json!({ "application": {} }), &request(&requests(), &[])),
            Err(GenerateError::NotADefinition)
        );
    }

    #[test]
    fn a_secret_outside_the_application_prefix_does_not_validate() {
        let table = requests();
        let req = CrudRequest {
            connection_secret: Some("DATABASE_URL"),
            ..request(&table, &[])
        };
        let out = crud_pages(&new_app(), &req).unwrap();
        let err = crate::validate(&out.definition).unwrap_err();
        assert!(
            err.to_string().contains("connection_secret")
                || format!("{err:?}").contains("connection_secret")
        );
    }

    #[test]
    fn runs_out_of_page_numbers_cleanly() {
        let mut app = new_app();
        app["pages"][0]["page_number"] = json!(99_995);
        assert_eq!(
            crud_pages(&app, &request(&requests(), &[])),
            Err(GenerateError::NoPageNumber)
        );
    }
}
