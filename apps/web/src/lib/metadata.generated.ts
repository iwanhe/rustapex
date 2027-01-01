/* Generated from schema/metadata/v1/application.schema.json by npm run gen:types. Do not edit. */

/**
 * Stable machine identifier: lowercase letters, digits and underscores, starting with a letter.
 */
export type Identifier = string;
export type Label = string;
/**
 * URL-safe identifier: lowercase letters, digits and single hyphens.
 */
export type Slug = string;
export type Semver = string;
/**
 * Plain text. Always output-encoded by the renderer; HTML is never interpreted.
 */
export type PlainText = string;
export type RoleName = string;
/**
 * Name of an environment variable / secret holding the connection string.
 */
export type SecretName = string;
/**
 * Database column or table name (unquoted identifier).
 */
export type ColumnName = string;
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
  /**
   * A list read from a query (schema 1.1): the first selected column is the label, the second the stored value. Bind variables name items on the same page or `:APP_USER`.
   */
  | {
      datasource: Identifier;
      query: Query;
    };
export type Query = SqlQuery | QueryBuilder;
/**
 * Plugin id (schema 1.7): lowercase identifiers joined by dots, e.g. `example.notify`.
 */
export type PluginId = string;
/**
 * Qualified page item name used as a bind variable, e.g. P10_DEPARTMENT for item `department` on page 10, APP_USER for the signed-in user's name, or in a REST endpoint (schema 1.4) one of its parameters, e.g. department.
 */
export type BindName = string;
/**
 * Platform user name (lower case).
 */
export type Username = string;
/**
 * The next step: a step id, or routes tried in order. Every route but the last has a `when` condition; the last has none and is the default.
 */
export type WorkflowNext = Identifier | [WorkflowRoute, ...WorkflowRoute[]];
export type OrderBy = {
  column: ColumnName;
  direction?: "asc" | "desc";
}[];
/**
 * `write` writes one record like a form (roles, row policies, validations and audit, in one transaction): `post` creates it, `put` updates and `delete` deletes the record whose key is the `key` parameter. `workflow` submits a record for approval or cancels its approval (`post`), as the workflow panel does. `enqueue` (schema 1.11, `post`) queues an application job with the endpoint's parameters and answers `202` with the job's id; the job runs as the caller.
 */
export type RestProcess =
  | ({
      type: "write";
      datasource: Identifier;
      schema?: ColumnName;
      table: ColumnName;
      primary_key: ColumnName;
      /**
       * The parameter that holds the record's key (`put` and `delete`).
       */
      key?: Identifier;
      /**
       * Column → where its value comes from (`post` and `put`).
       */
      values?: {
        [k: string]: RestValue;
      };
    } & {
      type: "write";
    })
  | ({
      type: "workflow";
      workflow: Identifier;
      action: "submit" | "cancel";
      /**
       * The parameter that holds the record's key.
       */
      key: Identifier;
      /**
       * The parameter that holds the comment, if any.
       */
      comment?: Identifier;
    } & {
      type: "workflow";
    })
  | ({
      type: "enqueue";
      /**
       * Schema 1.11: the application job to queue.
       */
      job: Identifier;
    } & {
      type: "enqueue";
    });
/**
 * A colour as `#rrggbb`.
 */
export type Color = string;
/**
 * `write` writes one record like a writing endpoint (`create`, or `update` / `delete` the record whose key is the `key` parameter), with the run's roles and row policies, in one transaction with its audit record. `workflow` submits a record for approval or cancels its approval. `plugin` calls an installed action plugin with inputs from parameters or constants.
 */
export type JobProcess =
  | ({
      type: "write";
      operation: "create" | "update" | "delete";
      datasource: Identifier;
      schema?: ColumnName;
      table: ColumnName;
      primary_key: ColumnName;
      /**
       * The parameter that holds the record's key (`update` and `delete`).
       */
      key?: Identifier;
      /**
       * Column → where its value comes from (`create` and `update`); `username: true` writes `job:<id>` in a scheduled run and the caller's user name in a queued one.
       */
      values?: {
        [k: string]: RestValue;
      };
    } & {
      type: "write";
    })
  | ({
      type: "workflow";
      workflow: Identifier;
      action: "submit" | "cancel";
      /**
       * The parameter that holds the record's key.
       */
      key: Identifier;
      /**
       * The parameter that holds the comment, if any.
       */
      comment?: Identifier;
    } & {
      type: "workflow";
    })
  | ({
      type: "plugin";
      plugin: PluginId;
      action: Identifier;
      /**
       * The action's inputs, each a job parameter or a constant. A parameter is sent only when the plugin was granted `item_values`.
       */
      inputs?: {
        [k: string]: JobInput;
      };
    } & {
      type: "plugin";
    });

/**
 * Metadata schema v1.7 (1.0 to 1.6 documents remain valid). An application definition is the single source of truth for a RustAPEX application. It is declarative only: no executable code, scripts or raw HTML are accepted.
 */
export interface RustAPEXApplicationDefinition {
  /**
   * Version of this metadata schema the document conforms to. 1.1 adds query sources, 1.2 adds workflows, 1.3 adds row policies and user attributes, 1.4 adds the REST API, 1.5 adds editable grids and file items, 1.6 adds charts, KPIs, cards, tabs, modals, aggregate queries and themes, 1.7 adds plugin steps in dynamic actions, 1.8 adds read-only Oracle datasources and the `oracle` SQL dialect, 1.9 adds read and write row policies, 1.10 adds writing REST endpoints, 1.11 adds application jobs and the `enqueue` endpoint process; every older document is also valid in a newer version.
   */
  schema_version: "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "1.7" | "1.8" | "1.9" | "1.10" | "1.11";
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
  /**
   * Application jobs (schema 1.11, E02-008), at most 50: background work on a `schedule`, run with the job's `roles`, or queued by a writing endpoint whose process is `enqueue`, run as the caller. Only the published version's jobs run; rolling back to a version without a job stops it.
   *
   * @maxItems 50
   */
  jobs?: Job[];
}
export interface Application {
  id: Identifier;
  name: Label;
  slug: Slug;
  version: Semver;
  description?: PlainText;
  /**
   * Page id opened at the application root. Defaults to the first page.
   */
  home_page?: Identifier;
  settings?: {
    /**
     * The theme the runtime uses: `default`, or (schema 1.6) the id of one of `themes`.
     */
    theme?: Identifier;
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
export interface Datasource {
  /**
   * `oracle` (schema 1.8) is read-only: reports, lists of values, charts, KPIs and cards only.
   */
  type: "postgres" | "oracle";
  connection_secret: SecretName;
  description?: PlainText;
}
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
 */
export interface Authorization {
  /**
   * @minItems 1
   */
  roles: [RoleName, ...RoleName[]];
}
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
   * Workflow history regions only (schema 1.2): the workflow whose approval trail the region shows for the record the page's form region opened.
   */
  workflow?: Identifier;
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
     * Master-detail: the grid's rows are those whose column equals the record key of the page's form region, and new rows get that key. Without it the grid edits the table's rows (row policies apply).
     */
    parent_column?: ColumnName;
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
     * A column whose value is shown under the figure, e.g. a period.
     */
    caption_column?: ColumnName;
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
export interface Button {
  name: string;
  label?: Label;
  action: "save" | "submit" | "delete" | "cancel" | "navigate";
  target_page?: Identifier;
  style?: "primary" | "secondary" | "danger";
  authorization?: Authorization;
}
export interface Validation {
  id: Identifier;
  type: "required" | "min_length" | "max_length" | "greater_than" | "less_than" | "range" | "pattern" | "email";
  item: Identifier;
  value?: string | number;
  min?: number;
  max?: number;
  message?: PlainText;
}
/**
 * Declarative event-driven behaviour. Executed by the runtime from an allowlist; no JavaScript.
 */
export interface DynamicAction {
  id: Identifier;
  event: "click" | "change" | "submit" | "load" | "before_save";
  /**
   * Item name or region id the event is bound to. Omit for page-level events such as load.
   */
  target?: Identifier;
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
      plugin?: PluginId;
      /**
       * Step `plugin` (schema 1.7): the plugin action, as its manifest names it.
       */
      action?: Identifier;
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
      plugin?: PluginId;
      /**
       * Step `plugin` (schema 1.7): the plugin action, as its manifest names it.
       */
      action?: Identifier;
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
 */
export interface PluginInput {
  bind?: BindName;
  value?: string | number | boolean;
}
/**
 * An approval workflow (E09-001).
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
     * Id of the first step; must be an approval step.
     */
    step: Identifier;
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
 */
export interface WorkflowSubject {
  datasource: Identifier;
  schema?: ColumnName;
  table: ColumnName;
  primary_key: ColumnName;
  /**
   * Column the engine sets to a step's `status` when the instance enters that step. Omit to leave the row unchanged.
   */
  status_column?: ColumnName;
}
/**
 * An approval step (assignee, on_approve, on_reject) or a terminal step (outcome).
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
 */
export interface WorkflowAssignee {
  role?: RoleName;
  /**
   * @minItems 1
   */
  users?: [Username, ...Username[]];
  column?: ColumnName;
}
export interface WorkflowRoute {
  when?: WorkflowCondition;
  next: Identifier;
}
/**
 * Compares a column of the subject row with a constant, read when the route is taken.
 */
export interface WorkflowCondition {
  column: ColumnName;
  operator: "equals" | "not_equals" | "greater_than" | "less_than" | "is_null" | "is_not_null";
  value?: string | number | boolean;
}
/**
 * Approval steps only (E09-009): the task is due `due_in` after it is created. An overdue task is marked overdue once and, with `escalate_to`, reassigned to that role or those users.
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
 * Limits the rows of one table (E07-012, E07-015). A row is accessible when every condition holds, or when the viewer has one of `bypass_roles`. When several policies name a table, all of them apply: a viewer reads the rows every read policy admits and changes those that every read and write policy admits. A viewer without a value for an attribute gets no rows.
 */
export interface RowPolicy {
  id: Identifier;
  description?: PlainText;
  datasource: Identifier;
  /**
   * Database schema of the table. Omit to protect every table of this name.
   */
  schema?: ColumnName;
  table: ColumnName;
  /**
   * What the policy limits (schema 1.9). `read`: which rows can be seen, in every region, form, list of values and query. `write`: which of the rows a viewer can read they may create, change, delete, submit or cancel; a write outside is refused with 403 and audited. Omit for both.
   *
   * @minItems 1
   */
  applies_to?: ["read" | "write", ...("read" | "write")[]];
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
 * A test on one column. `in` (the default) and `not_in` compare with exactly one of `attribute`, `username` and `values`; `is_null` and `is_not_null` with none of them. Values are compared as text; a null column matches neither `in` nor `not_in`, and no values admit no rows.
 */
export interface RowCondition {
  column: ColumnName;
  /**
   * Schema 1.9. `in`: equals one of the values. `not_in`: not null and equals none of them. `is_null`, `is_not_null`: compares with nothing.
   */
  operator?: "in" | "not_in" | "is_null" | "is_not_null";
  /**
   * Schema 1.9: fixed values, the same for every viewer, e.g. `["DRAFT"]`.
   *
   * @minItems 1
   * @maxItems 100
   */
  values?: [string, ...string[]];
  /**
   * An attribute declared in `application.security.user_attributes`.
   */
  attribute?: Identifier;
  /**
   * Compare with the signed-in user's name.
   */
  username?: true;
}
/**
 * REST API of the application (schema 1.4, E11-001, E11-002). Nothing is exposed unless it is listed here; every call needs a signed-in user or a personal API token, and the application roles named here.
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
 */
export interface RestResource {
  name: Identifier;
  description?: PlainText;
  /**
   * The table. `primary_key` and `columns` are required: only the listed columns are read, written, sorted and filtered.
   */
  source: TableSource;
  /**
   * @minItems 1
   */
  operations: ["list" | "get" | "create" | "update" | "delete", ...("list" | "get" | "create" | "update" | "delete")[]];
  /**
   * Listed columns that create and update may not set (the primary key never can).
   */
  read_only_columns?: ColumnName[];
  /**
   * Roles that may call the resource's operations.
   */
  authorization: Authorization;
  /**
   * Roles that may create, update and delete, when narrower than `authorization`. Callers need both.
   */
  write_authorization?: Authorization;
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
 * A custom endpoint (E11-002): `GET /api/v1/rest/{app}/v{version}/{name}` over a query, whose parameters come from the query string and are bound by name (`:department`), never written into the SQL. From schema 1.10 (E11-007) a `post`, `put` or `delete` endpoint runs a `process` with parameters from a JSON body, checked like a form submit. Several versions of an endpoint can be published side by side.
 */
export interface RestEndpoint {
  name: Identifier;
  version: number;
  description?: PlainText;
  /**
   * Still served, marked deprecated in the OpenAPI document and with a `Deprecation` header.
   */
  deprecated?: boolean;
  /**
   * Schema 1.10. `get` (the default) reads `source`; `post` creates (or runs a workflow action), `put` updates and `delete` deletes through `process`.
   */
  method?: "get" | "post" | "put" | "delete";
  /**
   * The query of a `get` endpoint. Writing endpoints have none.
   */
  source?: QuerySource;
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
  /**
   * Schema 1.10: checks on the parameters of a writing endpoint, as on a page; `item` names a parameter. A failure answers `422`.
   */
  validations?: Validation[];
  /**
   * Schema 1.10: what a `post`, `put` or `delete` endpoint does.
   */
  process?: RestProcess;
  /**
   * Roles that may call the endpoint.
   */
  authorization: Authorization;
}
/**
 * Read-only query source for report regions (schema 1.1). Values reach the query only as bind variables.
 */
export interface QuerySource {
  datasource: Identifier;
  query: Query;
  /**
   * Output column that identifies a row (needed for `row_link`).
   */
  primary_key?: ColumnName;
  order_by?: OrderBy;
  page_size?: number;
}
/**
 * A parameter of a custom endpoint: from the query string, bound as `:name` in its query, or, for a writing endpoint, a member of its JSON body.
 */
export interface RestParameter {
  name: Identifier;
  type: "string" | "integer" | "number" | "boolean" | "date";
  required?: boolean;
  description?: PlainText;
}
/**
 * Where a written column's value comes from: exactly one of a parameter, a fixed value or the caller's user name.
 */
export interface RestValue {
  parameter?: Identifier;
  value?: string | number | boolean;
  username?: true;
}
/**
 * A theme (schema 1.6, E12-002): tokens only, no CSS.
 */
export interface Theme {
  id: Identifier;
  name: Label;
  colors: {
    primary: Color;
    /**
     * Text on the primary colour.
     */
    on_primary: Color;
    background: Color;
    /**
     * Panels and cards.
     */
    surface: Color;
    text: Color;
    /**
     * Secondary text.
     */
    muted: Color;
    border: Color;
    /**
     * Errors and destructive buttons.
     */
    danger: Color;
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
 * An application job (schema 1.11, ADR-0049).
 */
export interface Job {
  id: Identifier;
  description?: PlainText;
  /**
   * When the job runs: every `every` seconds (60 to 2592000), in slots counted from the Unix epoch, shifted by `offset` seconds. Without a schedule the job runs only when an endpoint queues it.
   */
  schedule?: {
    every: number;
    offset?: number;
  };
  /**
   * The application roles a scheduled run holds: its row policies apply as to a user with these roles and no attributes. A caller who queues the job needs one of them.
   *
   * @minItems 1
   */
  roles: [RoleName, ...RoleName[]];
  /**
   * The job's inputs, passed by name by the endpoint that queues it. A scheduled job requires none.
   *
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
  /**
   * Checks on the parameters before the process runs; `item` names a parameter.
   */
  validations?: Validation[];
  /**
   * Attempts before a failing run is dead: 1 to 10. Default 1 for a scheduled run (the next slot follows), 3 for a queued run.
   */
  max_attempts?: number;
  process: JobProcess;
}
/**
 * One input of a plugin job: a job parameter or a constant, never both.
 */
export interface JobInput {
  parameter?: Identifier;
  value?: string | number | boolean;
}
/**
 * One SELECT statement in an explicit dialect. Parsed and validated: no DDL/DML, no multiple statements, and only `:P<page>_<ITEM>` bind variables that name items on the same page, and `:APP_USER` (the signed-in user's name).
 */
export interface SqlQuery {
  type: "sql";
  dialect: "postgres" | "oracle";
  statement: string;
}
/**
 * Portable declarative query, rendered by each database adapter in its own dialect.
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
     * The column aggregated; `count` without one counts rows.
     */
    column?: ColumnName;
    as: ColumnName;
  }[];
}
/**
 * `column operator operand`. The operand is a page item (`bind`) or a constant (`value`); both are always bound, never written into the SQL text. `is_null` and `is_not_null` take no operand.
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
