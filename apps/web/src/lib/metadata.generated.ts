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
      /**
       * Cascading list: only rows whose `column` equals the current value of `item` (an item on the same page). The list is empty while a parent has no value.
       *
       * @maxItems 4
       */
      parents?:
        | []
        | [
            {
              item: Identifier;
              column: ColumnName;
            }
          ]
        | [
            {
              item: Identifier;
              column: ColumnName;
            },
            {
              item: Identifier;
              column: ColumnName;
            }
          ]
        | [
            {
              item: Identifier;
              column: ColumnName;
            },
            {
              item: Identifier;
              column: ColumnName;
            },
            {
              item: Identifier;
              column: ColumnName;
            }
          ]
        | [
            {
              item: Identifier;
              column: ColumnName;
            },
            {
              item: Identifier;
              column: ColumnName;
            },
            {
              item: Identifier;
              column: ColumnName;
            },
            {
              item: Identifier;
              column: ColumnName;
            }
          ];
    }
  | {
      datasource: Identifier;
      query: Query;
    };
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "query".
 */
export type Query = SqlQuery | QueryBuilder;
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
 * Qualified page item name used as a bind variable, e.g. P10_DEPARTMENT for item `department` on page 10, APP_USER for the signed-in user's name, or in a REST endpoint (schema 1.4) one of its parameters, e.g. department.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "bind_name".
 */
export type BindName = string;
/**
 * Platform user name (lower case).
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "username".
 */
export type Username = string;
/**
 * The next step: a step id, or routes tried in order. Every route but the last has a `when` condition; the last has none and is the default.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow_next".
 */
export type WorkflowNext = Identifier | [WorkflowRoute, ...WorkflowRoute[]];
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "order_by".
 */
export type OrderBy = {
  column: ColumnName;
  direction?: "asc" | "desc";
}[];
/**
 * A colour as `#rrggbb`.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "color".
 */
export type Color = string;
/**
 * Plugin id (schema 1.7): lowercase identifiers joined by dots, e.g. `example.notify`.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "plugin_id".
 */
export type PluginId = string;

/**
 * Metadata schema v1.7 (1.0 to 1.6 documents remain valid). An application definition is the single source of truth for a RustAPEX application. It is declarative only: no executable code, scripts or raw HTML are accepted.
 */
export interface RustAPEXApplicationDefinition {
  /**
   * Version of this metadata schema the document conforms to. 1.1 adds query sources, 1.2 adds workflows, 1.3 adds row policies and user attributes, 1.4 adds the REST API, 1.5 adds editable grids and file items, 1.6 adds charts, KPIs, cards, tabs, modals, aggregate queries and themes, 1.7 adds plugin steps in dynamic actions; every older document is also valid in a newer version.
   */
  schema_version: "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "1.7";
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
  /**
   * Declarative approval workflows (schema 1.2). A workflow moves one row of a table (its subject) through approval steps to a terminal step. No code: approvers, routes and conditions are data.
   */
  workflows?: Workflow[];
  /**
   * Row-level access policies (schema 1.3). A policy limits which rows of a table a viewer can read, create, change, delete or submit, in every region, form, list of values, query and workflow action of the application. Enforced on the server.
   */
  row_policies?: RowPolicy[];
  rest_api?: RestApi;
  /**
   * Themes (schema 1.6, E12-002), at most 20: colour, typography and radius tokens, chosen with `application.settings.theme`. Tokens only: no CSS is accepted. Colour pairs must pass WCAG AA contrast (checked on validation).
   */
  themes?: Theme[];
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
    /**
     * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
     */
    theme?: string;
    timezone?: string;
    locale?: string;
  };
  security?: {
    authentication?: boolean;
    roles?: RoleName[];
    /**
     * Names of the attributes administrators give the application's users (schema 1.3), e.g. `department`. Row policies compare columns with them.
     *
     * @maxItems 20
     */
    user_attributes?:
      | []
      | [Identifier]
      | [Identifier, Identifier]
      | [Identifier, Identifier, Identifier]
      | [Identifier, Identifier, Identifier, Identifier]
      | [Identifier, Identifier, Identifier, Identifier, Identifier]
      | [Identifier, Identifier, Identifier, Identifier, Identifier, Identifier]
      | [Identifier, Identifier, Identifier, Identifier, Identifier, Identifier, Identifier]
      | [Identifier, Identifier, Identifier, Identifier, Identifier, Identifier, Identifier, Identifier]
      | [Identifier, Identifier, Identifier, Identifier, Identifier, Identifier, Identifier, Identifier, Identifier]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ]
      | [
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier,
          Identifier
        ];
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
  type:
    | "container"
    | "region"
    | "form"
    | "report"
    | "interactive_report"
    | "breadcrumb"
    | "alert"
    | "workflow_history"
    | "editable_grid"
    | "chart"
    | "kpi"
    | "cards"
    | "tabs"
    | "modal";
  title?: Label;
  text?: PlainText;
  variant?: "info" | "success" | "warning" | "danger";
  column?: number;
  /**
   * Where the region's rows come from: a table (forms and reports) or a query (reports only, schema 1.1).
   */
  source?: TableSource | QuerySource;
  authorization?: Authorization;
  /**
   * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
   */
  workflow?: string;
  /**
   * Report regions only: links every row to a page with a form region, which opens the row's record (the row's primary key is passed as `?key=`).
   */
  row_link?: {
    page: Identifier;
    label?: Label;
  };
  /**
   * Editable grid regions only (schema 1.5, E06-010): how the grid edits its table. The region's `items` are its columns, each with a `source` column; its `source` is the table.
   */
  grid?: {
    /**
     * Database column or table name (unquoted identifier).
     */
    parent_column?: string;
    /**
     * Rows can be added (default true).
     */
    insert?: boolean;
    /**
     * Rows can be changed (default true).
     */
    update?: boolean;
    /**
     * Rows can be deleted (default true).
     */
    delete?: boolean;
    /**
     * Most rows the grid shows and saves at once (default 100).
     */
    max_rows?: number;
  };
  /**
   * Chart regions only (schema 1.6, E06-011): how the rows are drawn. The first rows of the source, in its order, are the points.
   */
  chart?: {
    type: "bar" | "line" | "pie";
    label_column: ColumnName;
    /**
     * One series per column, at most 5 (a pie chart takes one).
     *
     * @minItems 1
     */
    value_columns: [ColumnName, ...ColumnName[]];
    /**
     * Most points drawn (default 50).
     */
    max_points?: number;
  };
  /**
   * KPI regions only (schema 1.6, E06-011): one figure from the first row of the source.
   */
  kpi?: {
    value_column: ColumnName;
    /**
     * Database column or table name (unquoted identifier).
     */
    caption_column?: string;
    /**
     * Number format mask of the figure.
     */
    format_mask?: string;
  };
  /**
   * Cards regions only (schema 1.6, E06-014): each row of the source as a card.
   */
  cards?: {
    title_column: ColumnName;
    body_column?: ColumnName;
    badge_column?: ColumnName;
    /**
     * At most 4 further columns, shown small.
     */
    meta_columns?: ColumnName[];
  };
  /**
   * Modal regions only (schema 1.6, E06-014): the button that opens the dialog with the child regions.
   */
  modal?: {
    open_label?: Label;
  };
  items?: Item[];
  buttons?: Button[];
  /**
   * Child regions (only meaningful for containers).
   */
  regions?: Region[];
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "item".
 */
export interface Item {
  name: Identifier;
  type: "text" | "textarea" | "number" | "date" | "checkbox" | "select" | "hidden" | "display_only" | "lov" | "file";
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
  /**
   * File items only (schema 1.5, E06-015): what may be uploaded. The item's column stores a reference to the stored file, never its content.
   */
  file?: {
    /**
     * Largest file in MiB; the server's RUSTAPEX_UPLOAD_MAX_BYTES is the upper bound.
     */
    max_size_mb?: number;
    /**
     * Allowed types as MIME types (`application/pdf`, `image/*`), checked against the file's content, not its name. Default: PDF, PNG, JPEG, GIF, WebP, plain text, CSV and office documents.
     *
     * @minItems 1
     */
    accept?: [string, ...string[]];
  };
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
   *
   * Items: One step. `plugin` (schema 1.7) calls an action of an installed plugin after a successful submit; it takes `plugin`, `action` and `inputs` instead of `target` and `value`.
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
        | "execute_query"
        | "plugin";
      target?: Identifier;
      value?: string | number | boolean | null;
      /**
       * Step `plugin` (schema 1.7): the id of an installed action plugin.
       */
      plugin?: string;
      /**
       * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
       */
      action?: string;
      /**
       * Step `plugin` (schema 1.7): the action's inputs by name, each a page item (`bind`) or a constant (`value`).
       */
      inputs?: {
        [k: string]: PluginInput;
      };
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
        | "execute_query"
        | "plugin";
      target?: Identifier;
      value?: string | number | boolean | null;
      /**
       * Step `plugin` (schema 1.7): the id of an installed action plugin.
       */
      plugin?: string;
      /**
       * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
       */
      action?: string;
      /**
       * Step `plugin` (schema 1.7): the action's inputs by name, each a page item (`bind`) or a constant (`value`).
       */
      inputs?: {
        [k: string]: PluginInput;
      };
    }[]
  ];
}
/**
 * One input of a plugin step (schema 1.7): a page item (`bind`, e.g. P10_PHONE, or APP_USER) or a constant (`value`), never both. A bound item is sent only when the plugin was granted `item_values`, `APP_USER` only with `user_identity`.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "plugin_input".
 */
export interface PluginInput {
  bind?: BindName;
  value?: string | number | boolean;
}
/**
 * An approval workflow (E09-001).
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow".
 */
export interface Workflow {
  id: Identifier;
  name: Label;
  description?: PlainText;
  subject: WorkflowSubject;
  /**
   * Where an instance begins and who may start (submit) one.
   */
  start: {
    /**
     * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
     */
    step: string;
    /**
     * Application roles allowed to start the workflow. Omit to allow any signed-in user of the application.
     *
     * @minItems 1
     */
    roles?: [RoleName, ...RoleName[]];
  };
  /**
   * @minItems 2
   */
  steps: [WorkflowStep, WorkflowStep, ...WorkflowStep[]];
  /**
   * Value written to the subject's status_column when an approver returns the request to its initiator.
   */
  return_status?: string;
  /**
   * Value written to the subject's status_column when the initiator cancels a running request.
   */
  cancel_status?: string;
}
/**
 * The table row a workflow instance approves, identified by its primary key.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow_subject".
 */
export interface WorkflowSubject {
  datasource: Identifier;
  schema?: ColumnName;
  table: ColumnName;
  primary_key: ColumnName;
  /**
   * Database column or table name (unquoted identifier).
   */
  status_column?: string;
}
/**
 * An approval step (assignee, on_approve, on_reject) or a terminal step (outcome).
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow_step".
 */
export interface WorkflowStep {
  id: Identifier;
  type: "approval" | "terminal";
  name?: Label;
  /**
   * Value written to the subject's status_column when the instance enters this step.
   */
  status?: string;
  assignee?: WorkflowAssignee;
  on_approve?: WorkflowNext;
  on_reject?: WorkflowNext;
  sla?: WorkflowSla;
  /**
   * Result of a terminal step.
   */
  outcome?: "approved" | "rejected";
}
/**
 * Who may act on an approval step: holders of an application role, named users, or the user named in a column of the subject row.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow_assignee".
 */
export interface WorkflowAssignee {
  role?: RoleName;
  /**
   * @minItems 1
   */
  users?: [Username, ...Username[]];
  column?: ColumnName;
}
/**
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow_route".
 */
export interface WorkflowRoute {
  when?: WorkflowCondition;
  next: Identifier;
}
/**
 * Compares a column of the subject row with a constant, read when the route is taken.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow_condition".
 */
export interface WorkflowCondition {
  column: ColumnName;
  operator: "equals" | "not_equals" | "greater_than" | "less_than" | "is_null" | "is_not_null";
  value?: string | number | boolean;
}
/**
 * Approval steps only (E09-009): the task is due `due_in` after it is created. An overdue task is marked overdue once and, with `escalate_to`, reassigned to that role or those users.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "workflow_sla".
 */
export interface WorkflowSla {
  /**
   * Hours (`48h`) or days (`2d`), at most 365 days.
   */
  due_in: string;
  /**
   * Who takes the task over when it is overdue: holders of an application role or named users.
   */
  escalate_to?: {
    role?: RoleName;
    /**
     * @minItems 1
     */
    users?: [Username, ...Username[]];
  };
}
/**
 * Limits the rows of one table (E07-012). A row is accessible when every condition holds, or when the viewer has one of `bypass_roles`. When several policies name a table, all of them apply. A viewer without a value for an attribute sees no rows.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "row_policy".
 */
export interface RowPolicy {
  id: Identifier;
  description?: PlainText;
  datasource: Identifier;
  /**
   * Database column or table name (unquoted identifier).
   */
  schema?: string;
  table: ColumnName;
  /**
   * Application roles this policy does not limit.
   *
   * @minItems 1
   */
  bypass_roles?: [RoleName, ...RoleName[]];
  /**
   * @minItems 1
   * @maxItems 10
   */
  conditions:
    | [RowCondition]
    | [RowCondition, RowCondition]
    | [RowCondition, RowCondition, RowCondition]
    | [RowCondition, RowCondition, RowCondition, RowCondition]
    | [RowCondition, RowCondition, RowCondition, RowCondition, RowCondition]
    | [RowCondition, RowCondition, RowCondition, RowCondition, RowCondition, RowCondition]
    | [RowCondition, RowCondition, RowCondition, RowCondition, RowCondition, RowCondition, RowCondition]
    | [RowCondition, RowCondition, RowCondition, RowCondition, RowCondition, RowCondition, RowCondition, RowCondition]
    | [
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition
      ]
    | [
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition,
        RowCondition
      ];
}
/**
 * The column must equal one of the viewer's values: of a user attribute, or their user name. Exactly one of `attribute` and `username`. Values are compared as text; a null column never matches.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "row_condition".
 */
export interface RowCondition {
  column: ColumnName;
  /**
   * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
   */
  attribute?: string;
  /**
   * Compare with the signed-in user's name.
   */
  username?: true;
}
/**
 * REST API of the application (schema 1.4, E11-001, E11-002). Nothing is exposed unless it is listed here; every call needs a signed-in user or a personal API token, and the application roles named here.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "rest_api".
 */
export interface RestApi {
  /**
   * @minItems 1
   */
  resources?: [RestResource, ...RestResource[]];
  /**
   * @minItems 1
   */
  endpoints?: [RestEndpoint, ...RestEndpoint[]];
}
/**
 * Generated CRUD endpoints over one table: `/api/v1/rest/{app}/{name}` and `/api/v1/rest/{app}/{name}/{key}`. Row policies apply as in the runtime.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "rest_resource".
 */
export interface RestResource {
  name: Identifier;
  description?: PlainText;
  source: TableSource;
  /**
   * @minItems 1
   */
  operations: ["list" | "get" | "create" | "update" | "delete", ...("list" | "get" | "create" | "update" | "delete")[]];
  /**
   * Listed columns that create and update may not set (the primary key never can).
   */
  read_only_columns?: ColumnName[];
  authorization: Authorization1;
  write_authorization?: Authorization2;
}
/**
 * Declarative table source.
 */
export interface TableSource {
  datasource: Identifier;
  schema?: ColumnName;
  table: ColumnName;
  primary_key?: ColumnName;
  columns?: ColumnName[];
  order_by?: OrderBy;
  page_size?: number;
}
/**
 * Roles allowed to access the object. Enforced server-side; hiding in the UI is not security.
 */
export interface Authorization1 {
  /**
   * @minItems 1
   */
  roles: [RoleName, ...RoleName[]];
}
/**
 * Roles allowed to access the object. Enforced server-side; hiding in the UI is not security.
 */
export interface Authorization2 {
  /**
   * @minItems 1
   */
  roles: [RoleName, ...RoleName[]];
}
/**
 * A custom read-only endpoint over a query (E11-002): `GET /api/v1/rest/{app}/v{version}/{name}`. Its parameters come from the query string and are bound by name (`:department`), never written into the SQL. Several versions of an endpoint can be published side by side.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "rest_endpoint".
 */
export interface RestEndpoint {
  name: Identifier;
  version: number;
  description?: PlainText;
  /**
   * Still served, marked deprecated in the OpenAPI document and with a `Deprecation` header.
   */
  deprecated?: boolean;
  source: QuerySource;
  /**
   * @maxItems 20
   */
  parameters?:
    | []
    | [RestParameter]
    | [RestParameter, RestParameter]
    | [RestParameter, RestParameter, RestParameter]
    | [RestParameter, RestParameter, RestParameter, RestParameter]
    | [RestParameter, RestParameter, RestParameter, RestParameter, RestParameter]
    | [RestParameter, RestParameter, RestParameter, RestParameter, RestParameter, RestParameter]
    | [RestParameter, RestParameter, RestParameter, RestParameter, RestParameter, RestParameter, RestParameter]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ]
    | [
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter,
        RestParameter
      ];
  authorization: Authorization3;
}
/**
 * Read-only query source for report regions (schema 1.1). Values reach the query only as bind variables.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "query_source".
 */
export interface QuerySource {
  datasource: Identifier;
  query: Query;
  /**
   * Database column or table name (unquoted identifier).
   */
  primary_key?: string;
  order_by?: OrderBy;
  page_size?: number;
}
/**
 * A query-string parameter of a custom endpoint, bound as `:name` in its query.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "rest_parameter".
 */
export interface RestParameter {
  name: Identifier;
  type: "string" | "integer" | "number" | "boolean" | "date";
  required?: boolean;
  description?: PlainText;
}
/**
 * Roles allowed to access the object. Enforced server-side; hiding in the UI is not security.
 */
export interface Authorization3 {
  /**
   * @minItems 1
   */
  roles: [RoleName, ...RoleName[]];
}
/**
 * A theme (schema 1.6, E12-002): tokens only, no CSS.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "theme".
 */
export interface Theme {
  id: Identifier;
  name: Label;
  colors: {
    primary: Color;
    /**
     * A colour as `#rrggbb`.
     */
    on_primary: string;
    background: Color;
    /**
     * A colour as `#rrggbb`.
     */
    surface: string;
    text: Color;
    /**
     * A colour as `#rrggbb`.
     */
    muted: string;
    border: Color;
    /**
     * A colour as `#rrggbb`.
     */
    danger: string;
  };
  /**
   * Font family (default: system).
   */
  font?: "system" | "serif" | "monospace";
  /**
   * Corner radius (default: medium).
   */
  radius?: "none" | "small" | "medium" | "large";
}
/**
 * Declarative table source.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "table_source".
 */
export interface TableSource1 {
  datasource: Identifier;
  schema?: ColumnName;
  table: ColumnName;
  primary_key?: ColumnName;
  columns?: ColumnName[];
  order_by?: OrderBy;
  page_size?: number;
}
/**
 * One SELECT statement in an explicit dialect. Parsed and validated: no DDL/DML, no multiple statements, and only `:P<page>_<ITEM>` bind variables that name items on the same page, and `:APP_USER` (the signed-in user's name).
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "sql_query".
 */
export interface SqlQuery {
  type: "sql";
  dialect: "postgres";
  statement: string;
}
/**
 * Portable declarative query, rendered by each database adapter in its own dialect.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "query_builder".
 */
export interface QueryBuilder {
  type: "query_builder";
  source: {
    schema?: ColumnName;
    table: ColumnName;
  };
  /**
   * Columns read. With `aggregates` or `group_by` (schema 1.6), every selected column must be grouped; it may be empty when only aggregates are read.
   */
  select: ColumnName[];
  /**
   * Conditions combined with AND.
   */
  filters?: QueryFilter[];
  /**
   * Columns the rows are grouped by (schema 1.6).
   */
  group_by?: ColumnName[];
  /**
   * Aggregated output columns (schema 1.6), after the selected ones; at most 10.
   */
  aggregates?: {
    function: "count" | "sum" | "avg" | "min" | "max";
    /**
     * Database column or table name (unquoted identifier).
     */
    column?: string;
    as: ColumnName;
  }[];
}
/**
 * `column operator operand`. The operand is a page item (`bind`) or a constant (`value`); both are always bound, never written into the SQL text. `is_null` and `is_not_null` take no operand.
 *
 * This interface was referenced by `RustAPEXApplicationDefinition`'s JSON-Schema
 * via the `definition` "query_filter".
 */
export interface QueryFilter {
  column: ColumnName;
  operator:
    | "equals"
    | "not_equals"
    | "greater_than"
    | "greater_than_or_equal"
    | "less_than"
    | "less_than_or_equal"
    | "contains"
    | "is_null"
    | "is_not_null";
  bind?: BindName;
  value?: string | number | boolean;
}
