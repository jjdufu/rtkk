import { Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import {
  deleteClusterManifest,
  fetchClusterManifests,
  putClusterManifest,
  type ClusterManifestRecord,
} from "../../lib/api/clusters";
import { formatTimestampMs } from "../../lib/format";
import { Button } from "../primitives/Button";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { DataTable, type DataTableColumn } from "../primitives/DataTable";
import { StateView } from "../primitives/StateView";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

export interface ClusterManifestsPanelProps {
  clusterId: string;
  onMutated?: () => void;
}

export function ClusterManifestsPanel({ clusterId, onMutated }: ClusterManifestsPanelProps) {
  const { pushToast } = useToast();
  const [items, setItems] = useState<ClusterManifestRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [name, setName] = useState("");
  const [applyOrder, setApplyOrder] = useState("100");
  const [enabled, setEnabled] = useState(true);
  const [isTemplate, setIsTemplate] = useState(false);
  const [content, setContent] = useState("");
  const [saving, setSaving] = useState(false);
  const [deleteName, setDeleteName] = useState<string | null>(null);

  const loadManifests = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchClusterManifests(clusterId);
      setItems(res.items);
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "清单列表读取失败");
    } finally {
      setLoading(false);
    }
  }, [clusterId]);

  useEffect(() => {
    void loadManifests();
  }, [loadManifests]);

  const handleSelectRow = (row: ClusterManifestRecord) => {
    setName(row.name);
    setApplyOrder(String(row.apply_order));
    setEnabled(row.enabled);
    setIsTemplate(row.is_template);
    setContent(row.content);
  };

  const handleNewBlank = () => {
    setName("");
    setApplyOrder("100");
    setEnabled(true);
    setIsTemplate(false);
    setContent("");
  };

  const handleSave = async () => {
    const trimmedName = name.trim();
    if (!trimmedName || !content.trim()) {
      pushToast("error", "清单名称与内容不能为空");
      return;
    }
    const orderNum = Number.parseInt(applyOrder.trim() || "100", 10);
    setSaving(true);
    try {
      await putClusterManifest(clusterId, trimmedName, {
        content,
        enabled,
        is_template: isTemplate,
        apply_order: Number.isFinite(orderNum) ? orderNum : 100,
      });
      await loadManifests();
      onMutated?.();
      pushToast("success", `清单 ${trimmedName} 已保存`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "清单保存失败");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!deleteName) {
      return;
    }
    setSaving(true);
    try {
      await deleteClusterManifest(clusterId, deleteName);
      if (name === deleteName) {
        handleNewBlank();
      }
      setDeleteName(null);
      await loadManifests();
      onMutated?.();
      pushToast("success", "清单已删除");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "清单删除失败");
    } finally {
      setSaving(false);
    }
  };

  const columns: DataTableColumn<ClusterManifestRecord>[] = [
    {
      key: "order",
      header: "顺序",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{r.apply_order}</span>,
    },
    {
      key: "name",
      header: "名称",
      render: (r) => (
        <button
          type="button"
          onClick={() => handleSelectRow(r)}
          className="font-mono-code text-xs font-medium cursor-pointer underline-offset-2 hover:underline text-left"
          style={{ color: name === r.name ? "var(--accent)" : "var(--text)" }}
        >
          {r.name}
        </button>
      ),
    },
    {
      key: "flags",
      header: "模式",
      render: (r) => (
        <div className="flex flex-wrap gap-1">
          <span className={`park-badge ${r.enabled ? "park-badge-ok" : ""}`}>
            {r.enabled ? "启用" : "停用"}
          </span>
          {r.is_template ? <span className="park-badge font-mono-code">gtmpl</span> : null}
        </div>
      ),
    },
    {
      key: "sha",
      header: "摘要 / 更新",
      tabularNums: true,
      render: (r) => (
        <span className="font-mono-code text-[11px]" style={{ color: "var(--text-muted)" }}>
          {r.content_sha256.slice(0, 12)} · {formatTimestampMs(r.updated_at_ms)}
        </span>
      ),
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      render: (r) => (
        <Button
          variant="ghost"
          size="sm"
          icon={<Trash2 size={12} />}
          onClick={() => setDeleteName(r.name)}
        >
          删除
        </Button>
      ),
    },
  ];

  return (
    <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
      <div className="lg:col-span-6 space-y-2.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-semibold">集群自定义清单</span>
          <Button variant="secondary" size="sm" icon={<Plus size={13} />} onClick={handleNewBlank}>
            新建清单
          </Button>
        </div>
        <StateView loading={loading} error={error} onRetry={() => void loadManifests()}>
          <DataTable
            rows={items}
            getRowKey={(r) => r.name}
            columns={columns}
            emptyText="暂无自定义清单"
          />
        </StateView>
      </div>

      <div className="lg:col-span-6 park-card p-4 space-y-3" data-testid="manifest-editor-card">
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <div className="sm:col-span-2">
            <label htmlFor="manifest-name" className="block mb-1 text-xs font-medium">
              清单文件名
            </label>
            <input
              id="manifest-name"
              type="text"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="10-ingress-nginx.yaml"
              className="park-input font-mono-code"
            />
          </div>
          <div>
            <label htmlFor="manifest-order" className="block mb-1 text-xs font-medium">
              应用顺序
            </label>
            <input
              id="manifest-order"
              type="number"
              value={applyOrder}
              onChange={(e) => setApplyOrder(e.target.value)}
              placeholder="100"
              className="park-input tabular-nums font-mono-code"
            />
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-6">
          <Switch inline checked={enabled} onChange={setEnabled} label="启用" />
          <Switch inline checked={isTemplate} onChange={setIsTemplate} label="gtmpl 模板渲染" />
        </div>

        <div>
          <label htmlFor="manifest-content" className="block mb-1 text-xs font-medium">
            YAML / gtmpl 内容
          </label>
          <textarea
            id="manifest-content"
            rows={10}
            value={content}
            onChange={(e) => setContent(e.target.value)}
            placeholder={"apiVersion: v1\nkind: Namespace\nmetadata:\n  name: app-system"}
            className="park-textarea"
          />
        </div>

        <div className="flex justify-end">
          <Button variant="primary" size="sm" disabled={saving} onClick={() => void handleSave()}>
            {saving ? "保存中…" : "保存清单"}
          </Button>
        </div>
      </div>

      <ConfirmModal
        open={deleteName !== null}
        onOpenChange={(open) => {
          if (!open) {
            setDeleteName(null);
          }
        }}
        title="删除清单"
        consequence={
          <span>
            将删除自定义清单 <code className="font-mono-code">{deleteName ?? ""}</code>。
          </span>
        }
        confirmLabel="删除"
        cancelLabel="取消"
        danger
        busy={saving}
        onConfirm={() => void handleDelete()}
      />
    </div>
  );
}
