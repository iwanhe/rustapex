/* Generated from schema/metadata/v1/application.schema.json by npm run gen:types. Do not edit. */

import type { SchemaShape } from "./builder/schema-shape";

/**
 * The properties of each Page Designer component and of the objects inside them, as the
 * schema defines them: type, enum, pattern, length and range limits, whether required, and
 * the `if`/`then` rules that make a property required. Inline objects are named
 * `parent.property`; alternatives (`oneOf`) are numbered.
 */
export const SCHEMA_SHAPES: Record<string, SchemaShape> = {
  "authorization": {
    "properties": {
      "roles": {
        "required": true,
        "type": "array",
        "element": {
          "required": true,
          "type": "string",
          "format": "role_name",
          "pattern": "^[A-Z][A-Z0-9_]*$",
          "maxLength": 63
        },
        "minItems": 1,
        "uniqueItems": true
      }
    },
    "required": [
      "roles"
    ],
    "when": []
  },
  "button": {
    "properties": {
      "name": {
        "required": true,
        "type": "string",
        "pattern": "^[A-Z][A-Z0-9_]*$",
        "maxLength": 63
      },
      "label": {
        "required": false,
        "type": "string",
        "format": "label",
        "minLength": 1,
        "maxLength": 200
      },
      "action": {
        "required": true,
        "type": "enum",
        "enum": [
          "save",
          "submit",
          "delete",
          "cancel",
          "navigate"
        ]
      },
      "target_page": {
        "required": false,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "style": {
        "required": false,
        "default": "secondary",
        "type": "enum",
        "enum": [
          "primary",
          "secondary",
          "danger"
        ]
      },
      "authorization": {
        "required": false,
        "description": "Roles allowed to access the object. Enforced server-side; hiding in the UI is not security.",
        "type": "object",
        "shape": "authorization"
      }
    },
    "required": [
      "name",
      "action"
    ],
    "when": [
      {
        "property": "action",
        "values": [
          "navigate"
        ],
        "required": [
          "target_page"
        ]
      }
    ]
  },
  "dynamic_action": {
    "properties": {
      "id": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "event": {
        "required": true,
        "type": "enum",
        "enum": [
          "click",
          "change",
          "submit",
          "load",
          "before_save"
        ]
      },
      "target": {
        "required": false,
        "description": "Item name or region id the event is bound to. Omit for page-level events such as load.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "condition": {
        "required": false,
        "type": "object",
        "shape": "dynamic_action.condition"
      },
      "execute": {
        "required": true,
        "type": "array",
        "shape": "dynamic_action.execute[]",
        "minItems": 1
      }
    },
    "required": [
      "id",
      "event",
      "execute"
    ],
    "when": []
  },
  "dynamic_action.condition": {
    "properties": {
      "operator": {
        "required": true,
        "type": "enum",
        "enum": [
          "equals",
          "not_equals",
          "greater_than",
          "less_than",
          "is_null",
          "is_not_null"
        ]
      },
      "value": {
        "required": false,
        "type": "scalar",
        "types": [
          "string",
          "number",
          "boolean"
        ]
      }
    },
    "required": [
      "operator"
    ],
    "when": []
  },
  "dynamic_action.execute[]": {
    "properties": {
      "type": {
        "required": true,
        "type": "enum",
        "enum": [
          "show",
          "hide",
          "set_value",
          "enable",
          "disable",
          "refresh",
          "navigate",
          "submit",
          "alert",
          "execute_query",
          "plugin"
        ]
      },
      "target": {
        "required": false,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "value": {
        "required": false,
        "type": "scalar",
        "types": [
          "string",
          "number",
          "boolean",
          "null"
        ]
      },
      "plugin": {
        "required": false,
        "description": "Step `plugin` (schema 1.7): the id of an installed action plugin.",
        "type": "string",
        "format": "plugin_id",
        "pattern": "^[a-z][a-z0-9_]*(\\.[a-z][a-z0-9_]*)*$",
        "maxLength": 100
      },
      "action": {
        "required": false,
        "description": "Step `plugin` (schema 1.7): the plugin action, as its manifest names it.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "inputs": {
        "required": false,
        "description": "Step `plugin` (schema 1.7): the action's inputs by name, each a page item (`bind`) or a constant (`value`).",
        "type": "object",
        "shape": "dynamic_action.execute[].inputs"
      }
    },
    "required": [
      "type"
    ],
    "when": []
  },
  "dynamic_action.execute[].inputs": {
    "properties": {},
    "required": [],
    "when": []
  },
  "item": {
    "properties": {
      "name": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "type": {
        "required": true,
        "type": "enum",
        "enum": [
          "text",
          "textarea",
          "number",
          "date",
          "checkbox",
          "select",
          "hidden",
          "display_only",
          "lov",
          "file"
        ]
      },
      "label": {
        "required": false,
        "type": "string",
        "format": "label",
        "minLength": 1,
        "maxLength": 200
      },
      "source": {
        "required": false,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "default": {
        "required": false,
        "type": "scalar",
        "types": [
          "string",
          "number",
          "boolean",
          "null"
        ]
      },
      "required": {
        "required": false,
        "default": false,
        "type": "boolean"
      },
      "read_only": {
        "required": false,
        "default": false,
        "type": "boolean"
      },
      "hidden": {
        "required": false,
        "default": false,
        "type": "boolean"
      },
      "format_mask": {
        "required": false,
        "type": "string",
        "maxLength": 64
      },
      "help_text": {
        "required": false,
        "description": "Plain text. Always output-encoded by the renderer; HTML is never interpreted.",
        "type": "string",
        "format": "plain_text",
        "maxLength": 4000
      },
      "css_class": {
        "required": false,
        "type": "string",
        "pattern": "^[A-Za-z0-9_ -]*$",
        "maxLength": 200
      },
      "lov": {
        "required": false,
        "type": "object",
        "variants": [
          "lov.0",
          "lov.1",
          "lov.2"
        ]
      },
      "file": {
        "required": false,
        "description": "File items only (schema 1.5, E06-015): what may be uploaded. The item's column stores a reference to the stored file, never its content.",
        "type": "object",
        "shape": "item.file"
      },
      "authorization": {
        "required": false,
        "description": "Roles allowed to access the object. Enforced server-side; hiding in the UI is not security.",
        "type": "object",
        "shape": "authorization"
      }
    },
    "required": [
      "name",
      "type"
    ],
    "when": []
  },
  "item.file": {
    "properties": {
      "max_size_mb": {
        "required": false,
        "description": "Largest file in MiB; the server's RUSTAPEX_UPLOAD_MAX_BYTES is the upper bound.",
        "type": "integer",
        "minimum": 1,
        "maximum": 1024
      },
      "accept": {
        "required": false,
        "description": "Allowed types as MIME types (`application/pdf`, `image/*`), checked against the file's content, not its name. Default: PDF, PNG, JPEG, GIF, WebP, plain text, CSV and office documents.",
        "type": "array",
        "element": {
          "required": true,
          "type": "string",
          "pattern": "^[a-z]+/([a-z0-9][a-z0-9.+-]*|\\*)$",
          "maxLength": 100
        },
        "minItems": 1,
        "uniqueItems": true
      }
    },
    "required": [],
    "when": []
  },
  "lov.0": {
    "properties": {
      "static": {
        "required": true,
        "type": "array",
        "shape": "lov.0.static[]",
        "minItems": 1
      }
    },
    "required": [
      "static"
    ],
    "when": []
  },
  "lov.0.static[]": {
    "properties": {
      "value": {
        "required": true,
        "type": "scalar",
        "types": [
          "string",
          "number"
        ]
      },
      "label": {
        "required": true,
        "type": "string",
        "format": "label",
        "minLength": 1,
        "maxLength": 200
      }
    },
    "required": [
      "value",
      "label"
    ],
    "when": []
  },
  "lov.1": {
    "properties": {
      "datasource": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "table": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "value_column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "label_column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "parents": {
        "required": false,
        "description": "Cascading list: only rows whose `column` equals the current value of `item` (an item on the same page). The list is empty while a parent has no value.",
        "type": "array",
        "shape": "lov.1.parents[]"
      }
    },
    "required": [
      "datasource",
      "table",
      "value_column",
      "label_column"
    ],
    "when": []
  },
  "lov.1.parents[]": {
    "properties": {
      "item": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      }
    },
    "required": [
      "item",
      "column"
    ],
    "when": []
  },
  "lov.2": {
    "properties": {
      "datasource": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "query": {
        "required": true,
        "type": "object",
        "variants": [
          "sql_query",
          "query_builder"
        ]
      }
    },
    "required": [
      "datasource",
      "query"
    ],
    "when": []
  },
  "query_builder": {
    "properties": {
      "type": {
        "required": true,
        "type": "enum",
        "enum": [
          "query_builder"
        ]
      },
      "source": {
        "required": true,
        "type": "object",
        "shape": "query_builder.source"
      },
      "select": {
        "required": true,
        "description": "Columns read. With `aggregates` or `group_by` (schema 1.6), every selected column must be grouped; it may be empty when only aggregates are read.",
        "type": "array",
        "element": {
          "required": true,
          "description": "Database column or table name (unquoted identifier).",
          "type": "string",
          "format": "column_name",
          "pattern": "^[a-z_][a-z0-9_]*$",
          "maxLength": 63
        },
        "uniqueItems": true
      },
      "filters": {
        "required": false,
        "description": "Conditions combined with AND.",
        "type": "array",
        "shape": "query_filter"
      },
      "group_by": {
        "required": false,
        "description": "Columns the rows are grouped by (schema 1.6).",
        "type": "array",
        "element": {
          "required": true,
          "description": "Database column or table name (unquoted identifier).",
          "type": "string",
          "format": "column_name",
          "pattern": "^[a-z_][a-z0-9_]*$",
          "maxLength": 63
        },
        "uniqueItems": true
      },
      "aggregates": {
        "required": false,
        "description": "Aggregated output columns (schema 1.6), after the selected ones; at most 10.",
        "type": "array",
        "shape": "query_builder.aggregates[]"
      }
    },
    "required": [
      "type",
      "source",
      "select"
    ],
    "when": []
  },
  "query_builder.aggregates[]": {
    "properties": {
      "function": {
        "required": true,
        "type": "enum",
        "enum": [
          "count",
          "sum",
          "avg",
          "min",
          "max"
        ]
      },
      "column": {
        "required": false,
        "description": "The column aggregated; `count` without one counts rows.",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "as": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      }
    },
    "required": [
      "function",
      "as"
    ],
    "when": []
  },
  "query_builder.source": {
    "properties": {
      "schema": {
        "required": false,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "table": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      }
    },
    "required": [
      "table"
    ],
    "when": []
  },
  "query_filter": {
    "properties": {
      "column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "operator": {
        "required": true,
        "type": "enum",
        "enum": [
          "equals",
          "not_equals",
          "greater_than",
          "greater_than_or_equal",
          "less_than",
          "less_than_or_equal",
          "contains",
          "is_null",
          "is_not_null"
        ]
      },
      "bind": {
        "required": false,
        "description": "Qualified page item name used as a bind variable, e.g. P10_DEPARTMENT for item `department` on page 10, APP_USER for the signed-in user's name, or in a REST endpoint (schema 1.4) one of its parameters, e.g. department.",
        "type": "string",
        "format": "bind_name",
        "pattern": "^(P[1-9][0-9]*_[A-Z][A-Z0-9_]*|APP_USER|[a-z][a-z0-9_]*)$",
        "maxLength": 80
      },
      "value": {
        "required": false,
        "type": "scalar",
        "types": [
          "string",
          "number",
          "boolean"
        ]
      }
    },
    "required": [
      "column",
      "operator"
    ],
    "when": []
  },
  "query_source": {
    "properties": {
      "datasource": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "query": {
        "required": true,
        "type": "object",
        "variants": [
          "sql_query",
          "query_builder"
        ]
      },
      "primary_key": {
        "required": false,
        "description": "Output column that identifies a row (needed for `row_link`).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "order_by": {
        "required": false,
        "type": "array",
        "shape": "query_source.order_by[]"
      },
      "page_size": {
        "required": false,
        "type": "integer",
        "minimum": 1,
        "maximum": 1000
      }
    },
    "required": [
      "datasource",
      "query"
    ],
    "when": []
  },
  "query_source.order_by[]": {
    "properties": {
      "column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "direction": {
        "required": false,
        "default": "asc",
        "type": "enum",
        "enum": [
          "asc",
          "desc"
        ]
      }
    },
    "required": [
      "column"
    ],
    "when": []
  },
  "region": {
    "properties": {
      "id": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "type": {
        "required": true,
        "description": "Allowlisted component type. Unknown types are rejected.",
        "type": "enum",
        "enum": [
          "container",
          "region",
          "form",
          "report",
          "interactive_report",
          "breadcrumb",
          "alert",
          "workflow_history",
          "editable_grid",
          "chart",
          "kpi",
          "cards",
          "tabs",
          "modal"
        ]
      },
      "title": {
        "required": false,
        "type": "string",
        "format": "label",
        "minLength": 1,
        "maxLength": 200
      },
      "text": {
        "required": false,
        "description": "Plain text. Always output-encoded by the renderer; HTML is never interpreted.",
        "type": "string",
        "format": "plain_text",
        "maxLength": 4000
      },
      "variant": {
        "required": false,
        "type": "enum",
        "enum": [
          "info",
          "success",
          "warning",
          "danger"
        ]
      },
      "column": {
        "required": false,
        "type": "integer",
        "minimum": 1,
        "maximum": 3
      },
      "source": {
        "required": false,
        "description": "Where the region's rows come from: a table (forms and reports) or a query (reports only, schema 1.1).",
        "type": "object",
        "variants": [
          "query_source",
          "table_source"
        ]
      },
      "authorization": {
        "required": false,
        "description": "Roles allowed to access the object. Enforced server-side; hiding in the UI is not security.",
        "type": "object",
        "shape": "authorization"
      },
      "workflow": {
        "required": false,
        "description": "Workflow history regions only (schema 1.2): the workflow whose approval trail the region shows for the record the page's form region opened.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "row_link": {
        "required": false,
        "description": "Report regions only: links every row to a page with a form region, which opens the row's record (the row's primary key is passed as `?key=`).",
        "type": "object",
        "shape": "region.row_link"
      },
      "grid": {
        "required": false,
        "description": "Editable grid regions only (schema 1.5, E06-010): how the grid edits its table. The region's `items` are its columns, each with a `source` column; its `source` is the table.",
        "type": "object",
        "shape": "region.grid"
      },
      "chart": {
        "required": false,
        "description": "Chart regions only (schema 1.6, E06-011): how the rows are drawn. The first rows of the source, in its order, are the points.",
        "type": "object",
        "shape": "region.chart"
      },
      "kpi": {
        "required": false,
        "description": "KPI regions only (schema 1.6, E06-011): one figure from the first row of the source.",
        "type": "object",
        "shape": "region.kpi"
      },
      "cards": {
        "required": false,
        "description": "Cards regions only (schema 1.6, E06-014): each row of the source as a card.",
        "type": "object",
        "shape": "region.cards"
      },
      "modal": {
        "required": false,
        "description": "Modal regions only (schema 1.6, E06-014): the button that opens the dialog with the child regions.",
        "type": "object",
        "shape": "region.modal"
      },
      "items": {
        "required": false,
        "type": "array",
        "shape": "item"
      },
      "buttons": {
        "required": false,
        "type": "array",
        "shape": "button"
      },
      "regions": {
        "required": false,
        "description": "Child regions (only meaningful for containers).",
        "type": "array",
        "shape": "region"
      }
    },
    "required": [
      "id",
      "type"
    ],
    "when": []
  },
  "region.cards": {
    "properties": {
      "title_column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "body_column": {
        "required": false,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "badge_column": {
        "required": false,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "meta_columns": {
        "required": false,
        "description": "At most 4 further columns, shown small.",
        "type": "array",
        "element": {
          "required": true,
          "description": "Database column or table name (unquoted identifier).",
          "type": "string",
          "format": "column_name",
          "pattern": "^[a-z_][a-z0-9_]*$",
          "maxLength": 63
        },
        "uniqueItems": true
      }
    },
    "required": [
      "title_column"
    ],
    "when": []
  },
  "region.chart": {
    "properties": {
      "type": {
        "required": true,
        "type": "enum",
        "enum": [
          "bar",
          "line",
          "pie"
        ]
      },
      "label_column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "value_columns": {
        "required": true,
        "description": "One series per column, at most 5 (a pie chart takes one).",
        "type": "array",
        "element": {
          "required": true,
          "description": "Database column or table name (unquoted identifier).",
          "type": "string",
          "format": "column_name",
          "pattern": "^[a-z_][a-z0-9_]*$",
          "maxLength": 63
        },
        "minItems": 1,
        "uniqueItems": true
      },
      "max_points": {
        "required": false,
        "description": "Most points drawn (default 50).",
        "type": "integer",
        "minimum": 1,
        "maximum": 500
      }
    },
    "required": [
      "type",
      "label_column",
      "value_columns"
    ],
    "when": []
  },
  "region.grid": {
    "properties": {
      "parent_column": {
        "required": false,
        "description": "Master-detail: the grid's rows are those whose column equals the record key of the page's form region, and new rows get that key. Without it the grid edits the table's rows (row policies apply).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "insert": {
        "required": false,
        "description": "Rows can be added (default true).",
        "type": "boolean"
      },
      "update": {
        "required": false,
        "description": "Rows can be changed (default true).",
        "type": "boolean"
      },
      "delete": {
        "required": false,
        "description": "Rows can be deleted (default true).",
        "type": "boolean"
      },
      "max_rows": {
        "required": false,
        "description": "Most rows the grid shows and saves at once (default 100).",
        "type": "integer",
        "minimum": 1,
        "maximum": 1000
      }
    },
    "required": [],
    "when": []
  },
  "region.kpi": {
    "properties": {
      "value_column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "caption_column": {
        "required": false,
        "description": "A column whose value is shown under the figure, e.g. a period.",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "format_mask": {
        "required": false,
        "description": "Number format mask of the figure.",
        "type": "string",
        "maxLength": 50
      }
    },
    "required": [
      "value_column"
    ],
    "when": []
  },
  "region.modal": {
    "properties": {
      "open_label": {
        "required": false,
        "type": "string",
        "format": "label",
        "minLength": 1,
        "maxLength": 200
      }
    },
    "required": [],
    "when": []
  },
  "region.row_link": {
    "properties": {
      "page": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "label": {
        "required": false,
        "type": "string",
        "format": "label",
        "minLength": 1,
        "maxLength": 200
      }
    },
    "required": [
      "page"
    ],
    "when": []
  },
  "sql_query": {
    "properties": {
      "type": {
        "required": true,
        "type": "enum",
        "enum": [
          "sql"
        ]
      },
      "dialect": {
        "required": true,
        "type": "enum",
        "enum": [
          "postgres",
          "oracle"
        ]
      },
      "statement": {
        "required": true,
        "type": "string",
        "minLength": 1,
        "maxLength": 20000
      }
    },
    "required": [
      "type",
      "dialect",
      "statement"
    ],
    "when": []
  },
  "table_source": {
    "properties": {
      "datasource": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "schema": {
        "required": false,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "table": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "primary_key": {
        "required": false,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "columns": {
        "required": false,
        "type": "array",
        "element": {
          "required": true,
          "description": "Database column or table name (unquoted identifier).",
          "type": "string",
          "format": "column_name",
          "pattern": "^[a-z_][a-z0-9_]*$",
          "maxLength": 63
        },
        "uniqueItems": true
      },
      "order_by": {
        "required": false,
        "type": "array",
        "shape": "table_source.order_by[]"
      },
      "page_size": {
        "required": false,
        "type": "integer",
        "minimum": 1,
        "maximum": 1000
      }
    },
    "required": [
      "datasource",
      "table"
    ],
    "when": []
  },
  "table_source.order_by[]": {
    "properties": {
      "column": {
        "required": true,
        "description": "Database column or table name (unquoted identifier).",
        "type": "string",
        "format": "column_name",
        "pattern": "^[a-z_][a-z0-9_]*$",
        "maxLength": 63
      },
      "direction": {
        "required": false,
        "default": "asc",
        "type": "enum",
        "enum": [
          "asc",
          "desc"
        ]
      }
    },
    "required": [
      "column"
    ],
    "when": []
  },
  "validation": {
    "properties": {
      "id": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "type": {
        "required": true,
        "type": "enum",
        "enum": [
          "required",
          "min_length",
          "max_length",
          "greater_than",
          "less_than",
          "range",
          "pattern",
          "email"
        ]
      },
      "item": {
        "required": true,
        "description": "Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.",
        "type": "string",
        "format": "identifier",
        "pattern": "^[a-z][a-z0-9_]*$",
        "maxLength": 63
      },
      "value": {
        "required": false,
        "type": "scalar",
        "types": [
          "string",
          "number"
        ]
      },
      "min": {
        "required": false,
        "type": "number"
      },
      "max": {
        "required": false,
        "type": "number"
      },
      "message": {
        "required": false,
        "description": "Plain text. Always output-encoded by the renderer; HTML is never interpreted.",
        "type": "string",
        "format": "plain_text",
        "maxLength": 4000
      }
    },
    "required": [
      "id",
      "type",
      "item"
    ],
    "when": [
      {
        "property": "type",
        "values": [
          "min_length",
          "max_length",
          "greater_than",
          "less_than",
          "pattern"
        ],
        "required": [
          "value"
        ]
      },
      {
        "property": "type",
        "values": [
          "range"
        ],
        "required": [
          "min",
          "max"
        ]
      }
    ]
  }
};
