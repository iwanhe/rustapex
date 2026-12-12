"use client";

import { useRouter } from "next/navigation";
import { createContext, useCallback, useContext, useMemo, useRef, useState, type ReactNode } from "react";

import { browserSteps, evaluateActions, type ActionStep, type Json } from "@/lib/dynamic-actions";
import type { Page } from "@/lib/metadata.generated";
import { runtimeHref } from "@/lib/naming";

/**
 * Page-level dynamic actions (E04-006, ADR-0021): which regions the actions hide, the alert
 * they raise, and the browser-only steps (`alert`, `navigate`, `refresh`, `submit`). The bound
 * form evaluates the actions on its values and reports the regions it shows or hides here.
 */
interface PageActionsApi {
  regionShown(id: string): boolean;
  /** The form reports what its values show and hide. */
  report(shown: Map<string, boolean>): void;
  /** The form lets `submit` steps run its buttons. */
  registerSubmit(run: ((button: string) => void) | null): void;
  run(steps: ActionStep[]): void;
  click(target: string, values: Record<string, Json>): void;
}

const Context = createContext<PageActionsApi | null>(null);

export function usePageActions(): PageActionsApi | null {
  return useContext(Context);
}

export function PageActions({
  page,
  appSlug,
  pagePaths,
  initial,
  children,
}: {
  page: Page;
  appSlug: string;
  pagePaths: Record<string, string>;
  /** Item name → canonical value the page opened with. */
  initial: Record<string, Json>;
  children: ReactNode;
}) {
  const router = useRouter();
  const [shown, setShown] = useState(() => evaluateActions(page, initial).effects.shown);
  const [alert, setAlert] = useState<string | null>(null);
  const submit = useRef<((button: string) => void) | null>(null);

  const report = useCallback((next: Map<string, boolean>) => {
    setShown((current) => (sameEntries(current, next) ? current : next));
  }, []);

  const run = useCallback(
    (steps: ActionStep[]) => {
      for (const step of steps) {
        switch (step.type) {
          case "alert":
            setAlert(typeof step.value === "string" ? step.value : null);
            break;
          case "navigate": {
            const path = step.target ? pagePaths[step.target] : undefined;
            if (path !== undefined) router.push(runtimeHref(appSlug, path));
            return;
          }
          case "refresh":
            router.refresh();
            break;
          case "submit":
            if (typeof step.value === "string") submit.current?.(step.value);
            break;
          default:
            break;
        }
      }
    },
    [appSlug, pagePaths, router],
  );

  const api = useMemo<PageActionsApi>(
    () => ({
      regionShown: (id) => shown.get(id) ?? true,
      report,
      registerSubmit: (fn) => {
        submit.current = fn;
      },
      run,
      click: (target, values) => run(browserSteps(page, "click", target, values)),
    }),
    [page, report, run, shown],
  );

  return (
    <Context.Provider value={api}>
      {alert && (
        <div role="alert" className="mb-4 flex items-start justify-between gap-4 rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-900">
          <p>{alert}</p>
          <button type="button" onClick={() => setAlert(null)} className="text-amber-900 underline-offset-2 hover:underline">
            Dismiss
          </button>
        </div>
      )}
      {children}
    </Context.Provider>
  );
}

/**
 * A region that dynamic actions may hide, or that runs `click` actions. Adds no markup: a
 * hidden region renders nothing; a clickable one gets a wrapper that forwards clicks.
 */
export function ActionRegion({ id, clickable, children }: { id: string; clickable: boolean; children: ReactNode }) {
  const actions = usePageActions();
  if (actions && !actions.regionShown(id)) return null;
  if (!actions || !clickable) return <>{children}</>;
  return (
    <div data-action-region={id} onClick={() => actions.click(id, {})}>
      {children}
    </div>
  );
}

function sameEntries(a: Map<string, boolean>, b: Map<string, boolean>): boolean {
  if (a.size !== b.size) return false;
  for (const [k, v] of a) if (b.get(k) !== v) return false;
  return true;
}
