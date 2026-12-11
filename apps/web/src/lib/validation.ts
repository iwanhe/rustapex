/**
 * Client-side validation (E04-012): the rules the server sends with the page state, applied
 * in the browser for instant feedback. The server applies the same rules again on submit and
 * is authoritative; anything this module cannot check exactly it leaves to the server.
 */

export type ValidationType =
  | "required"
  | "min_length"
  | "max_length"
  | "greater_than"
  | "less_than"
  | "range"
  | "pattern"
  | "email";

/** A rule as served by `GET …/page/state` (`validation_rules`). */
export interface ClientRule {
  id: string;
  /** Qualified item name, e.g. `P10_AMOUNT`. */
  item: string;
  type: ValidationType;
  value?: string;
  min?: string;
  max?: string;
  pattern?: string;
  message: string;
}

export type ItemValue = string | number | boolean | null;

/** `null`, a blank string, or an unticked checkbox (for `required`). */
export function isEmpty(value: ItemValue | undefined): boolean {
  return value === null || value === undefined || value === false || (typeof value === "string" && value.trim() === "");
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;
// Built from strings: Unicode property escapes need a newer compile target than ES2017.
const LABEL = new RegExp("^[\\p{L}\\p{N}-]+$", "u");
const TLD = new RegExp("^\\p{L}{2,}$", "u");

/** Compares `text` with a rule parameter: `null` when they are not comparable here. */
function compare(text: string, param: string): number | null {
  if (DATE.test(param)) {
    if (!DATE.test(text) || Number.isNaN(Date.parse(`${text}T00:00:00Z`))) return null;
    return text < param ? -1 : text > param ? 1 : 0;
  }
  const a = Number(text);
  const b = Number(param);
  if (text.trim() === "" || !Number.isFinite(a) || !Number.isFinite(b)) return null;
  return Math.sign(a - b);
}

/** Same pragmatic check as the server: `local@domain.tld`, no whitespace. */
export function isEmail(text: string): boolean {
  if (text.length > 254 || /\s/.test(text)) return false;
  const at = text.lastIndexOf("@");
  if (at <= 0) return false;
  const local = text.slice(0, at);
  const domain = text.slice(at + 1);
  if (local.length > 64 || local.includes("@") || local.startsWith(".") || local.endsWith(".") || local.includes("..")) {
    return false;
  }
  const labels = domain.split(".");
  return (
    labels.length >= 2 &&
    labels.every((l) => l.length > 0 && l.length <= 63 && !l.startsWith("-") && !l.endsWith("-") && LABEL.test(l)) &&
    TLD.test(labels[labels.length - 1])
  );
}

function passes(rule: ClientRule, value: ItemValue | undefined): boolean {
  if (rule.type === "required") return !isEmpty(value);
  if (value === null || value === undefined || (typeof value === "string" && value.trim() === "")) return true;
  const text = String(value);
  switch (rule.type) {
    case "min_length":
      return [...text].length >= Number(rule.value);
    case "max_length":
      return [...text].length <= Number(rule.value);
    case "greater_than": {
      const c = compare(text, rule.value ?? "");
      return c === null ? true : c > 0;
    }
    case "less_than": {
      const c = compare(text, rule.value ?? "");
      return c === null ? true : c < 0;
    }
    case "range": {
      const lo = compare(text, rule.min ?? "");
      const hi = compare(text, rule.max ?? "");
      return lo === null || hi === null ? true : lo >= 0 && hi <= 0;
    }
    case "pattern": {
      let re: RegExp;
      try {
        re = new RegExp(`^(?:${rule.pattern ?? ""})$`, "u");
      } catch {
        return true; // a syntax the browser does not know: the server decides
      }
      return re.test(text);
    }
    case "email":
      return isEmail(text);
    default:
      return true;
  }
}

/**
 * Checks `values` (qualified item name → canonical value) and answers one message per failing
 * item, from the first rule that fails, as the server does.
 */
export function validate(rules: ClientRule[], values: Record<string, ItemValue | undefined>): Record<string, string> {
  const errors: Record<string, string> = {};
  for (const rule of rules) {
    if (rule.item in errors) continue;
    if (!passes(rule, values[rule.item])) errors[rule.item] = rule.message;
  }
  return errors;
}
