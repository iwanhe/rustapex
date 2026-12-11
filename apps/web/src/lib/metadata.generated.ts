/* Generated from schema/metadata/v1/application.schema.json by npm run gen:types. Do not edit. */

/**
 * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "identifier".
 */
export type Identifier = string;
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "label".
 */
export type Label = string;
/**
 * URL-safe identifier: lowercase letters, digits and single hyphens.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "slug".
 */
export type Slug = string;
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "semver".
 */
export type Semver = string;
/**
 * Plain text. Always output-encoded by the renderer; HTML is never interpreted.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "plain_text".
 */
export type PlainText = string;
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "role_name".
 */
export type RoleName = string;
/**
 * Name of an environment variable / secret holding the connection string.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "secret_name".
 */
export type SecretName = string;
/**
 * Database column or table name (unquoted identifier).
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "column_name".
 */
export type ColumnName = string;
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "lov".
 */
export type Lov =
  | {
      /**
       * @minItems 1
       */
      static: [
        {
          value: string | number;
          label: Label;
        },
        ...{
          value: string | number;
          label: Label;
        }[]
      ];
    }
  | {
      datasource: Identifier;
      table: ColumnName;
      value_column: ColumnName;
      label_column: ColumnName;
    };
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "validation".
 */
export type Validation = {
  id: Identifier;
  type: "required" | "min_length" | "max_length" | "greater_than" | "less_than" | "range" | "pattern" | "email";
  item: Identifier;
  value?: string | number;
  min?: number;
  max?: number;
  message?: PlainText;
};

/**
 * Metadata schema v1.0. An application definition is the single source of truth for a RustAPEX application. It is declarative only: no executable code, scripts or raw HTML are accepted.
 */
export interface RustAPEXApplicationDefinition {
  /**
   * Version of this metadata schema the document conforms to.
   */
  schema_version: "1.0";
  application: Application;
  /**
   * Named datasources. Connection details are never stored here, only the name of a secret supplied by the environment.
   */
  datasources?: {
    [k: string]: Datasource;
  };
  /**
   * @minItems 1
   */
  pages: [Page, ...Page[]];
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "application".
 */
export interface Application {
  id: Identifier;
  name: Label;
  slug: Slug;
  version: Semver;
  description?: PlainText;
  /**
   * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
   */
  home_page?: string;
  settings?: {
    theme?: Identifier;
    timezone?: string;
    locale?: string;
  };
  security?: {
    authentication?: boolean;
    roles?: RoleName[];
  };
  navigation?: {
    type?: "side_menu" | "top_menu" | "none";
    items?: {
      label: Label;
      page: Identifier;
      icon?: Identifier;
    }[];
  };
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "datasource".
 */
export interface Datasource {
  type: "postgres";
  connection_secret: SecretName;
  description?: PlainText;
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "page".
 */
export interface Page {
  id: Identifier;
  page_number: number;
  name: Label;
  path: string;
  type?: "dashboard" | "report" | "form" | "detail" | "landing" | "blank" | "wizard" | "modal";
  layout?: {
    type?: "single_column" | "two_column" | "three_column";
  };
  authorization?: Authorization;
  regions?: Region[];
  validations?: Validation[];
  actions?: DynamicAction[];
}
/**
 * Roles allowed to access the object. Enforced server-side; hiding in the UI is not security.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "authorization".
 */
export interface Authorization {
  /**
   * @minItems 1
   */
  roles: [RoleName, ...RoleName[]];
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "region".
 */
export interface Region {
  id: Identifier;
  /**
   * Allowlisted component type. Unknown types are rejected.
   */
  type: "container" | "region" | "form" | "report" | "interactive_report" | "breadcrumb" | "alert";
  title?: Label;
  text?: PlainText;
  variant?: "info" | "success" | "warning" | "danger";
  column?: number;
  source?: TableSource;
  authorization?: Authorization;
  /**
   * Report regions only: links every row to a page with a form region, which opens the row's record (the row's primary key is passed as `?key=`).
   */
  row_link?: {
    page: Identifier;
    label?: Label;
  };
  items?: Item[];
  buttons?: Button[];
  /**
   * Child regions (only meaningful for containers).
   */
  regions?: Region[];
}
/**
 * Declarative table source. SQL text sources arrive in a later schema version together with SQL validation and allowlisting.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "table_source".
 */
export interface TableSource {
  datasource: Identifier;
  schema?: ColumnName;
  table: ColumnName;
  primary_key?: ColumnName;
  columns?: ColumnName[];
  order_by?: {
    column: ColumnName;
    direction?: "asc" | "desc";
  }[];
  page_size?: number;
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "item".
 */
export interface Item {
  name: Identifier;
  type: "text" | "textarea" | "number" | "date" | "checkbox" | "select" | "hidden" | "display_only" | "lov";
  label?: Label;
  source?: ColumnName;
  default?: string | number | boolean | null;
  required?: boolean;
  read_only?: boolean;
  hidden?: boolean;
  format_mask?: string;
  help_text?: PlainText;
  css_class?: string;
  lov?: Lov;
  authorization?: Authorization;
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "button".
 */
export interface Button {
  name: string;
  label?: Label;
  action: "save" | "submit" | "delete" | "cancel" | "navigate";
  target_page?: Identifier;
  style?: "primary" | "secondary" | "danger";
  authorization?: Authorization;
}
/**
 * Declarative event-driven behaviour. Executed by the runtime from an allowlist; no JavaScript.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "dynamic_action".
 */
export interface DynamicAction {
  id: Identifier;
  event: "click" | "change" | "submit" | "load" | "before_save";
  /**
   * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
   */
  target?: string;
  condition?: {
    operator: "equals" | "not_equals" | "greater_than" | "less_than" | "is_null" | "is_not_null";
    value?: string | number | boolean;
  };
  /**
   * @minItems 1
   */
  execute: [
    {
      type:
        | "show"
        | "hide"
        | "set_value"
        | "enable"
        | "disable"
        | "refresh"
        | "navigate"
        | "submit"
        | "alert"
        | "execute_query";
      target?: Identifier;
      value?: string | number | boolean | null;
    },
    ...{
      type:
        | "show"
        | "hide"
        | "set_value"
        | "enable"
        | "disable"
        | "refresh"
        | "navigate"
        | "submit"
        | "alert"
        | "execute_query";
      target?: Identifier;
      value?: string | number | boolean | null;
    }[]
  ];
}
