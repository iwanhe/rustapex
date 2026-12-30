import Link from "next/link";
import type { ReactNode } from "react";

import { PageRenderer, type DesignerHooks, type RenderContext } from "@/components/renderer/page-renderer";
import { formatRef, sameRef, type ComponentRef, type DropZones } from "@/lib/builder/design";

interface Props {
  /** The runtime's render context for the page, without data: the canvas shows the layout. */
  ctx: Omit<RenderContext, "designer">;
  selected?: ComponentRef;
  /** The Designer URL that selects a component. */
  hrefFor: (ref: ComponentRef) => string;
  /** Where palette entries and moved components may be dropped (E08-008); none for readers. */
  zones?: DropZones;
}

const KIND_LABEL: Record<ComponentRef["kind"], string> = {
  region: "region",
  item: "item",
  button: "button",
  validation: "validation",
  action: "dynamic action",
};

/**
 * The Page Designer's canvas (E08-005). It is the runtime `PageRenderer` itself, so the page
 * looks exactly as it will run; the designer only frames each region, item and button with a
 * selection outline and a link that selects it. Layout follows the page's column layout (no
 * free positioning).
 */
export function DesignerCanvas({ ctx, selected, hrefFor, zones }: Props) {
  const designer: DesignerHooks = {
    frame: (ref, label, node) => (
      <CanvasFrame
        componentRef={ref}
        label={label}
        selected={sameRef(ref, selected)}
        href={hrefFor(ref)}
        zone={zones?.frames[formatRef(ref)]}
      >
        {node}
      </CanvasFrame>
    ),
  };
  return (
    <section
      aria-label="Canvas"
      data-drop-accepts={zones ? zones.root.join(" ") : undefined}
      className="rounded-lg border border-dashed border-slate-300 bg-slate-50 p-6"
    >
      <PageRenderer ctx={{ ...ctx, designer }} />
    </section>
  );
}

function CanvasFrame({
  componentRef,
  label,
  selected,
  href,
  zone,
  children,
}: {
  componentRef: ComponentRef;
  label: string;
  selected: boolean;
  href: string;
  zone?: { accepts: string[]; list: string; into?: string[] };
  children: ReactNode;
}) {
  return (
    <div
      data-designer-frame={formatRef(componentRef)}
      data-drop-accepts={zone ? zone.accepts.join(" ") : undefined}
      data-drop-list={zone?.list}
      data-move-into={zone?.into?.join(" ")}
      data-selected={selected ? "true" : undefined}
      className={`relative rounded-md outline-offset-4 ${
        selected ? "outline outline-2 outline-orange-500" : "hover:outline hover:outline-1 hover:outline-orange-300"
      }`}
    >
      {/* First in the frame, so the links of nested components (later in the page) lie on top. */}
      <Link
        data-designer-overlay=""
        href={href}
        scroll={false}
        aria-label={`Select ${KIND_LABEL[componentRef.kind]} ${label}`}
        aria-current={selected ? "true" : undefined}
        className="absolute inset-0 z-10 rounded-md focus-visible:outline focus-visible:outline-2 focus-visible:outline-orange-600"
      />
      {children}
    </div>
  );
}
