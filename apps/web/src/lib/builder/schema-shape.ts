/**
 * The shape of the generated `SCHEMA_SHAPES` (scripts/gen-schema-enums.mjs): a small,
 * typed summary of the metadata JSON Schema, enough to build and check editors for it.
 */

export type PropertySpec =
  | (Common & { type: "string"; format?: string; pattern?: string; minLength?: number; maxLength?: number })
  | (Common & { type: "integer" | "number"; minimum?: number; maximum?: number })
  | (Common & { type: "boolean" })
  | (Common & { type: "enum"; enum: readonly (string | number)[] })
  /** One of several JSON types, e.g. an item default (string, number, boolean or null). */
  | (Common & { type: "scalar"; types: readonly string[] })
  | (Common & { type: "object"; shape?: string; variants?: readonly string[] })
  /** A schema construct the inspector shows but does not edit. */
  | (Common & { type: "other" })
  | (Common & {
      type: "array";
      shape?: string;
      element?: PropertySpec;
      minItems?: number;
      uniqueItems?: boolean;
    });

interface Common {
  required: boolean;
  description?: string;
  default?: unknown;
}

export interface SchemaShape {
  properties: Record<string, PropertySpec>;
  required: string[];
  /** "When `property` is one of `values`, `required` must be present." */
  when: { property: string; values: readonly unknown[]; required: string[] }[];
}
