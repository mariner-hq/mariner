import { Check, HardDrive } from "lucide-react";
import type { DetectedFolder } from "@/hooks/use-libraries";
import { formatBytes } from "@/lib/format";
import { strings } from "@/lib/strings";

/** Detected media folders on the setup "add folders" step (15). */
export function DetectedFoldersList({ folders }: { folders: DetectedFolder[] }) {
  return (
    <div>
      <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.setup.detectedFolders}</p>
      <ul className="mt-2 space-y-2">
        {folders.map((detected) => (
          <li
            key={detected.path}
            className="flex items-center gap-3 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3"
          >
            <HardDrive className="h-5 w-5 text-on-surface-variant" aria-hidden="true" />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm font-medium text-on-surface">{detected.path}</span>
              <span className="block text-xs text-on-surface-variant">
                {strings.setup.folderMeta(detected.type, formatBytes(detected.sizeBytes), strings.setup.itemsCount(detected.itemCount))}
              </span>
            </span>
            <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
          </li>
        ))}
      </ul>
    </div>
  );
}
