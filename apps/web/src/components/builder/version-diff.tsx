import type { Change, ChangeKind, Hunk } from "@/lib/builder/diff";
import type { VersionInfo } from "@/lib/types";

const KIND_LABELS: Record<ChangeKind, string> = { added: "Added", changed: "Changed", removed: "Removed" };
const KIND_STYLES: Record<ChangeKind, string> = {
  added: "bg-emerald-100 text-emerald-900",
  changed: "bg-amber-100 text-amber-900",
  removed: "bg-rose-100 text-rose-900",
};

/** The two revisions to compare by default: the one before the newest, and the newest. */
export function defaultPair(versions: VersionInfo[]): { from: number; to: number } | null {
  const revisions = versions.map((v) => v.revision).sort((a, b) => b - a);
  if (revisions.length < 2) return null;
  return { from: revisions[1], to: revisions[0] };
}

/**
 * Picks two revisions and opens their diff (E08-013). A plain GET form, so it works without
 * JavaScript.
 */
export function CompareForm({
  slug,
  versions,
  from,
  to,
}: {
  slug: string;
  versions: VersionInfo[];
  from: number;
  to: number;
}) {
  const options = [...versions].sort((a, b) => b.revision - a.revision);
  const select = "rounded-md border border-slate-300 bg-white px-2 py-1 text-sm";
  return (
    <form
      method="get"
      action={`/builder/apps/${encodeURIComponent(slug)}/diff`}
      aria-label="Compare revisions"
      className="flex flex-wrap items-end gap-3"
    >
      <label className="flex flex-col gap-1 text-sm">
        <span className="font-medium text-slate-700">From</span>
        <select name="from" defaultValue={from} className={select}>
          {options.map((v) => (
            <option key={v.revision} value={v.revision}>
              r{v.revision} ({v.status})
            </option>
          ))}
        </select>
      </label>
      <label className="flex flex-col gap-1 text-sm">
        <span className="font-medium text-slate-700">To</span>
        <select name="to" defaultValue={to} className={select}>
          {options.map((v) => (
            <option key={v.revision} value={v.revision}>
              r{v.revision} ({v.status})
            </option>
          ))}
        </select>
      </label>
      <button
        type="submit"
        className="rounded-md border border-slate-300 px-3 py-1.5 text-sm font-medium text-slate-800 hover:bg-slate-100"
      >
        Compare
      </button>
    </form>
  );
}

const OBJECT_LABELS: Record<Change["object"], string> = {
  application: "Application",
  navigation: "Menu",
  datasource: "Datasource",
  row_policy: "Row policy",
  page: "Page",
  region: "Region",
  item: "Item",
  button: "Button",
  validation: "Validation",
  action: "Dynamic action",
};

/** The structural changes, one row per object. */
export function ChangeList({ changes }: { changes: Change[] }) {
  if (changes.length === 0) {
    return <p className="text-sm text-slate-600">The two revisions define the same application.</p>;
  }
  return (
    <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white shadow-sm">
      <table className="min-w-full divide-y divide-slate-200 text-sm" aria-label="Changed components">
        <thead className="bg-slate-50 text-left text-slate-600">
          <tr>
            <th scope="col" className="px-4 py-2 font-medium">Change</th>
            <th scope="col" className="px-4 py-2 font-medium">Component</th>
            <th scope="col" className="px-4 py-2 font-medium">Name</th>
            <th scope="col" className="px-4 py-2 font-medium">Where</th>
            <th scope="col" className="px-4 py-2 font-medium">Properties</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-100">
          {changes.map((c) => (
            <tr key={`${c.kind}:${c.object}:${c.where}:${c.id}`} data-change={c.kind}>
              <td className="px-4 py-2">
                <span className={`rounded px-2 py-0.5 text-xs font-medium ${KIND_STYLES[c.kind]}`}>
                  {KIND_LABELS[c.kind]}
                </span>
              </td>
              <td className="px-4 py-2">{OBJECT_LABELS[c.object]}</td>
              <td className="px-4 py-2 font-mono text-xs">{c.id}</td>
              <td className="px-4 py-2 text-slate-600">{c.where || "Application"}</td>
              <td className="px-4 py-2 font-mono text-xs text-slate-600">{c.fields.join(", ")}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const LINE_STYLES = { same: "text-slate-300", add: "bg-emerald-950 text-emerald-200", remove: "bg-rose-950 text-rose-200" };
const LINE_SIGNS = { same: " ", add: "+", remove: "-" };

/** The YAML text diff, in hunks with a few unchanged lines around each change. */
export function YamlDiff({ hunks, from, to }: { hunks: Hunk[]; from: number; to: number }) {
  if (hunks.length === 0) return <p className="text-sm text-slate-600">The YAML of r{from} and r{to} is the same.</p>;
  return <TextDiff hunks={hunks} label={`YAML changes from r${from} to r${to}`} from={`r${from}`} to={`r${to}`} />;
}

/** A text diff in hunks; `from` and `to` name the two sides in each hunk's header. */
export function TextDiff({ hunks, label, from, to }: { hunks: Hunk[]; label: string; from: string; to: string }) {
  return (
    <pre
      aria-label={label}
      className="max-h-[70vh] overflow-auto rounded-lg border border-slate-200 bg-slate-950 p-4 text-xs leading-relaxed"
    >
      <code>
        {hunks.map((h) => (
          <span key={`${h.oldStart}:${h.newStart}`} className="block">
            <span className="block text-sky-300">
              @@ {from} line {h.oldStart}, {to} line {h.newStart} @@
            </span>
            {h.lines.map((line, i) => (
              <span key={i} className={`block whitespace-pre ${LINE_STYLES[line.op]}`} data-line={line.op}>
                {LINE_SIGNS[line.op]} {line.text}
              </span>
            ))}
          </span>
        ))}
      </code>
    </pre>
  );
}
