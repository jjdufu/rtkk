import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  Download,
  KeyRound,
  RefreshCw,
  RotateCw,
  Search,
  ShieldCheck,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import type { ClusterRecord } from "../../lib/api/clusters";
import { startPlaybookOperation } from "../../lib/api/operations";
import {
  fetchBackupsList,
  fetchCertificates,
  fetchLiveClusterCertificates,
  triggerBackupsArchiveDownload,
  triggerKubeconfigDownload,
  verifyCertificate,
  type BackupItem,
  type CertificateItem,
  type LiveCertStatus,
  type LiveClusterCertItem,
  type LiveClusterCertsResponse,
  type VerifyCertificateResponse,
} from "../../lib/api/pki";
import { formatBytes, formatTimestampMs } from "../../lib/format";
import { Button, IconButton } from "../primitives/Button";
import { Checkbox } from "../primitives/Checkbox";
import { DataTable, type DataTableColumn } from "../primitives/DataTable";
import { Dialog } from "../primitives/Dialog";
import { Drawer } from "../primitives/Drawer";
import { Select, type SelectOption } from "../primitives/Select";
import { StateView } from "../primitives/StateView";
import { useToast } from "../primitives/Toast";

export interface ClusterCertsTabProps {
  cluster: ClusterRecord;
  onRenewStarted: (jobId: string) => void;
}

const RENEW_SCOPE_OPTIONS: readonly { readonly tag: string; readonly label: string }[] = [
  { tag: "k8s", label: "K8s 控制面" },
  { tag: "etcd", label: "External etcd" },
  { tag: "cilium", label: "Cilium Hubble" },
];

const RENEW_VALIDITY_PRESETS: readonly { readonly value: string; readonly label: string }[] = [
  { value: "", label: "沿用配置" },
  { value: "1y", label: "1 年" },
  { value: "3y", label: "3 年" },
  { value: "5y", label: "5 年" },
  { value: "10y", label: "10 年" },
  { value: "867240h", label: "99 年" },
];

function liveStatusLabel(status: LiveCertStatus): string {
  switch (status) {
    case "ok":
      return "正常";
    case "warn":
      return "即将到期";
    case "critical":
      return "危急";
    case "expired":
      return "已过期";
  }
}

function liveStatusBadgeClass(status: LiveCertStatus): string {
  switch (status) {
    case "ok":
      return "park-badge park-badge-ok";
    case "warn":
      return "park-badge park-badge-warn";
    case "critical":
    case "expired":
      return "park-badge park-badge-err";
  }
}

export function ClusterCertsTab({ cluster, onRenewStarted }: ClusterCertsTabProps) {
  const { pushToast } = useToast();
  const [pkiDrawerOpen, setPkiDrawerOpen] = useState(false);
  const [certs, setCerts] = useState<CertificateItem[]>([]);
  const [backups, setBackups] = useState<BackupItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [liveData, setLiveData] = useState<LiveClusterCertsResponse | null>(null);
  const [scanningLive, setScanningLive] = useState(false);
  const [backupQuery, setBackupQuery] = useState("");
  const [backupCategory, setBackupCategory] = useState("__all__");

  const [renewOpen, setRenewOpen] = useState(false);
  const [renewScopes, setRenewScopes] = useState<string[]>(["etcd", "k8s", "cilium"]);
  const [renewValidity, setRenewValidity] = useState("");
  const [renewing, setRenewing] = useState(false);

  const [verifyReport, setVerifyReport] = useState<{
    certPath: string;
    result: VerifyCertificateResponse;
  } | null>(null);

  const loadAll = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [certRes, bakRes] = await Promise.all([
        fetchCertificates(cluster.id),
        fetchBackupsList(cluster.id),
      ]);
      setCerts(certRes.items);
      setBackups(bakRes.items);
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "证书与备份读取失败");
    } finally {
      setLoading(false);
    }
  }, [cluster.id]);

  useEffect(() => {
    setLiveData(null);
    void loadAll();
  }, [loadAll]);

  const handleScanLive = async () => {
    setScanningLive(true);
    try {
      const res = await fetchLiveClusterCertificates(cluster.id);
      setLiveData(res);
      pushToast(
        res.host_errors.length > 0 ? "info" : "success",
        `已扫描 ${res.summary.scanned_hosts} 台节点 · 发现 ${res.summary.total} 份证书`,
      );
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "扫描节点证书失败");
    } finally {
      setScanningLive(false);
    }
  };

  const handleStartRenew = async () => {
    if (renewScopes.length === 0) {
      pushToast("error", "至少勾选一项续期范围");
      return;
    }
    setRenewing(true);
    try {
      const extraVars: Record<string, unknown> = {};
      if (renewValidity.trim()) {
        extraVars["cert_validity"] = renewValidity.trim();
      }
      const res = await startPlaybookOperation(cluster.id, {
        playbook: "renew-certs",
        tags: renewScopes,
        extra_vars: extraVars,
      });
      setRenewOpen(false);
      pushToast("success", `已启动证书滚动续期 (${res.job_id})`);
      onRenewStarted(res.job_id);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "启动续期任务失败");
    } finally {
      setRenewing(false);
    }
  };

  const handleVerify = async (item: CertificateItem) => {
    const keyGuess = item.has_matching_key
      ? item.rel_path.replace(/\.(crt|pem)$/i, ".key")
      : null;
    const matchingCa = certs.find(
      (c) => c.is_ca && c.cn === item.issuer && c.rel_path !== item.rel_path,
    );
    try {
      const res = await verifyCertificate(cluster.id, {
        cert_rel_path: item.rel_path,
        key_rel_path: keyGuess,
        ca_rel_path: matchingCa ? matchingCa.rel_path : null,
      });
      setVerifyReport({ certPath: item.rel_path, result: res });
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "证书校验失败");
    }
  };

  const liveColumns: DataTableColumn<LiveClusterCertItem>[] = [
    {
      key: "host",
      header: "节点",
      tabularNums: true,
      render: (c) => (
        <div className="font-mono-code text-xs">
          <div className="font-medium">{c.host}</div>
          <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
            {c.ip}
          </div>
        </div>
      ),
    },
    {
      key: "group",
      header: "作用域",
      render: (c) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {c.group}
        </span>
      ),
    },
    {
      key: "component",
      header: "组件",
      render: (c) => (
        <div className="min-w-0">
          <div className="font-mono-code text-xs font-medium">{c.component}</div>
          <div
            className="font-mono-code text-[11px] truncate"
            style={{ color: "var(--text-muted)" }}
          >
            {c.path}
          </div>
        </div>
      ),
    },
    {
      key: "type",
      header: "类型",
      render: (c) => (
        <span className="text-xs" style={{ color: "var(--text-muted)" }}>
          {c.is_ca ? "根 CA" : "叶证书"}
        </span>
      ),
    },
    {
      key: "cn",
      header: "CN / 签发方",
      render: (c) => (
        <div className="font-mono-code text-xs min-w-0">
          <div className="truncate">{c.cn}</div>
          <div className="text-[11px] truncate" style={{ color: "var(--text-muted)" }}>
            {c.issuer}
          </div>
        </div>
      ),
    },
    {
      key: "expiry",
      header: "到期 / 剩余",
      tabularNums: true,
      render: (c) => (
        <span className="font-mono-code text-xs tabular-nums">
          {c.not_after.slice(0, 10)} · {c.days_remaining} 天
        </span>
      ),
    },
    {
      key: "status",
      header: "状态",
      align: "right",
      render: (c) => (
        <span className={liveStatusBadgeClass(c.status)}>{liveStatusLabel(c.status)}</span>
      ),
    },
  ];

  const backupColumns: DataTableColumn<BackupItem>[] = [
    {
      key: "node",
      header: "节点",
      tabularNums: true,
      render: (b) => <span className="font-mono-code text-xs">{b.node_ip || "—"}</span>,
    },
    {
      key: "category",
      header: "分类",
      render: (b) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {b.category}
        </span>
      ),
    },
    {
      key: "path",
      header: "逻辑路径",
      render: (b) => <span className="font-mono-code text-xs">{b.rel_path}</span>,
    },
    {
      key: "sha256",
      header: "摘要",
      tabularNums: true,
      render: (b) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {b.sha256.slice(0, 12)}
        </span>
      ),
    },
    {
      key: "size",
      header: "体积",
      align: "right",
      tabularNums: true,
      render: (b) => <span className="font-mono-code text-xs">{formatBytes(b.size_bytes)}</span>,
    },
    {
      key: "mtime",
      header: "收集时间",
      align: "right",
      tabularNums: true,
      render: (b) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {formatTimestampMs(b.modified_ms)}
        </span>
      ),
    },
  ];

  const certColumns: DataTableColumn<CertificateItem>[] = [
    {
      key: "path",
      header: "逻辑路径",
      render: (c) => <span className="font-mono-code font-medium text-xs">{c.rel_path}</span>,
    },
    {
      key: "cn",
      header: "CN",
      render: (c) => <span className="font-mono-code text-xs">{c.cn}</span>,
    },
    {
      key: "type",
      header: "类型",
      render: (c) => (
        <span className="text-xs" style={{ color: "var(--text-muted)" }}>
          {c.is_ca ? "根 CA" : "叶证书"}
        </span>
      ),
    },
    {
      key: "expiry",
      header: "到期 / 剩余",
      tabularNums: true,
      render: (c) => (
        <span className="font-mono-code text-xs tabular-nums">
          {c.not_after.slice(0, 10)} · {c.days_remaining} 天
        </span>
      ),
    },
    {
      key: "key",
      header: "私钥",
      widthClass: "whitespace-nowrap",
      render: (c) => (
        <span className={`park-badge ${c.has_matching_key ? "park-badge-ok" : ""}`}>
          {c.has_matching_key ? "密文托管" : "仅公钥"}
        </span>
      ),
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      widthClass: "whitespace-nowrap",
      render: (c) => (
        <button
          type="button"
          onClick={() => void handleVerify(c)}
          className="inline-flex items-center gap-1 px-2.5 h-7 rounded-md text-xs font-medium cursor-pointer transition-colors rtkk-btn-ghost shrink-0"
          style={{ color: "var(--xblue)" }}
        >
          <CheckCircle2 size={13} />
          <span>校验链</span>
        </button>
      ),
    },
  ];

  const backupCategoryOptions = useMemo<SelectOption[]>(() => {
    const cats = Array.from(new Set(backups.map((b) => b.category))).sort();
    return [{ value: "__all__", label: "全部分类" }, ...cats.map((c) => ({ value: c, label: c }))];
  }, [backups]);

  const filteredBackups = useMemo(() => {
    const q = backupQuery.trim().toLowerCase();
    return backups.filter((b) => {
      if (backupCategory !== "__all__" && b.category !== backupCategory) {
        return false;
      }
      if (!q) {
        return true;
      }
      return (
        b.node_ip.toLowerCase().includes(q) ||
        b.rel_path.toLowerCase().includes(q) ||
        b.category.toLowerCase().includes(q)
      );
    });
  }, [backups, backupCategory, backupQuery]);

  const hasKubeconfig = backups.some((b) => b.category === "kubeconfig");

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div
          className="flex flex-wrap items-center gap-2.5 text-xs font-mono-code tabular-nums"
          style={{ color: "var(--text-muted)" }}
        >
          <span className="font-sans text-sm font-semibold" style={{ color: "var(--text)" }}>
            在线节点证书
          </span>
          {liveData ? (
            <>
              <span>正常 {liveData.summary.ok}</span>
              <span>预警 {liveData.summary.warn}</span>
              <span>危急/过期 {liveData.summary.critical + liveData.summary.expired}</span>
              {liveData.summary.min_leaf_days_remaining !== null ? (
                <span>叶最短 {liveData.summary.min_leaf_days_remaining} 天</span>
              ) : null}
              {liveData.summary.min_ca_days_remaining !== null ? (
                <span>CA 最短 {liveData.summary.min_ca_days_remaining} 天</span>
              ) : null}
            </>
          ) : (
            <span className="font-sans">未扫描</span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            variant="secondary"
            size="sm"
            icon={<ShieldCheck size={13} />}
            onClick={() => setPkiDrawerOpen(true)}
            data-testid="managed-pki-drawer-btn"
          >
            托管 PKI ({certs.length})
          </Button>
          <Button
            variant={liveData ? "secondary" : "primary"}
            size="sm"
            icon={<Activity size={13} />}
            disabled={scanningLive || !cluster.configured}
            onClick={() => void handleScanLive()}
          >
            {scanningLive ? "扫描中…" : "扫描节点证书"}
          </Button>
          <Button
            variant={liveData ? "primary" : "secondary"}
            size="sm"
            icon={<RotateCw size={13} />}
            disabled={!cluster.configured}
            onClick={() => setRenewOpen(true)}
          >
            滚动续期
          </Button>
          <IconButton size="sm" aria-label="刷新" title="刷新" onClick={() => void loadAll()}>
            <RefreshCw size={13} />
          </IconButton>
        </div>
      </div>

      <StateView loading={loading} error={error} onRetry={() => void loadAll()}>
        <div className="space-y-5">
          <section className="space-y-3" data-testid="live-cluster-certs-section">
            {liveData && liveData.host_errors.length > 0 ? (
              <div
                className="park-card p-3 space-y-1 text-xs"
                style={{ borderColor: "var(--status-warn-border)" }}
              >
                <div
                  className="font-semibold inline-flex items-center gap-1.5"
                  style={{ color: "var(--status-warn-fg)" }}
                >
                  <AlertTriangle size={13} />
                  <span>部分节点扫描失败 ({liveData.host_errors.length})</span>
                </div>
                {liveData.host_errors.map((he) => (
                  <div
                    key={`${he.host}-${he.ip}`}
                    className="font-mono-code text-[11px]"
                    style={{ color: "var(--text-muted)" }}
                  >
                    {he.host} ({he.ip}): {he.error}
                  </div>
                ))}
              </div>
            ) : null}

            {liveData ? (
              <DataTable
                rows={liveData.items}
                getRowKey={(c) => `${c.host}:${c.group}:${c.component}`}
                columns={liveColumns}
                emptyText="目标节点未检测到已部署证书"
              />
            ) : (
              <div className="park-card py-6 px-4 flex flex-col items-center justify-center text-center gap-2.5">
                <span
                  className="inline-flex h-9 w-9 items-center justify-center rounded-xl"
                  style={{ backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }}
                >
                  <ShieldCheck size={17} />
                </span>
                <div className="text-xs font-medium" style={{ color: "var(--text-muted)" }}>
                  尚未执行在线节点证书扫描
                </div>
              </div>
            )}
          </section>

          <section className="space-y-3" data-testid="cluster-backups-section">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-sm font-semibold">节点备份与凭据</span>
                <span
                  className="text-xs tabular-nums font-mono-code"
                  style={{ color: "var(--text-muted)" }}
                >
                  {filteredBackups.length} / {backups.length}
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <div className="relative w-44 sm:w-52">
                  <Search
                    size={13}
                    className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2"
                    style={{ color: "var(--text-muted)" }}
                  />
                  <input
                    id="certs-backup-search"
                    name="certs_backup_search"
                    type="search"
                    value={backupQuery}
                    onChange={(e) => setBackupQuery(e.target.value)}
                    placeholder="192.168.26.31 / ca.crt"
                    aria-label="筛选备份"
                    className="park-input w-full h-7 text-xs pl-8"
                  />
                </div>
                <div className="w-28">
                  <Select
                    ariaLabel="分类筛选"
                    value={backupCategory}
                    options={backupCategoryOptions}
                    onChange={setBackupCategory}
                  />
                </div>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<KeyRound size={13} />}
                  disabled={!hasKubeconfig}
                  onClick={() => triggerKubeconfigDownload(cluster.id)}
                >
                  下载 kubeconfig
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Download size={13} />}
                  disabled={backups.length === 0}
                  onClick={() => triggerBackupsArchiveDownload(cluster.id)}
                >
                  下载归档
                </Button>
              </div>
            </div>
            <DataTable
              rows={filteredBackups}
              getRowKey={(b) => b.rel_path}
              columns={backupColumns}
              emptyText="暂无加密备份快照"
            />
          </section>
        </div>
      </StateView>

      <Drawer
        open={pkiDrawerOpen}
        onOpenChange={setPkiDrawerOpen}
        title={`库内托管 PKI · ${cluster.name}`}
        side="right"
        widthClass="max-w-3xl"
      >
        <DataTable
          rows={certs}
          getRowKey={(c) => c.rel_path}
          columns={certColumns}
          emptyText="暂无库内托管证书"
        />
      </Drawer>

      <Dialog
        open={renewOpen}
        onOpenChange={setRenewOpen}
        title={`滚动续期 · ${cluster.name}`}
        footer={
          <>
            <Button variant="secondary" disabled={renewing} onClick={() => setRenewOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={renewing || renewScopes.length === 0}
              onClick={() => void handleStartRenew()}
            >
              {renewing ? "启动中…" : "开始续期"}
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          <div className="space-y-2">
            <div className="text-xs font-medium">续期范围</div>
            <div className="flex flex-wrap gap-4">
              {RENEW_SCOPE_OPTIONS.map((opt) => (
                <Checkbox
                  key={opt.tag}
                  checked={renewScopes.includes(opt.tag)}
                  label={opt.label}
                  onChange={(checked) =>
                    setRenewScopes((prev) =>
                      checked
                        ? prev.includes(opt.tag)
                          ? prev
                          : [...prev, opt.tag]
                        : prev.filter((item) => item !== opt.tag),
                    )
                  }
                />
              ))}
            </div>
          </div>

          <div className="space-y-1.5">
            <label htmlFor="ws-renew-validity" className="block text-xs font-medium">
              叶证书有效期（留空沿用集群配置）
            </label>
            <input
              id="ws-renew-validity"
              type="text"
              value={renewValidity}
              onChange={(e) => setRenewValidity(e.target.value)}
              placeholder="1y / 3y / 10y / 867240h"
              className="park-input font-mono-code tabular-nums"
            />
            <div className="flex flex-wrap gap-1">
              {RENEW_VALIDITY_PRESETS.map((p) => (
                <button
                  key={p.value || "default"}
                  type="button"
                  data-active={renewValidity === p.value ? "true" : "false"}
                  onClick={() => setRenewValidity(p.value)}
                  className="rtkk-chip"
                >
                  {p.label}
                </button>
              ))}
            </div>
          </div>

          <div className="text-[11px] leading-relaxed" style={{ color: "var(--text-muted)" }}>
            复用根 CA 仅续期叶证书，续期前自动备份旧证书并按节点角色逐台滚动重启。
          </div>
        </div>
      </Dialog>

      <Dialog
        open={verifyReport !== null}
        onOpenChange={(open) => {
          if (!open) {
            setVerifyReport(null);
          }
        }}
        title="证书链校验"
        footer={
          <Button variant="primary" size="sm" onClick={() => setVerifyReport(null)}>
            关闭
          </Button>
        }
      >
        {verifyReport ? (
          <div className="space-y-3 text-xs">
            <div className="flex items-center justify-between gap-2">
              <span className="font-mono-code font-medium truncate">{verifyReport.certPath}</span>
              <span
                className={`park-badge shrink-0 ${
                  verifyReport.result.valid ? "park-badge-ok" : "park-badge-err"
                }`}
              >
                {verifyReport.result.valid ? "通过" : "异常"}
              </span>
            </div>
            <pre
              className="m-0 p-3 rounded-md overflow-x-auto max-h-72 overflow-y-auto font-mono-code text-[11px] whitespace-pre-wrap break-words"
              style={{ backgroundColor: "var(--bg)", color: "var(--text)" }}
            >
              {verifyReport.result.report || "无详情"}
            </pre>
          </div>
        ) : null}
      </Dialog>
    </div>
  );
}
