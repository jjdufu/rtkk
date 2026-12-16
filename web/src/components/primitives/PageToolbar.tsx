import type { ReactNode } from "react";

export interface PageToolbarProps {
  left?: ReactNode;
  right?: ReactNode;
  className?: string;
}

export function PageToolbar({ left, right, className = "" }: PageToolbarProps) {
  if (!left && !right) {
    return null;
  }
  return (
    <div
      data-testid="page-sub-header"
      className={`flex flex-wrap items-start sm:items-center justify-between gap-x-3 gap-y-2 pb-1 min-w-0 shrink-0 ${className}`}
    >
      <div className="flex flex-wrap items-center gap-2 min-w-[200px] flex-1 sm:flex-initial">{left}</div>
      {right ? (
        <div className="flex flex-wrap items-center justify-end gap-1.5 ml-auto shrink-0">
          {right}
        </div>
      ) : null}
    </div>
  );
}
