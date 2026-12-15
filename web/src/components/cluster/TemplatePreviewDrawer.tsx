import { CheckCircle2, Copy, RefreshCw, XCircle } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import { renderHostTemplates, type RenderedTemplateFile } from "../../lib/api/templates";
import { copyTextToClipboard } from "../../lib/clipboard";
import { formatBytes } from "../../lib/format";
import { Button } from "../primitives/Button";
import { Drawer } from "../primitives/Drawer";
import { Select, type SelectOption } from "../primitives/Select";
import { StateView } from "../primitives/StateView";
import { useToast } from "../primitives/Toast";

export interface TemplatePreviewDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  clusterId: string;
  hostOptions: readonly SelectOption[];
}

export function TemplatePreviewDrawer({
  open,
  onOpenChange,
  clusterId,
  hostOptions,
}: TemplatePreviewDrawerProps) {
  const { pushToast } = useToast();
  const [selectedHost, setSelectedHost] = useState("");
  const [files, setFiles] = useState<RenderedTemplateFile[]>([]);
  const [activeFileName, setActiveFileName] = useState("");
  const [rendering, setRendering] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const runRender = useCallback(
    async (host: string) => {
      if (!clusterId || !host) {
        return;
      }
      setRendering(true);
      setError(null);
      try {
        const res = await renderHostTemplates(clusterId, host, ["all"]);
        setFiles(res.files);
        setActiveFileName((prev) =>
          prev && res.files.some((f) => f.name === prev) ? prev : (res.files[0]?.name ?? ""),
        );
      } catch (err) {
        setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "模板渲染失败");
      } finally {
        setRendering(false);
      }
    },
    [clusterId],
  );

  useEffect(() => {
    if (!open) {
      return;
    }
    const nextHost =
      selectedHost && hostOptions.some((h) => h.value === selectedHost)
        ? selectedHost
        : (hostOptions[0]?.value ?? "");
    setSelectedHost(nextHost);
    if (nextHost) {
      void runRender(nextHost);
    } else {
      setFiles([]);
      setActiveFileName("");
    }
  }, [open, hostOptions, selectedHost, runRender]);

  const activeFile = useMemo(
    () => files.find((f) => f.name === activeFileName) ?? files[0] ?? null,
    [files, activeFileName],
  );

  return (
    <Drawer
      open={open}
      onOpenChange={onOpenChange}
      title="配置渲染预览"
      side="right"
      widthClass="max-w-5xl"
      footer={
        <Button variant="secondary" size="sm" onClick={() => onOpenChange(false)}>
          关闭
        </Button>
      }
    >
      <div className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="w-64">
            <Select
              ariaLabel="目标节点"
              value={selectedHost}
              options={hostOptions}
              disabled={hostOptions.length === 0 || rendering}
              placeholder="—"
              onChange={(h) => {
                setSelectedHost(h);
                void runRender(h);
              }}
            />
          </div>
          <div className="flex items-center gap-1.5">
            <Button
              variant="secondary"
              size="sm"
              icon={<Copy size={13} />}
              disabled={!activeFile}
              onClick={() =>
                activeFile &&
                void copyTextToClipboard(activeFile.content).then((ok) =>
                  pushToast(ok ? "success" : "error", ok ? "已复制" : "复制失败"),
                )
              }
            >
              复制
            </Button>
            <Button
              variant="secondary"
              size="sm"
              icon={<RefreshCw size={13} />}
              disabled={!selectedHost || rendering}
              onClick={() => void runRender(selectedHost)}
            >
              重新渲染
            </Button>
          </div>
        </div>

        <StateView
          loading={rendering}
          error={error}
          empty={hostOptions.length === 0}
          emptyTitle="暂无可渲染节点"
          onRetry={() => selectedHost && void runRender(selectedHost)}
        >
          {files.length > 0 ? (
            <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
              <div className="lg:col-span-4 space-y-1 max-h-[600px] overflow-y-auto">
                {files.map((file) => {
                  const selected = file.name === activeFile?.name;
                  const byteCount = new TextEncoder().encode(file.content).length;
                  return (
                    <button
                      key={file.name}
                      type="button"
                      onClick={() => setActiveFileName(file.name)}
                      className={`relative w-full pl-3.5 pr-2.5 py-2 rounded-lg text-left flex items-center justify-between gap-2 cursor-pointer transition-colors ${
                        selected ? "" : "rtkk-nav-item"
                      }`}
                      style={
                        selected
                          ? { backgroundColor: "var(--sidebar-active)", color: "var(--xblue)" }
                          : { backgroundColor: "transparent", color: "var(--text)" }
                      }
                    >
                      {selected ? (
                        <span
                          aria-hidden="true"
                          className="absolute left-1 top-2 bottom-2 w-[2.5px] rounded-full"
                          style={{ backgroundColor: "var(--accent)" }}
                        />
                      ) : null}
                      <div className="min-w-0">
                        <div className="font-mono-code text-xs font-semibold truncate">
                          {file.name}
                        </div>
                        <div
                          className="text-[11px] font-mono-code tabular-nums truncate"
                          style={{ color: "var(--text-muted)" }}
                        >
                          {file.format.toUpperCase()} · {formatBytes(byteCount)}
                        </div>
                      </div>
                      {file.syntax_valid ? (
                        <CheckCircle2 size={14} style={{ color: "var(--success)" }} />
                      ) : (
                        <XCircle size={14} style={{ color: "var(--danger)" }} />
                      )}
                    </button>
                  );
                })}
              </div>

              <div className="lg:col-span-8 min-w-0">
                {activeFile ? (
                  <div className="park-panel overflow-hidden">
                    <div
                      className="px-3.5 py-2 border-b flex items-center justify-between gap-2"
                      style={{
                        backgroundColor: "var(--surface)",
                        borderColor: "var(--border-subtle)",
                      }}
                    >
                      <span className="font-mono-code text-xs font-semibold truncate">
                        {activeFile.name}
                      </span>
                      <span
                        className={`park-badge shrink-0 ${
                          activeFile.syntax_valid ? "park-badge-ok" : "park-badge-err"
                        }`}
                      >
                        {activeFile.syntax_valid ? "语法合法" : "语法异常"}
                      </span>
                    </div>
                    {activeFile.validation_error ? (
                      <div
                        className="px-3.5 py-2 text-xs border-b font-mono-code"
                        style={{
                          borderColor: "var(--status-err-border)",
                          color: "var(--status-err-fg)",
                          backgroundColor: "var(--status-err-bg)",
                        }}
                      >
                        {activeFile.validation_error}
                      </div>
                    ) : null}
                    <pre
                      className="m-0 p-3.5 overflow-x-auto max-h-[560px] overflow-y-auto font-mono-code text-xs leading-relaxed"
                      style={{ backgroundColor: "var(--bg)", color: "var(--text)" }}
                    >
                      <code>{activeFile.content}</code>
                    </pre>
                  </div>
                ) : null}
              </div>
            </div>
          ) : null}
        </StateView>
      </div>
    </Drawer>
  );
}
