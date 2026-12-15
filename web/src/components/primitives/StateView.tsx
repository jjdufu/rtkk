import { AlertTriangle, Inbox } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "./Button";

export interface StateViewProps {
  loading: boolean;
  error: string | null;
  empty?: boolean;
  emptyTitle?: string;
  emptyDescription?: string;
  emptyActionLabel?: string;
  onEmptyAction?: () => void;
  emptySecondaryAction?: ReactNode;
  onRetry?: () => void;
  skeletonRows?: number;
  children: ReactNode;
}

export function StateView({
  loading,
  error,
  empty = false,
  emptyTitle = "暂无记录",
  emptyDescription,
  emptyActionLabel,
  onEmptyAction,
  emptySecondaryAction,
  onRetry,
  skeletonRows = 4,
  children,
}: StateViewProps) {
  if (loading) {
    return (
      <div className="space-y-3" role="status" aria-label="加载中">
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <div className="park-skeleton h-20" />
          <div className="park-skeleton h-20" />
          <div className="park-skeleton h-20" />
        </div>
        {Array.from({ length: skeletonRows }).map((_, idx) => (
          <div key={idx} className="park-skeleton h-12" />
        ))}
      </div>
    );
  }

  if (error) {
    return (
      <div className="flex-1 min-h-[260px] flex flex-col items-center justify-center text-center gap-3 py-12 px-4">
        <AlertTriangle size={24} style={{ color: "var(--danger)" }} />
        <div className="text-sm font-medium" style={{ color: "var(--text)" }}>
          加载失败
        </div>
        <div className="text-xs max-w-md break-words" style={{ color: "var(--text-muted)" }}>
          {error}
        </div>
        {onRetry ? (
          <Button variant="primary" size="sm" onClick={onRetry}>
            重试
          </Button>
        ) : null}
      </div>
    );
  }

  if (empty) {
    return (
      <div className="flex-1 min-h-[320px] flex flex-col items-center justify-center text-center gap-3 py-16 px-4">
        <span
          className="inline-flex h-10 w-10 items-center justify-center rounded-xl"
          style={{
            backgroundColor: "var(--muted)",
            color: "var(--text-muted)",
          }}
        >
          <Inbox size={20} />
        </span>
        <div className="space-y-1">
          <div className="text-sm font-medium" style={{ color: "var(--text)" }}>
            {emptyTitle}
          </div>
          {emptyDescription ? (
            <div className="text-xs max-w-sm" style={{ color: "var(--text-muted)" }}>
              {emptyDescription}
            </div>
          ) : null}
        </div>
        {(emptyActionLabel && onEmptyAction) || emptySecondaryAction ? (
          <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
            {emptySecondaryAction}
            {emptyActionLabel && onEmptyAction ? (
              <Button variant="primary" size="sm" onClick={onEmptyAction}>
                {emptyActionLabel}
              </Button>
            ) : null}
          </div>
        ) : null}
      </div>
    );
  }

  return <>{children}</>;
}
