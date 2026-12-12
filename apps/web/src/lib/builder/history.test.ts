import { describe, expect, it } from "vitest";

import type { Definition } from "./definition";
import {
  EMPTY,
  LIMIT,
  load,
  mark,
  MAX_SNAPSHOT,
  observe,
  restoreDefinition,
  settle,
  store,
  target,
  type History,
  type Snapshot,
} from "./history";

const def = (name: string): Definition => ({
  schema_version: "1.1",
  application: { id: "demo", name, slug: "demo", version: "1.0.0" },
  pages: [{ id: "home", page_number: 1, name: "Home", path: "/" }],
});
const snap = (n: number): Snapshot => ({ checksum: String(n).padStart(64, "0"), definition: def(`v${n}`) });
const names = (stack: Snapshot[]) => stack.map((s) => s.definition.application.name);

/** Shows v0, then makes the edits v1 … vN from this tab. */
function edited(n: number): History {
  let h = observe(EMPTY, snap(0));
  for (let i = 1; i <= n; i++) h = observe(mark(h, "edit", snap(i - 1).checksum), snap(i));
  return h;
}

describe("undo history (E08-011)", () => {
  it("keeps the version before each edit made here", () => {
    const h = edited(2);
    expect(names(h.undo)).toEqual(["v0", "v1"]);
    expect(h.redo).toEqual([]);
    expect(h.last).toEqual(snap(2));
    expect(target(h, "undo")).toEqual(def("v1"));
    expect(target(h, "redo")).toBeUndefined();
  });

  it("moves the shown version to the other stack on undo and redo", () => {
    // Undo saves v1 back; the server gives it the checksum v1 had, as the document is the same.
    let h = observe(mark(edited(2), "undo", snap(2).checksum), snap(1));
    expect(names(h.undo)).toEqual(["v0"]);
    expect(names(h.redo)).toEqual(["v2"]);
    expect(target(h, "redo")).toEqual(def("v2"));
    h = observe(mark(h, "undo", snap(1).checksum), snap(0));
    expect(h.undo).toEqual([]);
    expect(names(h.redo)).toEqual(["v2", "v1"]);
    h = observe(mark(h, "redo", snap(0).checksum), snap(1));
    expect(names(h.undo)).toEqual(["v0"]);
    expect(names(h.redo)).toEqual(["v2"]);
  });

  it("drops what could be redone after a new edit", () => {
    const undone = observe(mark(edited(2), "undo", snap(2).checksum), snap(1));
    const h = observe(mark(undone, "edit", snap(1).checksum), snap(7));
    expect(names(h.undo)).toEqual(["v0", "v1"]);
    expect(h.redo).toEqual([]);
  });

  it("clears both stacks when the draft changed elsewhere", () => {
    // Nothing was submitted here, or something was submitted from an older version.
    expect(observe(edited(2), snap(9))).toEqual({ undo: [], redo: [], last: snap(9) });
    expect(observe(mark(edited(2), "edit", snap(1).checksum), snap(9))).toEqual({ undo: [], redo: [], last: snap(9) });
  });

  it("keeps the stacks while the version stays the same, and forgets a refused edit", () => {
    const h = mark(edited(1), "edit", snap(1).checksum);
    expect(observe(h, snap(1))).toEqual(h);
    const refused = settle(h);
    expect(refused.pending).toBeUndefined();
    // A later change nobody marked is someone else's.
    expect(observe(refused, snap(5)).undo).toEqual([]);
  });

  it(`keeps at most ${LIMIT} snapshots`, () => {
    const h = edited(LIMIT + 5);
    expect(h.undo).toHaveLength(LIMIT);
    expect(h.undo[0].definition.application.name).toBe("v5");
  });
});

describe("undo history storage", () => {
  const memory = () => {
    const data = new Map<string, string>();
    return { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), data };
  };

  it("round-trips per application", () => {
    const s = memory();
    store(s, "demo", edited(2));
    expect(load(s, "demo")).toEqual(edited(2));
    expect(load(s, "other")).toEqual(EMPTY);
    expect([...s.data.keys()]).toEqual(["rustapex.undo.demo"]);
  });

  it("reads a damaged entry as empty or drops its bad parts", () => {
    const s = memory();
    s.setItem("rustapex.undo.demo", "{not json");
    expect(load(s, "demo")).toEqual(EMPTY);
    s.setItem("rustapex.undo.demo", JSON.stringify({ undo: [{ checksum: 1 }], redo: "x", last: snap(3), pending: { kind: "drop", base: "a" } }));
    expect(load(s, "demo")).toEqual({ undo: [], redo: [], last: snap(3) });
  });

  it("drops the oldest snapshots when the storage is full", () => {
    let calls = 0;
    const full = {
      setItem: (_k: string, v: string) => {
        calls++;
        if (v.length > 2000) throw new Error("QuotaExceededError");
      },
    };
    const kept = store(full, "demo", edited(20));
    expect(kept.undo.length).toBeLessThan(20);
    expect(kept.undo.at(-1)).toEqual(snap(19));
    expect(calls).toBeGreaterThan(1);
    // Storage that refuses everything still gives the history back, empty.
    expect(store({ setItem: () => { throw new Error("denied"); } }, "demo", edited(3)).undo).toEqual([]);
  });
});

describe("restoreDefinition (restore_definition)", () => {
  it("gives back exactly the snapshot sent", () => {
    const snapshot = def("before");
    snapshot.pages[0].regions = [{ id: "r", type: "region", title: "T" }];
    const edit = restoreDefinition(def("now"), JSON.stringify(snapshot), false);
    expect(edit).toEqual({ ok: true, definition: snapshot, message: "Undid the last change." });
    expect(restoreDefinition(def("now"), JSON.stringify(snapshot), true)).toMatchObject({ ok: true, message: "Redid the change." });
  });

  it("refuses anything but a JSON document of the same application", () => {
    const refused = { ok: false, message: "The change could not be undone. Reload the page." };
    expect(restoreDefinition(def("now"), null, false)).toEqual(refused);
    expect(restoreDefinition(def("now"), "{not json", false)).toEqual(refused);
    expect(restoreDefinition(def("now"), "[]", false)).toEqual(refused);
    expect(restoreDefinition(def("now"), "null", false)).toEqual(refused);
    expect(restoreDefinition(def("now"), JSON.stringify({ pages: [] }), false)).toEqual(refused);
    const other = def("x");
    other.application.slug = "other";
    expect(restoreDefinition(def("now"), JSON.stringify(other), false)).toEqual(refused);
    expect(restoreDefinition(def("now"), JSON.stringify(other), true)).toMatchObject({ message: "The change could not be redone. Reload the page." });
    const file = new File(["{}"], "a.json");
    expect(restoreDefinition(def("now"), file, false)).toEqual(refused);
  });

  it("refuses a snapshot larger than a Server Action may carry", () => {
    const big = def("now");
    big.application.description = "x".repeat(MAX_SNAPSHOT);
    expect(restoreDefinition(def("now"), JSON.stringify(big), false)).toEqual({
      ok: false,
      message: "This draft is too large to undo from here.",
    });
  });
});
