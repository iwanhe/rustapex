import Link from "next/link";

export default function Home() {
  return (
    <main className="mx-auto flex w-full max-w-3xl flex-1 flex-col justify-center gap-8 px-6 py-16">
      <div>
        <p className="text-sm font-medium uppercase tracking-widest text-orange-700">RustAPEX</p>
        <h1 className="mt-2 text-4xl font-semibold tracking-tight">
          Build enterprise applications visually. Run them on Rust.
        </h1>
        <p className="mt-4 text-lg text-slate-600">
          Open-source, metadata-driven application platform. Applications are versioned metadata, validated against
          a schema and served by a Rust runtime.
        </p>
      </div>
      <div className="flex flex-wrap gap-3">
        <Link href="/builder" className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-700">
          Open Builder
        </Link>
        <Link
          href="/apps/hello"
          className="rounded-md border border-slate-300 bg-white px-4 py-2 text-sm font-medium hover:bg-slate-100"
        >
          Run the Hello application
        </Link>
      </div>
    </main>
  );
}
