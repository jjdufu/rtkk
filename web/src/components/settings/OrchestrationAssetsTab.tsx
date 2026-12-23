import {
  Download,
  FileDiff,
  FileUp,
  MoreHorizontal,
  RotateCcw,
  Save,
  ShieldAlert,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import {
  fetchAssetDetail,
  fetchAssets,
  importAssetsBundle,
  importAssetsYaml,
  resetAllAssets,
  resetAssetOverride,
  saveAssetOverride,
  triggerAssetsExport,
  type AssetSummaryItem,
  type EffectiveAssetDetail,
} from "../../lib/api/assets";
import { ApiClientError } from "../../lib/api/client";
import type { AssetKind } from "../../lib/api/enums";
import { Button, IconButton } from "../primitives/Button";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { Dialog } from "../primitives/Dialog";
import { DropdownMenu } from "../primitives/DropdownMenu";
import { StateView } from "../primitives/StateView";
import { useToast } from "../primitives/Toast";

type AssetGroupKey = "Playbooks" | "Roles" | "Templates" | "Specs";

const GROUP_LABELS: Readonly<Record<AssetGroupKey, string>> = {
  Playbooks: "编排剧本",
  Roles: "角色任务",
  Templates: "配置模板",
  Specs: "镜像清单",
};

function assetGroupOf(kind: AssetKind): AssetGroupKey {
  switch (kind) {
    case "playbook":
      return "Playbooks";
    case "role_tasks":
    case "role_defaults":
      return "Roles";
    case "template":
      return "Templates";
    case "images_spec":
      return "Specs";
  }
}

const GROUP_ORDER: readonly AssetGroupKey[] = ["Playbooks", "Roles", "Templates", "Specs"];

interface DiffRow {
  kind: "same" | "add" | "del";
  text: string;
}

function computeLineDiff(baseline: string, current: string): DiffRow[] {
  const a = baseline.split("\n");
  const b = current.split("\n");
  const n = a.length;
  const m = b.length;
  if (n * m > 400_000) {
    const maxLen = Math.max(n, m);
    const fallback: DiffRow[] = [];
    for (let i = 0; i < maxLen; i += 1) {
      const left = a[i];
      const right = b[i];
      if (left === right && left !== undefined) {
        fallback.push({ kind: "same", text: left });
      } else {
        if (left !== undefined) fallback.push({ kind: "del", text: left });
        if (right !== undefined) fallback.push({ kind: "add", text: right });
      }
    }
    return fallback;
  }

  const dp: Uint32Array[] = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
  for (let i = n - 1; i >= 0; i -= 1) {
    const row = dp[i]!;
    const nextRow = dp[i + 1]!;
    for (let j = m - 1; j >= 0; j -= 1) {
      row[j] =
        a[i] === b[j]
          ? (nextRow[j + 1] ?? 0) + 1
          : Math.max(nextRow[j] ?? 0, row[j + 1] ?? 0);
    }
  }

  const rows: DiffRow[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      rows.push({ kind: "same", text: a[i]! });
      i += 1;
      j += 1;
    } else if ((dp[i + 1]?.[j] ?? 0) >= (dp[i]?.[j + 1] ?? 0)) {
      rows.push({ kind: "del", text: a[i]! });
      i += 1;
    } else {
      rows.push({ kind: "add", text: b[j]! });
      j += 1;
    }
  }
  while (i < n) {
    rows.push({ kind: "del", text: a[i]! });
    i += 1;
  }
  while (j < m) {
    rows.push({ kind: "add", text: b[j]! });
    j += 1;
  }
  return rows;
}

export function OrchestrationAssetsTab() {
  const { pushToast } = useToast();

  const [items, setItems] = useState<AssetSummaryItem[]>([]);
  const [overriddenCount, setOverriddenCount] = useState(0);
  const [driftedCount, setDriftedCount] = useState(0);
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [detail, setDetail] = useState<EffectiveAssetDetail | null>(null);
  const [draftContent, setDraftContent] = useState("");
  const [draftNote, setDraftNote] = useState("");
  const [showDiff, setShowDiff] = useState(false);

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [resettingOne, setResettingOne] = useState(false);

  const [importOpen, setImportOpen] = useState(false);
  const [importRaw, setImportRaw] = useState("");
  const [importing, setImporting] = useState(false);
  const importFileRef = useRef<HTMLInputElement | null>(null);

  const [resetAllOpen, setResetAllOpen] = useState(false);
  const [resettingAll, setResettingAll] = useState(false);

  const loadList = useCallback(async (preferPath?: string) => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchAssets();
      setItems(res.items);
      setOverriddenCount(res.overridden_count);
      setDriftedCount(res.drifted_count);
      setSelectedPath((prev) => {
        if (preferPath && res.items.some((i) => i.asset_path === preferPath)) {
          return preferPath;
        }
        if (prev && res.items.some((i) => i.asset_path === prev)) {
          return prev;
        }
        return res.items[0]?.asset_path ?? null;
      });
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "编排资产加载失败");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadList();
  }, [loadList]);

  useEffect(() => {
    if (!selectedPath) {
      setDetail(null);
      return;
    }
    let cancelled = false;
    setSaveError(null);
    fetchAssetDetail(selectedPath)
      .then((res) => {
        if (cancelled) {
          return;
        }
        setDetail(res);
        setDraftContent(res.effective_content);
        setDraftNote(res.override_note ?? "");
      })
      .catch((err) => {
        if (!cancelled) {
          pushToast("error", err instanceof ApiClientError ? err.message : "读取资产失败");
        }
      });
    return () => {
      cancelled = true;
    };
  }, [selectedPath, pushToast]);

  const grouped = useMemo(() => {
    const map = new Map<AssetGroupKey, AssetSummaryItem[]>();
    for (const key of GROUP_ORDER) {
      map.set(key, []);
    }
    for (const item of items) {
      const grp = assetGroupOf(item.kind);
      map.get(grp)?.push(item);
    }
    return map;
  }, [items]);

  const hasUnsavedChanges = useMemo(() => {
    if (!detail) {
      return false;
    }
    return draftContent !== detail.effective_content || draftNote.trim() !== (detail.override_note ?? "").trim();
  }, [detail, draftContent, draftNote]);

  const diffRows = useMemo(
    () => (showDiff && detail ? computeLineDiff(detail.builtin_content, draftContent) : []),
    [showDiff, detail, draftContent],
  );

  const handleSaveOverride = async () => {
    if (!selectedPath) {
      return;
    }
    setSaving(true);
    setSaveError(null);
    try {
      const updated = await saveAssetOverride(selectedPath, {
        content: draftContent,
        note: draftNote.trim(),
      });
      setDetail(updated);
      pushToast("success", `已保存覆写 ${selectedPath}`);
      await loadList(selectedPath);
    } catch (err) {
      const msg = err instanceof ApiClientError ? err.message : "校验或保存失败";
      setSaveError(msg);
      pushToast("error", msg);
    } finally {
      setSaving(false);
    }
  };

  const handleResetOne = async () => {
    if (!selectedPath) {
      return;
    }
    setResettingOne(true);
    setSaveError(null);
    try {
      await resetAssetOverride(selectedPath);
      pushToast("success", `已恢复默认 ${selectedPath}`);
      const reloaded = await fetchAssetDetail(selectedPath);
      setDetail(reloaded);
      setDraftContent(reloaded.effective_content);
      setDraftNote("");
      await loadList(selectedPath);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "恢复默认失败");
    } finally {
      setResettingOne(false);
    }
  };

  const handleImportFilePick = async (evt: ChangeEvent<HTMLInputElement>) => {
    const f = evt.target.files?.[0];
    if (!f) {
      return;
    }
    try {
      setImportRaw(await f.text());
    } catch {
      pushToast("error", "文件读取失败");
    } finally {
      evt.target.value = "";
    }
  };

  const handleImportSubmit = async () => {
    const raw = importRaw.trim();
    if (!raw) {
      pushToast("error", "导入内容不能为空");
      return;
    }
    setImporting(true);
    try {
      const res = raw.startsWith("{")
        ? await importAssetsBundle(
            JSON.parse(raw) as { assets: Record<string, string>; note?: string },
          )
        : await importAssetsYaml(raw);
      setImportOpen(false);
      setImportRaw("");
      pushToast("success", `已导入 ${res.imported} 项覆写`);
      await loadList(selectedPath ?? undefined);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "批量导入失败");
    } finally {
      setImporting(false);
    }
  };

  const handleResetAll = async () => {
    setResettingAll(true);
    try {
      const res = await resetAllAssets();
      setResetAllOpen(false);
      pushToast("success", `已重置 ${res.reset_count} 项覆写`);
      await loadList(selectedPath ?? undefined);
      if (selectedPath) {
        const reloaded = await fetchAssetDetail(selectedPath);
        setDetail(reloaded);
        setDraftContent(reloaded.effective_content);
        setDraftNote("");
      }
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "全部重置失败");
    } finally {
      setResettingAll(false);
    }
  };

  return (
    <div className="space-y-3 flex-1 flex flex-col min-h-0">
      <StateView loading={loading} error={error} onRetry={() => void loadList()}>
        <div
          className="park-card grid grid-cols-1 lg:grid-cols-12 overflow-hidden flex-1 min-h-0"
          style={{ borderColor: "var(--glass-surface-border)" }}
        >
          <div
            className="lg:col-span-4 flex flex-col min-h-0 border-b lg:border-b-0 lg:border-r"
            style={{ borderColor: "var(--border-subtle)" }}
          >
            <div
              className="min-h-[44px] px-3 py-2 border-b flex items-center justify-between gap-2 shrink-0"
              style={{
                backgroundColor: "var(--surface)",
                borderColor: "var(--border-subtle)",
              }}
            >
              <div className="flex items-center gap-2 min-w-0">
                <span className="text-xs font-semibold shrink-0">编排文件</span>
                <span
                  className="text-[11px] font-mono-code tabular-nums shrink-0"
                  style={{ color: "var(--text-muted)" }}
                  title={`共 ${items.length} 份官方编排`}
                >
                  {items.length} 份
                </span>
                {overriddenCount > 0 ? (
                  <span className="park-badge park-badge-warn shrink-0">覆写 {overriddenCount}</span>
                ) : null}
                {driftedCount > 0 ? (
                  <span className="park-badge park-badge-err shrink-0">漂移 {driftedCount}</span>
                ) : null}
              </div>
              <DropdownMenu
                trigger={
                  <IconButton size="sm" aria-label="编排操作" title="编排操作">
                    <MoreHorizontal size={14} />
                  </IconButton>
                }
                items={[
                  {
                    key: "import",
                    label: "导入覆盖",
                    icon: <FileUp size={13} />,
                    onSelect: () => setImportOpen(true),
                  },
                  {
                    key: "export",
                    label: "导出全部",
                    icon: <Download size={13} />,
                    onSelect: () => triggerAssetsExport(false, "json"),
                  },
                  {
                    key: "reset-all",
                    label: "全部重置",
                    icon: <RotateCcw size={13} />,
                    danger: true,
                    disabled: overriddenCount === 0,
                    dividerBefore: true,
                    onSelect: () => setResetAllOpen(true),
                  },
                ]}
              />
            </div>

            <div className="p-2 space-y-3 max-h-[300px] lg:max-h-[calc(100vh-140px)] overflow-y-auto">
              {GROUP_ORDER.map((group) => {
                const groupItems = grouped.get(group) ?? [];
                if (groupItems.length === 0) {
                  return null;
                }
                return (
                  <div key={group} className="space-y-0.5">
                    <div
                      className="text-[11px] font-semibold px-2 py-1 tabular-nums"
                      style={{ color: "var(--text-muted)" }}
                    >
                      {GROUP_LABELS[group]} ({groupItems.length})
                    </div>
                    <div className="space-y-0.5">
                      {groupItems.map((item) => {
                        const active = item.asset_path === selectedPath;
                        const showBadge = item.base_drifted || item.is_overridden;
                        const badgeText = item.base_drifted ? "基线变更" : "已覆写";
                        const badgeCls = item.base_drifted ? "park-badge-err" : "park-badge-warn";
                        return (
                          <button
                            key={item.asset_path}
                            type="button"
                            onClick={() => setSelectedPath(item.asset_path)}
                            data-testid={`asset-item-${item.asset_path}`}
                            title={item.asset_path}
                            className="w-full text-left px-2.5 py-1.5 rounded-md flex items-center justify-between gap-2 cursor-pointer transition-colors rtkk-nav-item"
                            style={
                              active
                                ? {
                                    backgroundColor: "var(--xblue-soft)",
                                    color: "var(--xblue)",
                                    fontWeight: 500,
                                  }
                                : { color: "var(--text)" }
                            }
                          >
                            <span className="font-mono-code text-xs truncate">{item.asset_path}</span>
                            {showBadge ? (
                              <span className={`park-badge shrink-0 ${badgeCls}`}>{badgeText}</span>
                            ) : null}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>

          <div className="lg:col-span-8 flex flex-col min-w-0 min-h-0">
            {detail ? (
              <>
                <div
                  className="min-h-[44px] px-3.5 py-2 border-b flex flex-wrap items-center justify-between gap-2 shrink-0"
                  style={{
                    backgroundColor: "var(--surface)",
                    borderColor: "var(--border-subtle)",
                  }}
                >
                  <div className="flex flex-wrap items-center gap-2 min-w-0">
                    <span className="font-mono-code text-xs font-semibold truncate">
                      {detail.asset_path}
                    </span>
                    <span
                      className={`park-badge ${
                        detail.base_drifted
                          ? "park-badge-err"
                          : detail.is_overridden
                            ? "park-badge-warn"
                            : ""
                      }`}
                    >
                      {detail.base_drifted
                        ? "基线变更"
                        : detail.is_overridden
                          ? "已覆写"
                          : "官方默认"}
                    </span>
                    {hasUnsavedChanges ? (
                      <span className="park-badge park-badge-blue">未保存</span>
                    ) : null}
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={<FileDiff size={12} />}
                      onClick={() => setShowDiff((v) => !v)}
                    >
                      {showDiff ? "编辑源码" : "基线对比"}
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={<RotateCcw size={12} />}
                      disabled={!detail.is_overridden || resettingOne}
                      onClick={() => void handleResetOne()}
                      data-testid="reset-asset-btn"
                    >
                      {resettingOne ? "恢复中…" : "恢复默认"}
                    </Button>
                    <Button
                      variant="primary"
                      size="sm"
                      icon={<Save size={12} />}
                      disabled={saving || !hasUnsavedChanges}
                      onClick={() => void handleSaveOverride()}
                      data-testid="save-asset-btn"
                    >
                      {saving ? "校验保存中…" : "保存"}
                    </Button>
                  </div>
                </div>

                <div className="p-3.5 space-y-3 flex-1 flex flex-col min-h-0">
                  {saveError ? (
                    <div
                      className="park-card p-3 flex items-start gap-2 text-xs shrink-0"
                      style={{
                        borderColor: "var(--status-err-border)",
                        color: "var(--danger)",
                      }}
                      data-testid="asset-validation-error"
                    >
                      <ShieldAlert size={14} className="shrink-0 mt-0.5" />
                      <span className="font-mono-code break-all">{saveError}</span>
                    </div>
                  ) : null}

                  <div className="shrink-0">
                    <label htmlFor="asset-override-note" className="block mb-1 text-xs font-medium">
                      覆写备注
                    </label>
                    <input
                      id="asset-override-note"
                      type="text"
                      value={draftNote}
                      onChange={(e) => setDraftNote(e.target.value)}
                      placeholder="custom-annotation"
                      className="park-input"
                    />
                  </div>

                  {showDiff ? (
                    <div
                      className="rounded-lg border overflow-x-auto flex-1 h-[calc(100vh-250px)] min-h-[400px] overflow-y-auto font-mono-code text-xs p-3 space-y-0.5"
                      style={{
                        borderColor: "var(--border)",
                        backgroundColor: "var(--bg)",
                      }}
                    >
                      {diffRows.map((row, idx) => (
                        <div
                          key={idx}
                          className="whitespace-pre px-1.5 rounded-xs"
                          style={
                            row.kind === "add"
                              ? { backgroundColor: "color-mix(in srgb, var(--success) 16%, transparent)" }
                              : row.kind === "del"
                                ? { backgroundColor: "color-mix(in srgb, var(--danger) 16%, transparent)" }
                                : undefined
                          }
                        >
                          {row.kind === "add" ? "+ " : row.kind === "del" ? "- " : "  "}
                          {row.text}
                        </div>
                      ))}
                    </div>
                  ) : (
                    <textarea
                      value={draftContent}
                      onChange={(e) => setDraftContent(e.target.value)}
                      aria-label="编排源码"
                      className="park-textarea font-mono-code text-xs flex-1 h-[calc(100vh-250px)] min-h-[400px] resize-y"
                      data-testid="asset-editor-textarea"
                    />
                  )}
                </div>
              </>
            ) : null}
          </div>
        </div>
      </StateView>

      <Dialog
        open={importOpen}
        onOpenChange={setImportOpen}
        title="导入编排覆盖"
        maxWidthClass="max-w-xl"
        footer={
          <>
            <Button variant="secondary" disabled={importing} onClick={() => setImportOpen(false)}>
              取消
            </Button>
            <Button variant="primary" disabled={importing} onClick={() => void handleImportSubmit()}>
              {importing ? "导入中…" : "导入"}
            </Button>
          </>
        }
      >
        <div className="space-y-3">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium">覆写内容 (JSON / YAML)</span>
            <input
              ref={importFileRef}
              type="file"
              accept=".json,.yaml,.yml"
              className="hidden"
              onChange={(e) => void handleImportFilePick(e)}
            />
            <Button
              variant="secondary"
              size="sm"
              icon={<FileUp size={13} />}
              onClick={() => importFileRef.current?.click()}
            >
              读取文件
            </Button>
          </div>
          <textarea
            rows={12}
            value={importRaw}
            onChange={(e) => setImportRaw(e.target.value)}
            placeholder={'{"assets": {"templates/kube-vip.yaml.gtmpl": "..."}}'}
            className="park-textarea font-mono-code"
          />
        </div>
      </Dialog>

      <ConfirmModal
        open={resetAllOpen}
        onOpenChange={setResetAllOpen}
        title="全部重置"
        consequence={`清除全部用户覆写，恢复为当前二进制内嵌的 ${items.length} 份官方编排资产。`}
        confirmLabel="重置"
        danger
        busy={resettingAll}
        onConfirm={() => void handleResetAll()}
      />
    </div>
  );
}
