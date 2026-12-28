/**
 * Pure helpers for delegation in the inbox (E09-009): no server or browser APIs, so they are
 * unit-testable. People pick whole days in the application's time zone; the server stores
 * instants, so a window "from 14 Dec until 20 Dec" runs from midnight on the 14th to midnight
 * after the 20th in that zone.
 */

const DATE = /^(\d{4})-(\d{2})-(\d{2})$/;

/** Milliseconds `timeZone` is ahead of UTC at `instant`. */
function offsetAt(instant: number, timeZone: string | undefined): number {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone,
    hourCycle: "h23",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).formatToParts(new Date(instant));
  const get = (type: string) => Number(parts.find((p) => p.type === type)?.value ?? "0");
  const wall = Date.UTC(get("year"), get("month") - 1, get("day"), get("hour"), get("minute"), get("second"));
  return wall - Math.floor(instant / 1000) * 1000;
}

/** The instant of midnight starting `date` (YYYY-MM-DD) in `timeZone`, or null when invalid. */
export function zonedMidnight(date: string, timeZone?: string): Date | null {
  const m = DATE.exec(date);
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const naive = Date.UTC(y, mo - 1, d);
  const check = new Date(naive);
  if (check.getUTCFullYear() !== y || check.getUTCMonth() !== mo - 1 || check.getUTCDate() !== d) return null;
  try {
    // Two passes so a daylight-saving change on that day lands right.
    let instant = naive - offsetAt(naive, timeZone);
    instant = naive - offsetAt(instant, timeZone);
    return new Date(instant);
  } catch {
    return null;
  }
}

/** `date` plus `days`, as YYYY-MM-DD. */
export function addDays(date: string, days: number): string {
  const m = DATE.exec(date);
  if (!m) return date;
  const d = new Date(Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]) + days));
  return d.toISOString().slice(0, 10);
}

/** Today in `timeZone`, as YYYY-MM-DD. */
export function todayIn(timeZone?: string, now: Date = new Date()): string {
  try {
    return new Intl.DateTimeFormat("en-CA", { timeZone, year: "numeric", month: "2-digit", day: "2-digit" }).format(now);
  } catch {
    return now.toISOString().slice(0, 10);
  }
}

/**
 * The window from the start of `from` until the end of `until` (both inclusive days) in
 * `timeZone`, as RFC 3339 instants; null when a date is invalid or `until` is before `from`.
 */
export function delegationWindow(
  from: string,
  until: string,
  timeZone?: string,
): { starts_at: string; ends_at: string } | null {
  const start = zonedMidnight(from, timeZone);
  const end = zonedMidnight(addDays(until, 1), timeZone);
  if (!start || !end || DATE.exec(until) === null || end <= start) return null;
  return { starts_at: start.toISOString(), ends_at: end.toISOString() };
}

/** A user name as the server stores it, or null when it cannot be one. */
export function delegateName(value: string): string | null {
  const name = value.trim().toLowerCase();
  return name.length > 0 && name.length <= 200 && !/\s/.test(name) ? name : null;
}

/** The notice after a delegation change. Only known codes produce text. */
export function delegationNotice(code: string | undefined): { kind: "success" | "error"; text: string } | null {
  switch (code) {
    case undefined:
    case "":
      return null;
    case "delegated":
      return { kind: "success", text: "Your tasks are delegated for the chosen period." };
    case "revoked":
      return { kind: "success", text: "The delegation was revoked." };
    case "delegation_dates":
      return { kind: "error", text: "Choose a start date and an end date on or after it." };
    case "delegation_refused":
      return {
        kind: "error",
        text: "The delegation was refused. Delegate to another active user, for at most 366 days, ending in the future.",
      };
    case "delegation_overlap":
      return { kind: "error", text: "This period overlaps one of your delegations. Revoke that one first." };
    case "delegation_not_allowed":
      return { kind: "error", text: "Only the user who delegated may revoke a delegation." };
    default:
      return { kind: "error", text: "The delegation could not be saved. Try again." };
  }
}
