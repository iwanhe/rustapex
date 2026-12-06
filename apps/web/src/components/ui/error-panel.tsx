import { ApiError } from "@/lib/api";

const hints: Record<string, string> = {
  server_unreachable: "Start the server with `rustapex server --migrate` or `docker compose up`.",
  admin_token_missing: "Set RUSTAPEX_ADMIN_TOKEN for the web app (same value as the server).",
  unauthorized: "The web app's RUSTAPEX_ADMIN_TOKEN does not match the server.",
  admin_api_disabled: "Set RUSTAPEX_ADMIN_TOKEN on the server to enable the platform API.",
};

export function ErrorPanel({ error }: { error: unknown }) {
  const apiError = error instanceof ApiError ? error : null;
  return (
    <div role="alert" className="rounded-lg border border-rose-200 bg-rose-50 p-4 text-sm text-rose-900">
      <p className="font-semibold">{apiError ? apiError.message : "Unexpected error"}</p>
      {apiError && hints[apiError.code] && <p className="mt-1 text-rose-800">{hints[apiError.code]}</p>}
    </div>
  );
}
