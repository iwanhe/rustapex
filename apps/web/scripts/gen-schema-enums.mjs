// Writes two files from the metadata JSON Schema, so the Page Designer follows the active
// schema without hand-written copies:
//
// - src/lib/schema-enums.generated.ts: the component type enums, for the palette (E08-004);
// - src/lib/schema-properties.generated.ts: the properties of each component with their
//   types, enums, patterns, lengths, ranges and required rules, for the inspector (E08-007).
//
// Run by `npm run gen:types`; CI fails when either file is out of date.

import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const schemaPath = fileURLToPath(new URL("../../../schema/metadata/v1/application.schema.json", import.meta.url));
const enumsPath = fileURLToPath(new URL("../src/lib/schema-enums.generated.ts", import.meta.url));
const propertiesPath = fileURLToPath(new URL("../src/lib/schema-properties.generated.ts", import.meta.url));

const schema = JSON.parse(readFileSync(schemaPath, "utf8"));
const defs = schema.$defs;
const HEADER = "/* Generated from schema/metadata/v1/application.schema.json by npm run gen:types. Do not edit. */";

// --- enums -------------------------------------------------------------------------------

function enumAt(path) {
  let node = defs;
  for (const key of path) {
    node = node?.[key];
    if (node === undefined) throw new Error(`schema has no ${path.join(".")}`);
  }
  if (!Array.isArray(node.enum)) throw new Error(`${path.join(".")} is not an enum`);
  return node.enum;
}

const enums = {
  region: enumAt(["region", "properties", "type"]),
  item: enumAt(["item", "properties", "type"]),
  button: enumAt(["button", "properties", "action"]),
  validation: enumAt(["validation", "properties", "type"]),
  dynamic_action: enumAt(["dynamic_action", "properties", "event"]),
};

const enumBody = Object.entries(enums)
  .map(([key, values]) => `  ${key}: [${values.map((v) => JSON.stringify(v)).join(", ")}],`)
  .join("\n");

writeFileSync(
  enumsPath,
  `${HEADER}

/**
 * Component types of the metadata schema, by kind: region types, item types, button actions,
 * validation types and dynamic action events.
 */
export const SCHEMA_ENUMS = {
${enumBody}
} as const;
`,
);

// --- properties --------------------------------------------------------------------------

/** Object shapes by name: `$defs` names, and `parent.property` for inline objects. */
const shapes = {};

function refName(node) {
  return typeof node.$ref === "string" ? node.$ref.replace("#/$defs/", "") : undefined;
}

/** The `if` / `then` required rules of an object: "when P is one of V, R are required". */
function conditions(node) {
  const rules = [];
  for (const branch of [node, ...(node.allOf ?? [])]) {
    const props = branch.if?.properties;
    const required = branch.then?.required;
    if (!props || !Array.isArray(required)) continue;
    for (const [property, test] of Object.entries(props)) {
      const values = test.const !== undefined ? [test.const] : test.enum;
      if (Array.isArray(values)) rules.push({ property, values, required });
    }
  }
  return rules;
}

function shape(name, node) {
  if (name in shapes) return name;
  shapes[name] = null; // reserve: shapes may refer to themselves (region.regions)
  const properties = {};
  const required = new Set(node.required ?? []);
  for (const [key, value] of Object.entries(node.properties ?? {})) {
    properties[key] = property(`${name}.${key}`, value, required.has(key));
  }
  shapes[name] = { properties, required: [...required], when: conditions(node) };
  return name;
}

function property(path, node, required) {
  const ref = refName(node);
  const target = ref ? defs[ref] : node;
  const out = { required };
  if (target.description ?? node.description) out.description = node.description ?? target.description;
  if (node.default !== undefined) out.default = node.default;

  if (Array.isArray(target.enum)) return { ...out, type: "enum", enum: target.enum };
  if (target.const !== undefined) return { ...out, type: "enum", enum: [target.const] };
  if (Array.isArray(target.oneOf)) {
    return { ...out, type: "object", variants: target.oneOf.map((v, i) => shape(`${ref ?? path}.${i}`, v)) };
  }
  if (target.if && target.then && target.else) {
    // A choice between two shapes (region.source: table or query).
    const variants = [target.then, target.else].map((v) => shape(refName(v), defs[refName(v)]));
    return { ...out, type: "object", variants };
  }
  if (Array.isArray(target.type)) return { ...out, type: "scalar", types: target.type };
  switch (target.type) {
    case "string":
      return {
        ...out,
        type: "string",
        ...(ref ? { format: ref } : {}),
        ...(target.pattern ? { pattern: target.pattern } : {}),
        ...(target.minLength !== undefined ? { minLength: target.minLength } : {}),
        ...(target.maxLength !== undefined ? { maxLength: target.maxLength } : {}),
      };
    case "integer":
    case "number":
      return {
        ...out,
        type: target.type,
        ...(target.minimum !== undefined ? { minimum: target.minimum } : {}),
        ...(target.maximum !== undefined ? { maximum: target.maximum } : {}),
      };
    case "boolean":
      return { ...out, type: "boolean" };
    case "array": {
      const items = target.items ?? {};
      const itemRef = refName(items);
      const element = itemRef && (defs[itemRef].type === "object" || defs[itemRef].oneOf)
        ? { shape: shape(itemRef, defs[itemRef]) }
        : items.type === "object"
          ? { shape: shape(`${path}[]`, items) }
          : { element: property(`${path}[]`, items, true) };
      return {
        ...out,
        type: "array",
        ...element,
        ...(target.minItems !== undefined ? { minItems: target.minItems } : {}),
        ...(target.uniqueItems ? { uniqueItems: true } : {}),
      };
    }
    case "object":
      return { ...out, type: "object", shape: shape(ref ?? path, target) };
    default:
      // Anything else is shown, never edited, by the inspector.
      return { ...out, type: "other" };
  }
}

for (const name of ["region", "item", "button", "validation", "dynamic_action"]) shape(name, defs[name]);

const sorted = Object.fromEntries(Object.entries(shapes).sort(([a], [b]) => a.localeCompare(b)));

writeFileSync(
  propertiesPath,
  `${HEADER}

import type { SchemaShape } from "./builder/schema-shape";

/**
 * The properties of each Page Designer component and of the objects inside them, as the
 * schema defines them: type, enum, pattern, length and range limits, whether required, and
 * the \`if\`/\`then\` rules that make a property required. Inline objects are named
 * \`parent.property\`; alternatives (\`oneOf\`) are numbered.
 */
export const SCHEMA_SHAPES: Record<string, SchemaShape> = ${JSON.stringify(sorted, null, 2)};
`,
);
