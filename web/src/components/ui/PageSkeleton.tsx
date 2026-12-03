import type { ReactNode } from "react";
import { Skeleton } from "@/components/ui/Skeleton";
import { cn } from "@/lib/utils";

/** One skeleton mechanism for the admin area (skeletons, never spinners):
 *  `shape` picks the archetype so the loading face previews the real layout. */
export type PageSkeletonShape = "table" | "cards" | "list" | "form" | "settings" | "dashboard";

export interface PageSkeletonProps {
  shape?: PageSkeletonShape;
  showTitle?: boolean;
  className?: string;
}

function repeat(count: number, render: (index: number) => ReactNode): ReactNode[] {
  return Array.from({ length: count }, (_, index) => render(index));
}

function TitleBlock() {
  return (
    <div className="space-y-2">
      <Skeleton className="h-7 w-48" />
      <Skeleton className="h-4 w-72" />
    </div>
  );
}

function shapeContent(shape: PageSkeletonShape | undefined): ReactNode {
  switch (shape) {
    case "table":
      return (
        <div className="space-y-2">
          <Skeleton className="h-10 w-full" />
          {repeat(5, (index) => (
            <Skeleton key={index} className="h-14" />
          ))}
        </div>
      );
    case "cards":
      return (
        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
          {repeat(6, (index) => (
            <Skeleton key={index} className="h-36" />
          ))}
        </div>
      );
    case "list":
      return (
        <div className="space-y-3">
          {repeat(5, (index) => (
            <Skeleton key={index} className="h-16" />
          ))}
        </div>
      );
    case "form":
      return (
        <div className="max-w-xl space-y-4">
          {repeat(4, (index) => (
            <div key={index} className="space-y-2">
              <Skeleton className="h-4 w-32" />
              <Skeleton className="h-10 w-full" />
            </div>
          ))}
          <Skeleton className="h-9 w-36" />
        </div>
      );
    case "settings":
      return (
        <div className="max-w-2xl space-y-4">
          {repeat(4, (index) => (
            <Skeleton key={index} className="h-28" />
          ))}
        </div>
      );
    case "dashboard":
      return (
        <div className="space-y-4">
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {repeat(8, (index) => (
              <Skeleton key={index} className="h-24" />
            ))}
          </div>
          <div className="grid gap-4 lg:grid-cols-2">
            <Skeleton className="h-40" />
            <Skeleton className="h-40" />
          </div>
        </div>
      );
    default:
      return (
        <div className="space-y-3">
          {repeat(4, (index) => (
            <Skeleton key={index} className="h-16" />
          ))}
        </div>
      );
  }
}

export function PageSkeleton({ shape, showTitle = false, className }: PageSkeletonProps) {
  return (
    <div role="status" aria-busy="true" className={cn("space-y-6", className)}>
      {showTitle && <TitleBlock />}
      {shapeContent(shape)}
    </div>
  );
}
