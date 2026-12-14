import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  Download,
  KeyRound,
  Plus,
  RefreshCw,
  RotateCw,
  ShieldCheck,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button } from "../components/primitives/Button";
import { Checkbox } from "../components/primitives/Checkbox";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { Dialog } from "../components/primitives/Dialog";
import { Select, type SelectOption } from "../components/primitives/Select";
import { StateView } from "../components/primitives/StateView";
import { Switch } from "../components/primitives/Switch";
import { useToast } from "../components/primitives/Toast";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { ApiClientError } from "../lib/api/client";
import { startPlaybookOperation } from "../lib/api/operations";
import {
  fetchBackupsList,
  fetchCertificates,
  fetchLiveClusterCertificates,
  generateCertificate,
  triggerBackupsArchiveDownload,
  triggerKubeconfigDownload,
  verifyCertificate,
  type BackupItem,
  type CertificateItem,
  type LiveCertStatus,
  type LiveClusterCertItem,
  type LiveClusterCertsResponse,
  type VerifyCertificateResponse,
} from "../lib/api/pki";
import { formatBytes, formatTimestampMs } from "../lib/format";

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

export interface PkiPageProps {
  onNavigate?: (path: string) => void;
  onSelectJob?: (jobId: string) => void;
}

const CERT_VALIDITY_OPTIONS: readonly SelectOption[] = [
  { value: "867240h", label: "99 年 (867240h)" },
  { value: "10y", label: "10 年 (10y)" },
  { value: "1y", label: "1 年 (1y)" },
];

function stripCertNameFromPath(relPath: string): string {
  const file = relPath.split("/").pop() ?? relPath;
  return file.replace(/\.(crt|pem)$/i, "");
}

export function PkiPage({ onNavigate, onSelectJob }: PkiPageProps = {}) {
  const { pushToast } = useToast();
  const { activeClusterId, activeCluster, setCreateModalOpen } = useActiveCluster();
  const [certs, setCerts] = useState<CertificateItem[]>([]);
  const [backups, setBackups] = useState<BackupItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [liveData, setLiveData] = useState<LiveClusterCertsResponse | null>(null);
  const [scanningLive, setScanningLive] = useState(false);

  const [renewOpen, setRenewOpen] = useState(false);
  const [renewScopes, setRenewScopes] = useState<string[]>(["etcd", "k8s", "cilium"]);
  const [renewValidity, setRenewValidity] = useState("");
  const [renewing, setRenewing] = useState(false);

  const [genOpen, setGenOpen] = useState(false);
  const [certName, setCertName] = useState("");
  const [certCn, setCertCn] = useState("");
  const [isCa, setIsCa] = useState(false);
  const [caName, setCaName] = useState("__self__");
  const [validity, setValidity] = useState("867240h");
  const [sansText, setSansText] = useState("");
  const [generating, setGenerating] = useState(false);

  const [verifyReport, setVerifyReport] = useState<{
    certPath: string;
    result: VerifyCertificateResponse;
  } | null>(null);

  const loadAll = useCallback(async () => {
    if (!activeClusterId) {
      setCerts([]);
      setBackups([]);
      setLoading(false);
      setError(null);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const [certRes, bakRes] = await Promise.all([
        fetchCertificates(activeClusterId),
        fetchBackupsList(activeClusterId),
      ]);
      setCerts(certRes.items);
      setBackups(bakRes.items);
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "证书与备份读取失败");
    } finally {
      setLoading(false);
    }
  }, [activeClusterId]);

  useEffect(() => {
    setLiveData(null);
    void loadAll();
  }, [loadAll]);

  const handleScanLiveCerts = async () => {
    if (!activeClusterId) {
      return;
    }
    setScanningLive(true);
    try {
      const res = await fetchLiveClusterCertificates(activeClusterId);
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

  const toggleRenewScope = (tag: string, checked: boolean) => {
    setRenewScopes((prev) => {
      if (checked) {
        return prev.includes(tag) ? prev : [...prev, tag];
      }
      return prev.filter((item) => item !== tag);
    });
  };

  const handleStartRenew = async () => {
    if (!activeClusterId) {
      return;
    }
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
      const res = await startPlaybookOperation(activeClusterId, {
        playbook: "renew-certs",
        tags: renewScopes,
        extra_vars: extraVars,
      });
      setRenewOpen(false);
      pushToast("success", `已启动证书滚动续期 (${res.job_id})`);
      if (onSelectJob) {
        onSelectJob(res.job_id);
      }
      if (onNavigate) {
        onNavigate("/operations");
      }
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "启动续期任务失败");
    } finally {
      setRenewing(false);
    }
  };

  const caOptions = useMemo<SelectOption[]>(() => {
    const opts: SelectOption[] = [{ value: "__self__", label: "自签名（无上级 CA）" }];
    for (const c of certs) {
      if (c.is_ca && c.has_matching_key) {
        const stem = stripCertNameFromPath(c.rel_path);
        opts.push({
          value: stem,
          label: `${stem} (CN=${c.cn})`,
        });
      }
    }
    return opts;
  }, [certs]);

  const handleGenerate = async () => {
    if (!activeClusterId) {
      return;
    }
    const trimmedName = certName.trim();
    const trimmedCn = certCn.trim();
    if (!trimmedName || !trimmedCn) {
      pushToast("error", "证书名称与 CN 不能为空");
      return;
    }
    setGenerating(true);
    try {
      const sans = sansText
        .split(/[\n,]+/)
        .map((s) => s.trim())
        .filter(Boolean);
      const res = await generateCertificate(activeClusterId, {
        name: trimmedName,
        cn: trimmedCn,
        is_ca: isCa,
        ca_name: isCa || caName === "__self__" ? null : caName,
        sans,
        validity,
      });
      setGenOpen(false);
      setCertName("");
      setCertCn("");
      setSansText("");
      pushToast("success", `已签发 ${res.cert_rel_path}`);
      await loadAll();
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "证书签发失败");
    } finally {
      setGenerating(false);
    }
  };

  const handleVerify = async (item: CertificateItem) => {
    if (!activeClusterId) {
      return;
    }
    const keyGuess = item.has_matching_key
      ? item.rel_path.replace(/\.(crt|pem)$/i, ".key")
      : null;
    const matchingCa = certs.find(
      (c) => c.is_ca && c.cn === item.issuer && c.rel_path !== item.rel_path,
    );
    try {
      const res = await verifyCertificate(activeClusterId, {
        cert_rel_path: item.rel_path,
        key_rel_path: keyGuess,
        ca_rel_path: matchingCa ? matchingCa.rel_path : null,
      });
      setVerifyReport({ certPath: item.rel_path, result: res });
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "证书校验失败");
    }
  };

  if (!activeClusterId) {
    return (
      <div className="w-full min-w-0">
        <StateView
          loading={false}
          error={null}
          empty
          emptyTitle="暂无集群"
          emptyActionLabel="新建集群"
          onEmptyAction={() => setCreateModalOpen(true)}
        >
          {null}
        </StateView>
      </div>
    );
  }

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
      render: (c) => <span className="park-badge">{c.is_ca ? "根 CA" : "叶证书"}</span>,
    },
    {
      key: "sans",
      header: "SAN",
      render: (c) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {c.sans.length > 0 ? c.sans.join(", ") : "—"}
        </span>
      ),
    },
    {
      key: "expiry",
      header: "到期 / 剩余天数",
      tabularNums: true,
      render: (c) => (
        <span
          className="font-mono-code text-xs tabular-nums"
          style={{
            color:
              c.days_remaining <= 7
                ? "var(--danger)"
                : c.days_remaining <= 30
                  ? "var(--warning)"
                  : "var(--text)",
          }}
        >
          {c.not_after.slice(0, 10)} · {c.days_remaining} 天
        </span>
      ),
    },
    {
      key: "key",
      header: "私钥状态",
      render: (c) => (
        <span className="park-badge">{c.has_matching_key ? "密文托管" : "仅公钥"}</span>
      ),
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      render: (c) => (
        <Button
          variant="secondary"
          size="sm"
          icon={<CheckCircle2 size={13} />}
          onClick={() => void handleVerify(c)}
        >
          校验链
        </Button>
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
      render: (b) => <span className="park-badge font-mono-code">{b.category}</span>,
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
      render: (c) => <span className="park-badge font-mono-code">{c.group}</span>,
    },
    {
      key: "component",
      header: "组件",
      render: (c) => (
        <div className="min-w-0">
          <div className="font-mono-code text-xs font-medium">{c.component}</div>
          <div className="font-mono-code text-[11px] truncate" style={{ color: "var(--text-muted)" }}>
            {c.path}
          </div>
        </div>
      ),
    },
    {
      key: "type",
      header: "类型",
      render: (c) => <span className="park-badge">{c.is_ca ? "根 CA" : "叶证书"}</span>,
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
      render: (c) => <span className={liveStatusBadgeClass(c.status)}>{liveStatusLabel(c.status)}</span>,
    },
  ];

  const hasKubeconfig = backups.some((b) => b.category === "kubeconfig");

  return (
    <div className="space-y-5 w-full min-w-0">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <span className="park-badge tabular-nums">托管证书 {certs.length}</span>
          <span className="park-badge tabular-nums">加密备份 {backups.length}</span>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="secondary"
            size="sm"
            icon={<Activity size={13} />}
            disabled={scanningLive || !activeCluster?.configured}
            onClick={() => void handleScanLiveCerts()}
          >
            {scanningLive ? "扫描中…" : "扫描节点证书"}
          </Button>
          <Button
            variant="primary"
            size="sm"
            icon={<RotateCw size={13} />}
            disabled={!activeCluster?.configured}
            onClick={() => setRenewOpen(true)}
          >
            滚动续期
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<Plus size={14} />}
            onClick={() => setGenOpen(true)}
          >
            签发证书
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<Download size={13} />}
            disabled={backups.length === 0}
            onClick={() => triggerBackupsArchiveDownload(activeClusterId)}
          >
            下载归档
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<KeyRound size={13} />}
            disabled={!hasKubeconfig}
            onClick={() => triggerKubeconfigDownload(activeClusterId)}
          >
            导出凭据
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<RefreshCw size={13} />}
            onClick={() => void loadAll()}
          >
            刷新
          </Button>
        </div>
      </div>

      <StateView loading={loading} error={error} onRetry={() => void loadAll()}>
        <div className="space-y-6">
          <section className="space-y-2.5" data-testid="live-cluster-certs-section">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-sm font-semibold m-0 inline-flex items-center gap-1.5">
                <Activity size={15} />
                <span>集群在线证书</span>
              </h2>
              {liveData ? (
                <div className="flex flex-wrap items-center gap-1.5 text-xs tabular-nums">
                  <span className="park-badge park-badge-ok">正常 {liveData.summary.ok}</span>
                  <span className="park-badge park-badge-warn">
                    预警 {liveData.summary.warn}
                  </span>
                  <span className="park-badge park-badge-err">
                    危急 / 过期 {liveData.summary.critical + liveData.summary.expired}
                  </span>
                  {liveData.summary.min_leaf_days_remaining !== null ? (
                    <span className="park-badge font-mono-code">
                      叶证书最短 {liveData.summary.min_leaf_days_remaining} 天
                    </span>
                  ) : null}
                  {liveData.summary.min_ca_days_remaining !== null ? (
                    <span className="park-badge font-mono-code">
                      CA 最短 {liveData.summary.min_ca_days_remaining} 天
                    </span>
                  ) : null}
                </div>
              ) : null}
            </div>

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
              <div className="park-card p-5 flex flex-wrap items-center justify-between gap-3">
                <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                  按需通过 SSH 实时采集 K8s 控制面、External etcd 与 Cilium 证书到期状态
                </span>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Activity size={13} />}
                  disabled={scanningLive || !activeCluster?.configured}
                  onClick={() => void handleScanLiveCerts()}
                >
                  {scanningLive ? "扫描中…" : "扫描节点证书"}
                </Button>
              </div>
            )}
          </section>

          <section className="space-y-2.5">
            <h2 className="text-sm font-semibold m-0 inline-flex items-center gap-1.5">
              <ShieldCheck size={15} />
              <span>X.509 证书</span>
            </h2>
            <DataTable
              rows={certs}
              getRowKey={(c) => c.rel_path}
              columns={certColumns}
              emptyText="暂无证书记录"
              emptyAction={
                <Button variant="primary" size="sm" onClick={() => setGenOpen(true)}>
                  签发证书
                </Button>
              }
            />
          </section>

          <section className="space-y-2.5">
            <h2 className="text-sm font-semibold m-0">加密备份快照</h2>
            <DataTable
              rows={backups}
              getRowKey={(b) => b.rel_path}
              columns={backupColumns}
              emptyText="暂无备份快照"
            />
          </section>
        </div>
      </StateView>

      <Dialog
        open={renewOpen}
        onOpenChange={setRenewOpen}
        title="集群证书滚动续期"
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
                  onChange={(checked) => toggleRenewScope(opt.tag, checked)}
                />
              ))}
            </div>
          </div>

          <div className="space-y-1.5">
            <label htmlFor="renew-cert-validity" className="block text-xs font-medium">
              叶证书有效期（留空沿用集群配置）
            </label>
            <input
              id="renew-cert-validity"
              type="text"
              value={renewValidity}
              onChange={(e) => setRenewValidity(e.target.value)}
              placeholder="1y / 3y / 10y / 867240h"
              className="park-input font-mono-code tabular-nums"
            />
            <div className="flex flex-wrap gap-1">
              {RENEW_VALIDITY_PRESETS.map((p) => {
                const active = renewValidity === p.value;
                return (
                  <button
                    key={p.value || "default"}
                    type="button"
                    onClick={() => setRenewValidity(p.value)}
                    className={`park-badge cursor-pointer transition-colors ${
                      active ? "park-badge-blue" : ""
                    }`}
                  >
                    {p.label}
                  </button>
                );
              })}
            </div>
          </div>

          <div className="text-[11px] leading-relaxed" style={{ color: "var(--text-muted)" }}>
            复用现存根 CA 仅续期叶证书；前置自动加密备份旧证书并按 Follower → Leader、非 VIP → VIP 逐台滚动重启，高可用集群业务零中断，全程离线执行。
          </div>
        </div>
      </Dialog>

      <Dialog
        open={genOpen}
        onOpenChange={setGenOpen}
        title="签发证书"
        footer={
          <>
            <Button variant="secondary" disabled={generating} onClick={() => setGenOpen(false)}>
              取消
            </Button>
            <Button variant="primary" disabled={generating} onClick={() => void handleGenerate()}>
              {generating ? "签发中…" : "签发证书"}
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div>
              <label className="block mb-1 text-xs font-medium">证书名称</label>
              <input
                type="text"
                name="name"
                value={certName}
                onChange={(e) => setCertName(e.target.value)}
                placeholder="harbor-tls"
                className="park-input font-mono-code"
              />
            </div>
            <div>
              <label className="block mb-1 text-xs font-medium">通用名 (CN)</label>
              <input
                type="text"
                name="cn"
                value={certCn}
                onChange={(e) => setCertCn(e.target.value)}
                placeholder="10.0.0.10"
                className="park-input tabular-nums font-mono-code"
              />
            </div>
          </div>

          <Switch
            checked={isCa}
            onChange={setIsCa}
            label="根证书 (CA)"
            description="CA:TRUE"
          />

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            {!isCa ? (
              <Select
                label="签发 CA"
                value={caName}
                options={caOptions}
                onChange={setCaName}
              />
            ) : null}
            <Select
              label="有效期"
              value={validity}
              options={CERT_VALIDITY_OPTIONS}
              onChange={setValidity}
            />
          </div>

          <div>
            <label className="block mb-1 text-xs font-medium">SAN 列表</label>
            <textarea
              rows={3}
              name="sans"
              value={sansText}
              onChange={(e) => setSansText(e.target.value)}
              placeholder="10.0.0.10, harbor.internal"
              className="park-textarea"
            />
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
        title="证书链核验"
        footer={
          <Button variant="primary" size="sm" onClick={() => setVerifyReport(null)}>
            关闭
          </Button>
        }
      >
        {verifyReport ? (
          <div className="space-y-3 text-xs">
            <div className="flex items-center justify-between">
              <span className="font-mono-code">{verifyReport.certPath}</span>
              <span
                className="park-badge"
                style={{
                  borderColor: verifyReport.result.valid ? "var(--success)" : "var(--danger)",
                }}
              >
                {verifyReport.result.valid ? "通过" : "失败"}
              </span>
            </div>
            <pre className="m-0 p-3 park-panel font-mono-code whitespace-pre-wrap break-words">
              {verifyReport.result.report}
            </pre>
          </div>
        ) : null}
      </Dialog>
    </div>
  );
}
