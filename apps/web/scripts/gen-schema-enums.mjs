// Writes src/lib/schema-enums.generated.ts: the component type enums of the metadata JSON
// Schema as runtime constants, so the Builder's palette (E08-004) offers exactly the types of
// the active schema. Run by `npm run gen:types`; CI fails when the file is out of date.

import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const schemaPath = fileURLToPath(new URL("../../../schema/metadata/v1/application.schema.json", import.meta.url));
const outPath = fileURLToPath(new URL("../src/lib/schema-enums.generated.ts", import.meta.url));

const schema = JSON.parse(readFileSync(schemaPath, "utf8"));
const defs = schema.$defs;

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

const body = Object.entries(enums)
  .map(([key, values]) => `  ${key}: [${values.map((v) => JSON.stringify(v)).join(", ")}],`)
  .join("\n");

writeFileSync(
  outPath,
  `/* Generated from schema/metadata/v1/application.schema.json by npm run gen:types. Do not edit. */

/**
 * Component types of the metadata schema, by kind: region types, item types, button actions,
 * validation types and dynamic action events.
 */
export const SCHEMA_ENUMS = {
${body}
} as const;
`,
);
