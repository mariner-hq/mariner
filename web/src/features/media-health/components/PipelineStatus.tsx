import { Badge } from "@/components/ui/Badge";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryPipeline = components["schemas"]["LibraryPipelineStatusResponse"];

function statusLabel(status: string): string {
  switch (status) {
    case "scanning":
      return strings.admin.healthReal.statusScanning;
    case "running":
      return strings.admin.healthReal.statusRunning;
    case "done":
      return strings.admin.healthReal.statusDone;
    default:
      return strings.admin.healthReal.statusIdle;
  }
}

function statusVariant(status: string): "muted" | "accent" | "outline" {
  if (status === "running" || status === "scanning") return "accent";
  if (status === "done") return "outline";
  return "muted";
}

function progress(done: number, total: number): string {
  return total > 0 ? `${done}/${total}` : String(done);
}

export function PipelineStatus({ libraries }: { libraries: readonly LibraryPipeline[] }) {
  if (libraries.length === 0) return null;

  return (
    <section aria-label={strings.admin.healthReal.pipeline}>
      <h2 className="text-headline-md font-headline-md text-on-surface">
        {strings.admin.healthReal.pipeline}
      </h2>
      <ul className="mt-3 grid gap-2 sm:grid-cols-2">
        {libraries.map((library) => (
          <li
            key={library.library_id}
            className="rounded-lg border border-outline-variant/30 bg-surface-container p-3"
          >
            <p className="truncate text-sm font-medium text-on-surface">{library.name}</p>
            <div className="mt-2 flex flex-wrap items-center gap-1.5">
              <Badge variant={statusVariant(library.scan_status)}>
                {strings.admin.healthReal.pipelineScan}: {statusLabel(library.scan_status)}
              </Badge>
              <Badge variant={statusVariant(library.enrichment_status)}>
                {strings.admin.healthReal.pipelineEnrich}: {statusLabel(library.enrichment_status)}{" "}
                {progress(library.enrichment_done, library.enrichment_total)}
              </Badge>
              <Badge variant={statusVariant(library.probe_status)}>
                {strings.admin.healthReal.pipelineProbe}: {statusLabel(library.probe_status)}{" "}
                {progress(library.probe_done, library.probe_total)}
              </Badge>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}
