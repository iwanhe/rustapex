/* Generated from schema/metadata/v1/application.schema.json by npm run gen:types. Do not edit. */

/**
 * Component types of the metadata schema, by kind: region types, item types, button actions,
 * validation types and dynamic action events.
 */
export const SCHEMA_ENUMS = {
  region: ["container", "region", "form", "report", "interactive_report", "breadcrumb", "alert", "workflow_history", "editable_grid", "chart", "kpi", "cards", "tabs", "modal"],
  item: ["text", "textarea", "number", "date", "checkbox", "select", "hidden", "display_only", "lov", "file"],
  button: ["save", "submit", "delete", "cancel", "navigate"],
  validation: ["required", "min_length", "max_length", "greater_than", "less_than", "range", "pattern", "email"],
  dynamic_action: ["click", "change", "submit", "load", "before_save"],
} as const;
