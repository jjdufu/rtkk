import { FileUp, KeyRound, Plus, ShieldCheck, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ChangeEvent } from "react";
import { ApiClientError } from "../../lib/api/client";
import {
  deleteClusterManifest,
  deleteClusterRegistryCa,
  deleteClusterSshKey,
  fetchClusterManifests,
  putClusterManifest,
  putClusterRegistryCa,
  putClusterSshKey,
  type ClusterManifestRecord,
} from "../../lib/api/clusters";
import { formatTimestampMs } from "../../lib/format";
import { Button } from "../primitives/Button";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { DataTable, type DataTableColumn } from "../primitives/DataTable";
import { StateView } from "../primitives/StateView";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

export interface ClusterSecretsPanelProps {
  clusterId: string;
  secretFingerprints: Record<string, string>;
  onSecretsUpdated: () => Promise<void>;
}

export function ClusterSecretsPanel({
  clusterId,
  secretFingerprints,
  onSecretsUpdated,
}: ClusterSecretsPanelProps) {
  const { pushToast } = useToast();

  const [sshKeyPem, setSshKeyPem] = useState("");
  const [sshPassphrase, setSshPassphrase] = useState("");
  const [savingSsh, setSavingSsh] = useState(false);
  const [confirmDeleteSsh, setConfirmDeleteSsh] = useState(false);
  const sshFileRef = useRef<HTMLInputElement | null>(null);

  const [caPem, setCaPem] = useState("");
  const [savingCa, setSavingCa] = useState(false);
  const [confirmDeleteCa, setConfirmDeleteCa] = useState(false);
  const caFileRef = useRef<HTMLInputElement | null>(null);

  const sshFp = secretFingerprints["ssh_private_key"] ?? "";
  const sshPassFp = secretFingerprints["ssh_private_key_passphrase"] ?? "";
  const caFp = secretFingerprints["registry_ca_crt"] ?? "";

  const handleReadPemFile = async (
    evt: ChangeEvent<HTMLInputElement>,
    setter: (val: string) => void,
  ) => {
    const file = evt.target.files?.[0];
    if (!file) {
      return;
    }
    try {
      setter(await file.text());
    } catch {
      pushToast("error", "文件读取失败");
    } finally {
      evt.target.value = "";
    }
  };

  const handleSaveSsh = async () => {
    if (!sshKeyPem.trim()) {
      pushToast("error", "私钥内容不能为空");
      return;
    }
    setSavingSsh(true);
    try {
      const res = await putClusterSshKey(clusterId, {
        private_key_pem: sshKeyPem,
        passphrase: sshPassphrase.length > 0 ? sshPassphrase : undefined,
      });
      setSshKeyPem("");
      setSshPassphrase("");
      await onSecretsUpdated();
      pushToast("success", `SSH 私钥已托管 (${res.fingerprint})`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "SSH 私钥保存失败");
    } finally {
      setSavingSsh(false);
    }
  };

  const handleDeleteSsh = async () => {
    setSavingSsh(true);
    try {
      await deleteClusterSshKey(clusterId);
      setConfirmDeleteSsh(false);
      await onSecretsUpdated();
      pushToast("success", "SSH 私钥已移除");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "SSH 私钥移除失败");
    } finally {
      setSavingSsh(false);
    }
  };

  const handleSaveCa = async () => {
    if (!caPem.trim()) {
      pushToast("error", "CA 证书内容不能为空");
      return;
    }
    setSavingCa(true);
    try {
      const res = await putClusterRegistryCa(clusterId, caPem);
      setCaPem("");
      await onSecretsUpdated();
      pushToast("success", `私库 CA 已托管 (${res.fingerprint})`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "私库 CA 保存失败");
    } finally {
      setSavingCa(false);
    }
  };

  const handleDeleteCa = async () => {
    setSavingCa(true);
    try {
      await deleteClusterRegistryCa(clusterId);
      setConfirmDeleteCa(false);
      await onSecretsUpdated();
      pushToast("success", "私库 CA 已移除");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "私库 CA 移除失败");
    } finally {
      setSavingCa(false);
    }
  };

  return (
    <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <div className="park-card p-4 space-y-3" data-testid="ssh-key-secret-card">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <KeyRound size={15} />
            <span className="text-sm font-semibold">SSH 私钥与口令</span>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {sshFp ? (
              <span
                className="park-badge font-mono-code tabular-nums text-[11px]"
                style={{ borderColor: "var(--success)" }}
              >
                已托管 · {sshFp}
              </span>
            ) : (
              <span className="park-badge text-[11px]">未托管</span>
            )}
            {sshPassFp ? (
              <span className="park-badge font-mono-code text-[11px]">含口令</span>
            ) : null}
          </div>
        </div>

        <div className="space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <label htmlFor="studio-ssh-pem" className="text-xs font-medium">
              私钥 PEM（只写不回显）
            </label>
            <div>
              <input
                ref={sshFileRef}
                type="file"
                accept=".pem,.key,text/plain"
                className="hidden"
                onChange={(e) => void handleReadPemFile(e, setSshKeyPem)}
              />
              <Button
                variant="secondary"
                size="sm"
                icon={<FileUp size={12} />}
                onClick={() => sshFileRef.current?.click()}
              >
                读取文件
              </Button>
            </div>
          </div>
          <textarea
            id="studio-ssh-pem"
            rows={6}
            value={sshKeyPem}
            onChange={(e) => setSshKeyPem(e.target.value)}
            placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
            className="park-textarea"
          />

          <div>
            <label htmlFor="studio-ssh-passphrase" className="block mb-1 text-xs font-medium">
              私钥口令（可选）
            </label>
            <input
              id="studio-ssh-passphrase"
              type="password"
              value={sshPassphrase}
              onChange={(e) => setSshPassphrase(e.target.value)}
              placeholder="passphrase"
              autoComplete="new-password"
              className="park-input font-mono-code"
            />
          </div>
        </div>

        <div className="flex items-center justify-between gap-2 pt-1">
          {sshFp ? (
            <Button
              variant="danger"
              size="sm"
              icon={<Trash2 size={13} />}
              disabled={savingSsh}
              onClick={() => setConfirmDeleteSsh(true)}
            >
              移除密钥
            </Button>
          ) : (
            <span />
          )}
          <Button
            variant="primary"
            size="sm"
            disabled={savingSsh || !sshKeyPem.trim()}
            onClick={() => void handleSaveSsh()}
          >
            {savingSsh ? "保存中…" : "保存密钥"}
          </Button>
        </div>
      </div>

      <div className="park-card p-4 space-y-3" data-testid="registry-ca-secret-card">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <ShieldCheck size={15} />
            <span className="text-sm font-semibold">私库 CA 证书</span>
          </div>
          {caFp ? (
            <span
              className="park-badge font-mono-code tabular-nums text-[11px]"
              style={{ borderColor: "var(--success)" }}
            >
              已托管 · {caFp}
            </span>
          ) : (
            <span className="park-badge text-[11px]">未托管</span>
          )}
        </div>

        <div className="space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <label htmlFor="studio-ca-pem" className="text-xs font-medium">
              CA 证书 PEM
            </label>
            <div>
              <input
                ref={caFileRef}
                type="file"
                accept=".crt,.pem,.cer,text/plain"
                className="hidden"
                onChange={(e) => void handleReadPemFile(e, setCaPem)}
              />
              <Button
                variant="secondary"
                size="sm"
                icon={<FileUp size={12} />}
                onClick={() => caFileRef.current?.click()}
              >
                读取文件
              </Button>
            </div>
          </div>
          <textarea
            id="studio-ca-pem"
            rows={8}
            value={caPem}
            onChange={(e) => setCaPem(e.target.value)}
            placeholder="-----BEGIN CERTIFICATE-----"
            className="park-textarea"
          />
        </div>

        <div className="flex items-center justify-between gap-2 pt-1">
          {caFp ? (
            <Button
              variant="danger"
              size="sm"
              icon={<Trash2 size={13} />}
              disabled={savingCa}
              onClick={() => setConfirmDeleteCa(true)}
            >
              移除证书
            </Button>
          ) : (
            <span />
          )}
          <Button
            variant="primary"
            size="sm"
            disabled={savingCa || !caPem.trim()}
            onClick={() => void handleSaveCa()}
          >
            {savingCa ? "保存中…" : "保存证书"}
          </Button>
        </div>
      </div>

      <ConfirmModal
        open={confirmDeleteSsh}
        onOpenChange={setConfirmDeleteSsh}
        title="移除 SSH 私钥"
        consequence={<span>将删除该集群加密存储的 SSH 私钥与私钥口令。</span>}
        confirmLabel="删除"
        cancelLabel="取消"
        danger
        busy={savingSsh}
        onConfirm={() => void handleDeleteSsh()}
      />

      <ConfirmModal
        open={confirmDeleteCa}
        onOpenChange={setConfirmDeleteCa}
        title="移除私库 CA"
        consequence={<span>将删除该集群加密存储的私库 CA 证书。</span>}
        confirmLabel="删除"
        cancelLabel="取消"
        danger
        busy={savingCa}
        onConfirm={() => void handleDeleteCa()}
      />
    </div>
  );
}

export interface ClusterManifestsPanelProps {
  clusterId: string;
}

export function ClusterManifestsPanel({ clusterId }: ClusterManifestsPanelProps) {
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
          <span
            className="park-badge text-[11px]"
            style={{ borderColor: r.enabled ? "var(--success)" : "var(--border)" }}
          >
            {r.enabled ? "启用" : "停用"}
          </span>
          {r.is_template ? <span className="park-badge font-mono-code text-[11px]">gtmpl</span> : null}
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
          <Switch checked={enabled} onChange={setEnabled} label="启用" />
          <Switch checked={isTemplate} onChange={setIsTemplate} label="gtmpl 模板渲染" />
        </div>

        <div>
          <label htmlFor="manifest-content" className="block mb-1 text-xs font-medium">
            YAML / gtmpl 内容
          </label>
          <textarea
            id="manifest-content"
            rows={12}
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
