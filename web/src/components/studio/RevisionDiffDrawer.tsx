import { RotateCcw } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import {
  fetchClusterRevisions,
  rollbackClusterConfig,
  type ClusterRevisionRecord,
} from "../../lib/api/clusters";
import { formatTimestampMs } from "../../lib/format";
import { Button } from "../primitives/Button";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { Drawer } from "../primitives/Drawer";
import { Select, type SelectOption } from "../primitives/Select";
import { StateView } from "../primitives/StateView";
import { useToast } from "../primitives/Toast";

export interface RevisionDiffDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  clusterId: string;
  currentRevision: number;
  onRolledBack: () => Promise<void>;
}

function formatRevisionSnapshot(rev: ClusterRevisionRecord | null): string {
  if (!rev) {
    return "";
  }
  return JSON.stringify(
    {
      vars: rev.vars_json,
      hosts: rev.hosts_json,
      roles: rev.roles_json,
      role_vars: rev.role_vars_json,
    },
    null,
    2,
  );
}

export function RevisionDiffDrawer({
  open,
  onOpenChange,
  clusterId,
  currentRevision,
  onRolledBack,
}: RevisionDiffDrawerProps) {
  const { pushToast } = useToast();
  const [revisions, setRevisions] = useState<ClusterRevisionRecord[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [leftRevStr, setLeftRevStr] = useState("");
  const [rightRevStr, setRightRevStr] = useState("");
  const [confirmRollbackRev, setConfirmRollbackRev] = useState<number | null>(null);
  const [rollingBack, setRollingBack] = useState(false);

  const loadRevisions = useCallback(async () => {
    if (!open) {
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const res = await fetchClusterRevisions(clusterId, 30);
      setRevisions(res.items);
      const latest = res.items[0]?.revision;
      const previous = res.items[1]?.revision ?? latest;
      setRightRevStr(latest !== undefined ? String(latest) : "");
      setLeftRevStr(previous !== undefined ? String(previous) : "");
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "修订历史读取失败");
    } finally {
      setLoading(false);
    }
  }, [open, clusterId]);

  useEffect(() => {
    void loadRevisions();
  }, [loadRevisions]);

  const options = useMemo<SelectOption[]>(
    () =>
      revisions.map((r) => ({
        value: String(r.revision),
        label: `r${r.revision} · ${r.source} · ${formatTimestampMs(r.created_at_ms)}`,
        description: r.change_note || undefined,
      })),
    [revisions],
  );

  const leftRev = useMemo(
    () => revisions.find((r) => String(r.revision) === leftRevStr) ?? null,
    [revisions, leftRevStr],
  );
  const rightRev = useMemo(
    () => revisions.find((r) => String(r.revision) === rightRevStr) ?? null,
    [revisions, rightRevStr],
  );

  const leftLines = useMemo(() => formatRevisionSnapshot(leftRev).split("\n"), [leftRev]);
  const rightLines = useMemo(() => formatRevisionSnapshot(rightRev).split("\n"), [rightRev]);

  const rightLineSet = useMemo(() => new Set(rightLines), [rightLines]);
  const leftLineSet = useMemo(() => new Set(leftLines), [leftLines]);

  const handleConfirmRollback = async () => {
    if (confirmRollbackRev === null) {
      return;
    }
    setRollingBack(true);
    try {
      const res = await rollbackClusterConfig(clusterId, confirmRollbackRev);
      setConfirmRollbackRev(null);
      await onRolledBack();
      await loadRevisions();
      pushToast("success", `已回滚至 r${res.restored_from}（新版本 r${res.revision}）`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "回滚失败");
    } finally {
      setRollingBack(false);
    }
  };

  return (
    <>
      <Drawer
        open={open}
        onOpenChange={onOpenChange}
        title="修订历史对比"
        side="right"
        widthClass="max-w-4xl"
        footer={
          <div className="flex items-center justify-between w-full gap-2">
            <span className="text-xs font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
              当前版本 r{currentRevision}
            </span>
            <div className="flex items-center gap-2">
              {leftRev && leftRev.revision !== currentRevision ? (
                <Button
                  variant="primary"
                  size="sm"
                  icon={<RotateCcw size={13} />}
                  onClick={() => setConfirmRollbackRev(leftRev.revision)}
                >
                  回滚版本 (r{leftRev.revision})
                </Button>
              ) : null}
              <Button variant="secondary" size="sm" onClick={() => onOpenChange(false)}>
                关闭
              </Button>
            </div>
          </div>
        }
      >
        <StateView
          loading={loading}
          error={error}
          empty={revisions.length === 0}
          emptyTitle="暂无修订记录"
          onRetry={() => void loadRevisions()}
        >
          <div className="space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <Select
                label="对比基准版本"
                value={leftRevStr}
                options={options}
                onChange={setLeftRevStr}
              />
              <Select
                label="目标版本"
                value={rightRevStr}
                options={options}
                onChange={setRightRevStr}
              />
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div className="park-panel overflow-hidden">
                <div
                  className="px-3 py-2 border-b text-xs font-mono-code tabular-nums flex items-center justify-between"
                  style={{ backgroundColor: "var(--surface)", borderColor: "var(--border)" }}
                >
                  <span>r{leftRev?.revision ?? "—"}</span>
                  <span style={{ color: "var(--text-muted)" }}>{leftRev?.source ?? ""}</span>
                </div>
                <pre className="m-0 p-2.5 max-h-[520px] overflow-auto font-mono-code text-[11px] leading-relaxed">
                  {leftLines.map((line, idx) => {
                    const changed = !rightLineSet.has(line);
                    return (
                      <div
                        key={idx}
                        className="px-1"
                        style={{
                          backgroundColor: changed ? "rgba(220, 38, 38, 0.12)" : "transparent",
                        }}
                      >
                        {line}
                      </div>
                    );
                  })}
                </pre>
              </div>

              <div className="park-panel overflow-hidden">
                <div
                  className="px-3 py-2 border-b text-xs font-mono-code tabular-nums flex items-center justify-between"
                  style={{ backgroundColor: "var(--surface)", borderColor: "var(--border)" }}
                >
                  <span>r{rightRev?.revision ?? "—"}</span>
                  <span style={{ color: "var(--text-muted)" }}>{rightRev?.source ?? ""}</span>
                </div>
                <pre className="m-0 p-2.5 max-h-[520px] overflow-auto font-mono-code text-[11px] leading-relaxed">
                  {rightLines.map((line, idx) => {
                    const changed = !leftLineSet.has(line);
                    return (
                      <div
                        key={idx}
                        className="px-1"
                        style={{
                          backgroundColor: changed ? "rgba(21, 128, 61, 0.14)" : "transparent",
                        }}
                      >
                        {line}
                      </div>
                    );
                  })}
                </pre>
              </div>
            </div>
          </div>
        </StateView>
      </Drawer>

      <ConfirmModal
        open={confirmRollbackRev !== null}
        onOpenChange={(isOpen) => {
          if (!isOpen) {
            setConfirmRollbackRev(null);
          }
        }}
        title="回滚版本"
        consequence={
          <span>
            将基于历史修订 <code className="font-mono-code">r{confirmRollbackRev ?? ""}</code>{" "}
            生成新修订。已加密托管的 SSH 密钥与私库凭据保持不变。
          </span>
        }
        confirmLabel="回滚版本"
        cancelLabel="取消"
        danger={false}
        busy={rollingBack}
        onConfirm={() => void handleConfirmRollback()}
      />
    </>
  );
}
