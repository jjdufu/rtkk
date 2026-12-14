import {
  Activity,
  CheckCircle2,
  Copy,
  Download,
  History,
  Plus,
  RefreshCw,
  Save,
  ShieldAlert,
  Trash2,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button } from "../components/primitives/Button";
import { Checkbox } from "../components/primitives/Checkbox";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { Dialog } from "../components/primitives/Dialog";
import { Select, type SelectOption } from "../components/primitives/Select";
import { StateView } from "../components/primitives/StateView";
import { Switch } from "../components/primitives/Switch";
import { Tabs } from "../components/primitives/Tabs";
import { useToast } from "../components/primitives/Toast";
import {
  ClusterManifestsPanel,
  ClusterSecretsPanel,
} from "../components/studio/ClusterSecretsAndManifestsPanel";
import { RevisionDiffDrawer } from "../components/studio/RevisionDiffDrawer";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { ApiClientError } from "../lib/api/client";
import {
  fetchClusterConfig,
  probeClusterHosts,
  saveClusterConfig,
  triggerClusterConfigExport,
  validateClusterConfig,
  type ClusterConfigWritePayload,
  type DerivedClusterVars,
  type HostProbeResult,
} from "../lib/api/clusters";
import type { BecomeMethod, CniPlugin, ConnectorType, RegistryScheme } from "../lib/api/enums";
import { copyTextToClipboard } from "../lib/clipboard";
import { expandIpv4Range } from "../lib/format";

interface HostRow {
  hostname: string;
  ip: string;
  isControlPlane: boolean;
  isWorker: boolean;
  isEtcd: boolean;
}

type BatchRolePreset = "kube_node" | "kube_control_plane" | "control_and_etcd";
type RoleGroupKey = "kube_control_plane" | "kube_node" | "etcd";

const BATCH_ROLE_OPTIONS: readonly SelectOption[] = [
  { value: "kube_node", label: "工作节点 (kube_node)" },
  { value: "control_and_etcd", label: "控制面 + etcd" },
  { value: "kube_control_plane", label: "仅控制面" },
];

const CONNECTOR_OPTIONS: readonly SelectOption[] = [
  { value: "ssh", label: "SSH (ssh)" },
  { value: "local", label: "本机 (local)" },
];

const BECOME_METHOD_OPTIONS: readonly SelectOption[] = [
  { value: "sudo", label: "sudo" },
  { value: "su", label: "su (PTY)" },
];

const REGISTRY_SCHEME_OPTIONS: readonly SelectOption[] = [
  { value: "auto", label: "自动协商 (auto)" },
  { value: "https", label: "HTTPS (https)" },
  { value: "http", label: "HTTP (http)" },
];

const CNI_OPTIONS: readonly SelectOption[] = [
  { value: "cilium", label: "Cilium" },
  { value: "custom", label: "自定义 (custom)" },
  { value: "none", label: "不安装 (none)" },
];

const CILIUM_ROUTING_MODE_OPTIONS: readonly SelectOption[] = [
  { value: "tunnel", label: "VXLAN 隧道 (tunnel)" },
  { value: "native", label: "同二层直连 (native)" },
];

const CA_VALIDITY_PRESETS: readonly { readonly value: string; readonly label: string }[] = [
  { value: "867240h", label: "99 年" },
  { value: "30y", label: "30 年" },
  { value: "10y", label: "10 年" },
];

const LEAF_VALIDITY_PRESETS: readonly { readonly value: string; readonly label: string }[] = [
  { value: "867240h", label: "99 年" },
  { value: "10y", label: "10 年" },
  { value: "5y", label: "5 年" },
  { value: "3y", label: "3 年" },
  { value: "1y", label: "1 年" },
];

function asRecord(val: unknown): Record<string, unknown> {
  if (typeof val === "object" && val !== null && !Array.isArray(val)) {
    return val as Record<string, unknown>;
  }
  return {};
}

function asString(val: unknown, fallback = ""): string {
  if (typeof val === "string") {
    return val;
  }
  if (typeof val === "number" || typeof val === "boolean") {
    return String(val);
  }
  return fallback;
}

function asNumber(val: unknown, fallback: number): number {
  if (typeof val === "number" && Number.isFinite(val)) {
    return val;
  }
  if (typeof val === "string") {
    const parsed = Number.parseInt(val, 10);
    if (Number.isFinite(parsed)) {
      return parsed;
    }
  }
  return fallback;
}

function asBool(val: unknown, fallback = false): boolean {
  if (typeof val === "boolean") {
    return val;
  }
  if (val === "true") {
    return true;
  }
  if (val === "false") {
    return false;
  }
  return fallback;
}

function asStringArray(val: unknown): string[] {
  if (!Array.isArray(val)) {
    return [];
  }
  return val.filter((item): item is string => typeof item === "string");
}

function extractHostIp(raw: unknown): string {
  if (typeof raw === "string") {
    return raw;
  }
  const rec = asRecord(raw);
  return asString(rec["ip"] ?? rec["ansible_host"], "");
}

function cloneDeepRecord(obj: Record<string, unknown>): Record<string, unknown> {
  return JSON.parse(JSON.stringify(obj)) as Record<string, unknown>;
}

export function ClusterStudioPage() {
  const { pushToast } = useToast();
  const { activeClusterId, activeCluster, refreshClusters, setCreateModalOpen } =
    useActiveCluster();

  const [activeTab, setActiveTab] = useState("topology");
  const [roleVarTab, setRoleVarTab] = useState<RoleGroupKey>("kube_control_plane");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [revision, setRevision] = useState(0);
  const [configured, setConfigured] = useState(false);
  const [inventoryDoc, setInventoryDoc] = useState<Record<string, unknown>>({});
  const [rawYaml, setRawYaml] = useState("");
  const [editMode, setEditMode] = useState<"structured" | "yaml">("structured");
  const [derived, setDerived] = useState<DerivedClusterVars | null>(null);
  const [secretFingerprints, setSecretFingerprints] = useState<Record<string, string>>({});
  const [warnings, setWarnings] = useState<string[]>([]);

  const [hostSearch, setHostSearch] = useState("");
  const [selectedHosts, setSelectedHosts] = useState<Set<string>>(new Set());
  const [singleHostName, setSingleHostName] = useState("");
  const [singleHostIp, setSingleHostIp] = useState("");
  const [batchPrefix, setBatchPrefix] = useState("");
  const [batchRange, setBatchRange] = useState("");
  const [batchRole, setBatchRole] = useState<BatchRolePreset>("kube_node");
  const [ntpDraft, setNtpDraft] = useState("");
  const [roleVarJsonDraft, setRoleVarJsonDraft] = useState("{}");

  const [saving, setSaving] = useState(false);
  const [validating, setValidating] = useState(false);
  const [probing, setProbing] = useState(false);
  const [probeOpen, setProbeOpen] = useState(false);
  const [probeResults, setProbeResults] = useState<HostProbeResult[]>([]);
  const [revisionDrawerOpen, setRevisionDrawerOpen] = useState(false);

  const loadConfig = useCallback(async () => {
    if (!activeClusterId) {
      setLoading(false);
      setError(null);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const res = await fetchClusterConfig(activeClusterId);
      setRevision(res.revision);
      setConfigured(res.configured);
      setInventoryDoc(res.inventory);
      setRawYaml(res.masked_yaml);
      setDerived(res.derived);
      setSecretFingerprints(res.secret_fingerprints);
      setWarnings(res.warnings);
      const loadedVars = asRecord(res.inventory["vars"]);
      setNtpDraft(asStringArray(loadedVars["ntp_servers"]).join(", "));
      setEditMode("structured");
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "集群配置读取失败");
    } finally {
      setLoading(false);
    }
  }, [activeClusterId]);

  useEffect(() => {
    void loadConfig();
  }, [loadConfig]);

  const varsRec = useMemo(() => asRecord(inventoryDoc["vars"]), [inventoryDoc]);
  const registryRec = useMemo(() => asRecord(varsRec["registry"]), [varsRec]);
  const addonsRec = useMemo(() => asRecord(varsRec["addons"]), [varsRec]);
  const hostsMap = useMemo(() => asRecord(inventoryDoc["hosts"]), [inventoryDoc]);
  const rolesMap = useMemo(() => asRecord(inventoryDoc["roles"]), [inventoryDoc]);
  const roleVarsMap = useMemo(() => asRecord(inventoryDoc["role_vars"]), [inventoryDoc]);
  const activeRoleVars = useMemo(
    () => asRecord(roleVarsMap[roleVarTab]),
    [roleVarsMap, roleVarTab],
  );

  useEffect(() => {
    setRoleVarJsonDraft(JSON.stringify(activeRoleVars, null, 2));
  }, [activeRoleVars, roleVarTab]);

  const updateVarField = useCallback((key: string, value: unknown) => {
    setInventoryDoc((prev) => {
      const next = cloneDeepRecord(prev);
      const nextVars = asRecord(next["vars"]);
      if (value === undefined) {
        delete nextVars[key];
      } else {
        nextVars[key] = value;
      }
      next["vars"] = nextVars;
      return next;
    });
    setEditMode("structured");
  }, []);

  const updateNestedVarField = useCallback((section: string, key: string, value: unknown) => {
    setInventoryDoc((prev) => {
      const next = cloneDeepRecord(prev);
      const nextVars = asRecord(next["vars"]);
      const sub = asRecord(nextVars[section]);
      if (value === undefined || value === "") {
        delete sub[key];
      } else {
        sub[key] = value;
      }
      nextVars[section] = sub;
      next["vars"] = nextVars;
      return next;
    });
    setEditMode("structured");
  }, []);

  const updateRoleVarField = useCallback(
    (group: RoleGroupKey, key: string, value: unknown) => {
      setInventoryDoc((prev) => {
        const next = cloneDeepRecord(prev);
        const nextRoleVars = asRecord(next["role_vars"]);
        const groupRec = asRecord(nextRoleVars[group]);
        if (value === undefined || value === "") {
          delete groupRec[key];
        } else {
          groupRec[key] = value;
        }
        nextRoleVars[group] = groupRec;
        next["role_vars"] = nextRoleVars;
        return next;
      });
      setEditMode("structured");
    },
    [],
  );

  const updateRoleVarNested = useCallback(
    (group: RoleGroupKey, section: string, key: string, value: string) => {
      setInventoryDoc((prev) => {
        const next = cloneDeepRecord(prev);
        const nextRoleVars = asRecord(next["role_vars"]);
        const groupRec = asRecord(nextRoleVars[group]);
        const sub = asRecord(groupRec[section]);
        if (!value.trim()) {
          delete sub[key];
        } else {
          sub[key] = value.trim();
        }
        if (Object.keys(sub).length === 0) {
          delete groupRec[section];
        } else {
          groupRec[section] = sub;
        }
        nextRoleVars[group] = groupRec;
        next["role_vars"] = nextRoleVars;
        return next;
      });
      setEditMode("structured");
    },
    [],
  );

  const applyRoleVarJson = () => {
    try {
      const parsed: unknown = JSON.parse(roleVarJsonDraft);
      if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
        pushToast("error", "角色变量必须为 JSON 对象");
        return;
      }
      setInventoryDoc((prev) => {
        const next = cloneDeepRecord(prev);
        const nextRoleVars = asRecord(next["role_vars"]);
        nextRoleVars[roleVarTab] = parsed as Record<string, unknown>;
        next["role_vars"] = nextRoleVars;
        return next;
      });
      setEditMode("structured");
      pushToast("success", `已更新 ${roleVarTab} 角色变量`);
    } catch {
      pushToast("error", "JSON 语法错误");
    }
  };

  const hostRows = useMemo<HostRow[]>(() => {
    const cpSet = new Set(asStringArray(rolesMap["kube_control_plane"]));
    const workerSet = new Set(asStringArray(rolesMap["kube_node"]));
    const etcdSet = new Set(asStringArray(rolesMap["etcd"]));

    return Object.entries(hostsMap)
      .filter(([name]) => name !== "localhost")
      .map(([hostname, raw]) => ({
        hostname,
        ip: extractHostIp(raw),
        isControlPlane: cpSet.has(hostname),
        isWorker: workerSet.has(hostname),
        isEtcd: etcdSet.has(hostname),
      }))
      .sort((a, b) => a.hostname.localeCompare(b.hostname));
  }, [hostsMap, rolesMap]);

  const visibleHostRows = useMemo(() => {
    const q = hostSearch.trim().toLowerCase();
    if (!q) {
      return hostRows;
    }
    return hostRows.filter(
      (r) => r.hostname.toLowerCase().includes(q) || r.ip.toLowerCase().includes(q),
    );
  }, [hostRows, hostSearch]);

  const readinessMissing = useMemo<string[]>(() => {
    const missing: string[] = [];
    const cps = asStringArray(rolesMap["kube_control_plane"]);
    if (cps.length === 0) {
      missing.push("控制面节点");
    }
    if (!asString(varsRec["control_plane_endpoint"]).trim()) {
      missing.push("控制面端点");
    }
    if (!asString(registryRec["url"]).trim()) {
      missing.push("私库地址");
    }
    return missing;
  }, [rolesMap, varsRec, registryRec]);

  const mutateHostsAndRoles = (
    updater: (
      hosts: Record<string, unknown>,
      roles: Record<string, string[]>,
    ) => void,
  ) => {
    setInventoryDoc((prev) => {
      const next = cloneDeepRecord(prev);
      const nextHosts = asRecord(next["hosts"]);
      const rawRoles = asRecord(next["roles"]);
      const nextRoles: Record<string, string[]> = {
        kube_control_plane: asStringArray(rawRoles["kube_control_plane"]),
        kube_node: asStringArray(rawRoles["kube_node"]),
        etcd: asStringArray(rawRoles["etcd"]),
      };
      updater(nextHosts, nextRoles);
      next["hosts"] = nextHosts;
      next["roles"] = nextRoles;
      return next;
    });
    setEditMode("structured");
  };

  const handleAddSingleHost = () => {
    const hostname = singleHostName.trim();
    const ip = singleHostIp.trim();
    if (!hostname || !ip) {
      pushToast("error", "主机名与 IP 不能为空");
      return;
    }
    mutateHostsAndRoles((hosts, roles) => {
      hosts[hostname] = ip;
      const nodes = roles["kube_node"] ?? [];
      if (!nodes.includes(hostname)) {
        nodes.push(hostname);
      }
      roles["kube_node"] = nodes;
    });
    setSingleHostName("");
    setSingleHostIp("");
    pushToast("success", `已添加 ${hostname}`);
  };

  const handleBatchAdd = () => {
    const { items, error: rangeError } = expandIpv4Range(batchPrefix, batchRange);
    if (rangeError) {
      pushToast("error", rangeError);
      return;
    }
    mutateHostsAndRoles((hosts, roles) => {
      const cp = roles["kube_control_plane"] ?? [];
      const worker = roles["kube_node"] ?? [];
      const etcd = roles["etcd"] ?? [];
      for (const entry of items) {
        hosts[entry.hostname] = entry.ip;
        if (batchRole === "kube_node") {
          if (!worker.includes(entry.hostname)) {
            worker.push(entry.hostname);
          }
        } else if (batchRole === "kube_control_plane") {
          if (!cp.includes(entry.hostname)) {
            cp.push(entry.hostname);
          }
        } else {
          if (!cp.includes(entry.hostname)) {
            cp.push(entry.hostname);
          }
          if (!etcd.includes(entry.hostname)) {
            etcd.push(entry.hostname);
          }
        }
      }
      roles["kube_control_plane"] = cp;
      roles["kube_node"] = worker;
      roles["etcd"] = etcd;
    });
    setBatchPrefix("");
    setBatchRange("");
    pushToast("success", `已生成 ${items.length} 台节点`);
  };

  const handleToggleHostRole = (hostname: string, role: RoleGroupKey, enabled: boolean) => {
    mutateHostsAndRoles((_hosts, roles) => {
      const arr = roles[role] ?? [];
      if (enabled) {
        if (!arr.includes(hostname)) {
          arr.push(hostname);
        }
      } else {
        roles[role] = arr.filter((h) => h !== hostname);
        return;
      }
      roles[role] = arr;
    });
  };

  const handleDeleteHost = (hostname: string) => {
    mutateHostsAndRoles((hosts, roles) => {
      delete hosts[hostname];
      for (const key of Object.keys(roles)) {
        roles[key] = (roles[key] ?? []).filter((h) => h !== hostname);
      }
    });
    setSelectedHosts((prev) => {
      const next = new Set(prev);
      next.delete(hostname);
      return next;
    });
  };

  const buildPayload = (): ClusterConfigWritePayload => {
    if (editMode === "yaml") {
      return { mode: "yaml", raw_yaml: rawYaml };
    }
    return { mode: "structured", inventory: inventoryDoc };
  };

  const handleValidate = async () => {
    if (!activeClusterId) {
      return;
    }
    setValidating(true);
    try {
      const res = await validateClusterConfig(activeClusterId, buildPayload());
      setDerived(res.derived);
      setWarnings(res.warnings);
      pushToast(
        "success",
        res.configured
          ? `校验通过 (${res.hosts_count} 台节点，已就绪)`
          : `校验通过 (${res.hosts_count} 台节点，尚有缺项)`,
      );
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "配置校验失败");
    } finally {
      setValidating(false);
    }
  };

  const handleSave = async () => {
    if (!activeClusterId) {
      return;
    }
    setSaving(true);
    try {
      const res = await saveClusterConfig(activeClusterId, buildPayload());
      setRevision(res.revision);
      setConfigured(res.configured);
      setDerived(res.derived);
      setSecretFingerprints(res.secret_fingerprints);
      setWarnings(res.warnings);
      await Promise.all([loadConfig(), refreshClusters(activeClusterId)]);
      pushToast("success", `配置已保存 (r${res.revision})`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "配置保存失败");
    } finally {
      setSaving(false);
    }
  };

  const handleProbe = async () => {
    if (!activeClusterId) {
      return;
    }
    setProbing(true);
    try {
      const targetHosts = Array.from(selectedHosts);
      const res = await probeClusterHosts(activeClusterId, targetHosts);
      setProbeResults(res.results);
      setProbeOpen(true);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "主机探测失败");
    } finally {
      setProbing(false);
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

  const hostColumns: DataTableColumn<HostRow>[] = [
    {
      key: "hostname",
      header: "主机名",
      render: (r) => <span className="font-mono-code text-xs font-medium">{r.hostname}</span>,
    },
    {
      key: "ip",
      header: "IP 地址",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{r.ip}</span>,
    },
    {
      key: "cp",
      header: "Master",
      render: (r) => (
        <Checkbox
          checked={r.isControlPlane}
          ariaLabel={`${r.hostname} Master`}
          onChange={(v) => handleToggleHostRole(r.hostname, "kube_control_plane", v)}
        />
      ),
    },
    {
      key: "worker",
      header: "Worker",
      render: (r) => (
        <Checkbox
          checked={r.isWorker}
          ariaLabel={`${r.hostname} Worker`}
          onChange={(v) => handleToggleHostRole(r.hostname, "kube_node", v)}
        />
      ),
    },
    {
      key: "etcd",
      header: "etcd",
      render: (r) => (
        <Checkbox
          checked={r.isEtcd}
          ariaLabel={`${r.hostname} etcd`}
          onChange={(v) => handleToggleHostRole(r.hostname, "etcd", v)}
        />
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
          onClick={() => handleDeleteHost(r.hostname)}
        >
          删除
        </Button>
      ),
    },
  ];

  const probeColumns: DataTableColumn<HostProbeResult>[] = [
    {
      key: "host",
      header: "节点",
      render: (r) => <span className="font-mono-code text-xs font-medium">{r.host}</span>,
    },
    {
      key: "ip",
      header: "IP",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{r.ip}</span>,
    },
    {
      key: "status",
      header: "连通性",
      render: (r) => (
        <span
          className="park-badge"
          style={{ borderColor: r.reachable ? "var(--success)" : "var(--danger)" }}
        >
          {r.reachable ? `UID ${r.uid ?? "—"}` : "不可达"}
        </span>
      ),
    },
    {
      key: "os",
      header: "系统 / 架构",
      render: (r) => (
        <span className="text-xs font-mono-code">
          {r.os_pretty || "—"} {r.arch ? `(${r.arch})` : ""}
        </span>
      ),
    },
    {
      key: "latency",
      header: "延迟",
      align: "right",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{r.latency_ms} ms</span>,
    },
    {
      key: "detail",
      header: "缺失包 / 错误",
      render: (r) => (
        <span
          className="text-xs font-mono-code break-all"
          style={{ color: r.error ? "var(--danger)" : "var(--text-muted)" }}
        >
          {r.error ?? (r.missing_packages.length > 0 ? r.missing_packages.join(", ") : "正常")}
        </span>
      ),
    },
  ];

  const kubeReserved = asRecord(activeRoleVars["kube_reserved"]);
  const systemReserved = asRecord(activeRoleVars["system_reserved"]);
  const evictionHard = asRecord(activeRoleVars["eviction_hard"]);

  return (
    <div className="space-y-4 w-full min-w-0">
      <div className="park-card p-3.5 flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className="font-semibold">{activeCluster?.name ?? activeClusterId}</span>
          <span className="park-badge font-mono-code tabular-nums">r{revision}</span>
          <span
            className="park-badge"
            style={{ borderColor: configured ? "var(--success)" : "var(--warning)" }}
          >
            {configured ? "配置就绪" : `缺项: ${readinessMissing.join(" / ") || "拓扑未完备"}`}
          </span>
          {editMode === "yaml" ? <span className="park-badge">YAML 源码模式</span> : null}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="primary"
            size="sm"
            icon={<Save size={13} />}
            disabled={saving}
            onClick={() => void handleSave()}
          >
            {saving ? "保存中…" : "保存配置"}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<CheckCircle2 size={13} />}
            disabled={validating}
            onClick={() => void handleValidate()}
          >
            {validating ? "校验中…" : "校验拓扑"}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<Activity size={13} />}
            disabled={probing || hostRows.length === 0}
            onClick={() => void handleProbe()}
          >
            {probing ? "探测中…" : "探测主机"}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<Download size={13} />}
            onClick={() => triggerClusterConfigExport(activeClusterId, "yaml")}
          >
            导出配置
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<History size={13} />}
            onClick={() => setRevisionDrawerOpen(true)}
          >
            回滚版本
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<RefreshCw size={13} />}
            onClick={() => void loadConfig()}
          >
            刷新
          </Button>
        </div>
      </div>

      {warnings.length > 0 ? (
        <div
          className="park-card p-3 space-y-1 text-xs"
          style={{ borderColor: "var(--warning)" }}
        >
          <div className="font-semibold inline-flex items-center gap-1.5" style={{ color: "var(--warning)" }}>
            <ShieldAlert size={13} />
            <span>配置提示 ({warnings.length})</span>
          </div>
          {warnings.map((w, idx) => (
            <div key={idx} style={{ color: "var(--text-muted)" }}>
              · {w}
            </div>
          ))}
        </div>
      ) : null}

      <StateView loading={loading} error={error} onRetry={() => void loadConfig()}>
        <Tabs
          value={activeTab}
          onChange={setActiveTab}
          items={[
            {
              value: "topology",
              label: "节点拓扑",
              badge: hostRows.length,
              content: (
                <div className="space-y-4">
                  <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
                    <div className="park-card p-4 space-y-3">
                      <div className="text-xs font-semibold">添加单节点</div>
                      <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
                        <input
                          type="text"
                          value={singleHostName}
                          onChange={(e) => setSingleHostName(e.target.value)}
                          placeholder="worker-1"
                          aria-label="主机名"
                          className="park-input font-mono-code"
                        />
                        <input
                          type="text"
                          value={singleHostIp}
                          onChange={(e) => setSingleHostIp(e.target.value)}
                          placeholder="192.168.10.21"
                          aria-label="IP 地址"
                          className="park-input tabular-nums font-mono-code"
                        />
                        <Button
                          variant="primary"
                          size="sm"
                          icon={<Plus size={13} />}
                          onClick={handleAddSingleHost}
                        >
                          添加节点
                        </Button>
                      </div>
                    </div>

                    <div className="park-card p-4 space-y-3">
                      <div className="text-xs font-semibold">批量生成 IP 段</div>
                      <div className="grid grid-cols-1 sm:grid-cols-4 gap-2">
                        <input
                          type="text"
                          value={batchPrefix}
                          onChange={(e) => setBatchPrefix(e.target.value)}
                          placeholder="node-"
                          aria-label="主机名前缀"
                          className="park-input font-mono-code"
                        />
                        <input
                          type="text"
                          value={batchRange}
                          onChange={(e) => setBatchRange(e.target.value)}
                          placeholder="192.168.10.21-26"
                          aria-label="IP 范围"
                          className="park-input tabular-nums font-mono-code"
                        />
                        <Select
                          ariaLabel="默认角色"
                          value={batchRole}
                          options={BATCH_ROLE_OPTIONS}
                          onChange={(v) => setBatchRole(v as BatchRolePreset)}
                        />
                        <Button variant="secondary" size="sm" onClick={handleBatchAdd}>
                          批量添加
                        </Button>
                      </div>
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <input
                      type="search"
                      value={hostSearch}
                      onChange={(e) => setHostSearch(e.target.value)}
                      placeholder="master / 192.168"
                      aria-label="筛选节点"
                      className="park-input w-64"
                    />
                    <span className="text-xs tabular-nums" style={{ color: "var(--text-muted)" }}>
                      共 {hostRows.length} 台 · 已勾选 {selectedHosts.size} 台
                    </span>
                  </div>

                  <DataTable
                    rows={visibleHostRows}
                    getRowKey={(r) => r.hostname}
                    columns={hostColumns}
                    selection={{
                      selectedKeys: selectedHosts,
                      onChangeSelectedKeys: setSelectedHosts,
                    }}
                    emptyText="暂无集群节点"
                  />

                  {derived ? (
                    <div className="park-card p-3.5 grid grid-cols-1 md:grid-cols-3 gap-3 text-xs font-mono-code">
                      <div className="min-w-0">
                        <div style={{ color: "var(--text-muted)" }}>首控制面</div>
                        <div className="truncate mt-0.5">{derived.first_control_plane || "—"}</div>
                      </div>
                      <div className="min-w-0">
                        <div style={{ color: "var(--text-muted)" }}>etcd Endpoints</div>
                        <div className="truncate mt-0.5 tabular-nums">
                          {derived.etcd_endpoints_str || "—"}
                        </div>
                      </div>
                      <div className="min-w-0">
                        <div style={{ color: "var(--text-muted)" }}>etcd Initial Cluster</div>
                        <div className="truncate mt-0.5 tabular-nums">
                          {derived.etcd_initial_cluster || "—"}
                        </div>
                      </div>
                    </div>
                  ) : null}
                </div>
              ),
            },
            {
              value: "params",
              label: "基础参数",
              content: (
                <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                  <div className="park-card p-4 space-y-3">
                    <div className="text-xs font-semibold">集群与网络</div>
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <div>
                        <label className="block mb-1 text-xs font-medium">控制面端点</label>
                        <input
                          type="text"
                          value={asString(varsRec["control_plane_endpoint"])}
                          onChange={(e) => updateVarField("control_plane_endpoint", e.target.value)}
                          placeholder="192.168.10.10:6443"
                          className="park-input tabular-nums font-mono-code"
                        />
                      </div>
                      <div>
                        <label className="block mb-1 text-xs font-medium">Kubernetes 版本</label>
                        <input
                          type="text"
                          value={asString(varsRec["k8s_version"])}
                          onChange={(e) => updateVarField("k8s_version", e.target.value)}
                          placeholder="v1.34.2"
                          className="park-input tabular-nums font-mono-code"
                        />
                      </div>
                      <div>
                        <label className="block mb-1 text-xs font-medium">Pod CIDR</label>
                        <input
                          type="text"
                          value={asString(varsRec["pod_cidr"])}
                          onChange={(e) => updateVarField("pod_cidr", e.target.value)}
                          placeholder="10.244.0.0/16"
                          className="park-input tabular-nums font-mono-code"
                        />
                      </div>
                      <div>
                        <label className="block mb-1 text-xs font-medium">Service CIDR</label>
                        <input
                          type="text"
                          value={asString(varsRec["service_cidr"])}
                          onChange={(e) => updateVarField("service_cidr", e.target.value)}
                          placeholder="10.96.0.0/12"
                          className="park-input tabular-nums font-mono-code"
                        />
                      </div>
                      <Select
                        label="CNI 插件"
                        value={asString(varsRec["cni_plugin"], "cilium")}
                        options={CNI_OPTIONS}
                        onChange={(v) => updateVarField("cni_plugin", v as CniPlugin)}
                      />
                      <Select
                        label="Cilium 路由模式"
                        value={asString(varsRec["cilium_routing_mode"], "tunnel")}
                        options={CILIUM_ROUTING_MODE_OPTIONS}
                        onChange={(v) => updateVarField("cilium_routing_mode", v)}
                      />
                      <div>
                        <label className="block mb-1 text-xs font-medium">VIP 网卡</label>
                        <input
                          type="text"
                          value={asString(varsRec["kube_vip_interface"])}
                          onChange={(e) => updateVarField("kube_vip_interface", e.target.value)}
                          placeholder="ens192"
                          className="park-input font-mono-code"
                        />
                      </div>
                      <div className="space-y-1.5">
                        <label htmlFor="studio-ca-validity" className="block text-xs font-medium">
                          CA 有效期
                        </label>
                        <input
                          id="studio-ca-validity"
                          type="text"
                          value={asString(varsRec["ca_cert_validity"], "867240h")}
                          onChange={(e) => updateVarField("ca_cert_validity", e.target.value)}
                          placeholder="867240h / 30y / 10y"
                          className="park-input font-mono-code tabular-nums"
                        />
                        <div className="flex flex-wrap gap-1">
                          {CA_VALIDITY_PRESETS.map((p) => {
                            const active =
                              asString(varsRec["ca_cert_validity"], "867240h") === p.value;
                            return (
                              <button
                                key={p.value}
                                type="button"
                                onClick={() => updateVarField("ca_cert_validity", p.value)}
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
                      <div className="space-y-1.5">
                        <label htmlFor="studio-leaf-validity" className="block text-xs font-medium">
                          叶证书有效期
                        </label>
                        <input
                          id="studio-leaf-validity"
                          type="text"
                          value={asString(varsRec["cert_validity"], "867240h")}
                          onChange={(e) => updateVarField("cert_validity", e.target.value)}
                          placeholder="867240h / 3y / 1y"
                          className="park-input font-mono-code tabular-nums"
                        />
                        <div className="flex flex-wrap gap-1">
                          {LEAF_VALIDITY_PRESETS.map((p) => {
                            const active =
                              asString(varsRec["cert_validity"], "867240h") === p.value;
                            return (
                              <button
                                key={p.value}
                                type="button"
                                onClick={() => updateVarField("cert_validity", p.value)}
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
                    </div>
                    <div>
                      <label className="block mb-1 text-xs font-medium">NTP 服务器（逗号分隔）</label>
                      <input
                        type="text"
                        value={ntpDraft}
                        onChange={(e) => {
                          setNtpDraft(e.target.value);
                          const list = e.target.value
                            .split(",")
                            .map((s) => s.trim())
                            .filter(Boolean);
                          updateVarField("ntp_servers", list);
                        }}
                        placeholder="192.168.10.1, ntp.aliyun.com"
                        className="park-input font-mono-code"
                      />
                    </div>
                  </div>

                  <div className="park-card p-4 space-y-3">
                    <div className="text-xs font-semibold">SSH 连接与提权</div>
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <Select
                        label="连接器"
                        value={asString(varsRec["connector"], "ssh")}
                        options={CONNECTOR_OPTIONS}
                        onChange={(v) => updateVarField("connector", v as ConnectorType)}
                      />
                      <div>
                        <label className="block mb-1 text-xs font-medium">SSH 端口</label>
                        <input
                          type="number"
                          value={asNumber(varsRec["ssh_port"], 22)}
                          onChange={(e) =>
                            updateVarField("ssh_port", Number.parseInt(e.target.value || "22", 10))
                          }
                          placeholder="22"
                          className="park-input tabular-nums font-mono-code"
                        />
                      </div>
                      <div>
                        <label className="block mb-1 text-xs font-medium">SSH 用户</label>
                        <input
                          type="text"
                          value={asString(varsRec["ssh_user"])}
                          onChange={(e) => updateVarField("ssh_user", e.target.value)}
                          placeholder="root"
                          className="park-input font-mono-code"
                        />
                      </div>
                      <div>
                        <label className="block mb-1 text-xs font-medium">SSH 密码</label>
                        <input
                          type="password"
                          value={asString(varsRec["ssh_password"])}
                          onChange={(e) => updateVarField("ssh_password", e.target.value)}
                          placeholder="••••••••"
                          autoComplete="new-password"
                          className="park-input font-mono-code"
                        />
                      </div>
                      <Select
                        label="提权方式"
                        value={asString(varsRec["become_method"], "sudo")}
                        options={BECOME_METHOD_OPTIONS}
                        onChange={(v) => updateVarField("become_method", v as BecomeMethod)}
                      />
                      <div>
                        <label className="block mb-1 text-xs font-medium">提权密码</label>
                        <input
                          type="password"
                          value={asString(varsRec["become_password"])}
                          onChange={(e) => updateVarField("become_password", e.target.value)}
                          placeholder="••••••••"
                          autoComplete="new-password"
                          className="park-input font-mono-code"
                        />
                      </div>
                    </div>
                    <Switch
                      checked={asBool(varsRec["become"], false)}
                      onChange={(v) => updateVarField("become", v)}
                      label="启用提权 (become)"
                    />
                  </div>

                  <div className="park-card p-4 space-y-3">
                    <div className="text-xs font-semibold">私库与镜像</div>
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <div className="sm:col-span-2">
                        <label className="block mb-1 text-xs font-medium">私库地址</label>
                        <input
                          type="text"
                          value={asString(registryRec["url"])}
                          onChange={(e) => updateNestedVarField("registry", "url", e.target.value)}
                          placeholder="192.168.10.50:5000/rtkk"
                          className="park-input tabular-nums font-mono-code"
                        />
                      </div>
                      <Select
                        label="协议方案"
                        value={asString(registryRec["scheme"], "auto")}
                        options={REGISTRY_SCHEME_OPTIONS}
                        onChange={(v) => updateNestedVarField("registry", "scheme", v as RegistryScheme)}
                      />
                      <div>
                        <label className="block mb-1 text-xs font-medium">私库用户</label>
                        <input
                          type="text"
                          value={asString(registryRec["username"])}
                          onChange={(e) =>
                            updateNestedVarField("registry", "username", e.target.value)
                          }
                          placeholder="admin"
                          className="park-input font-mono-code"
                        />
                      </div>
                      <div>
                        <label className="block mb-1 text-xs font-medium">私库密码</label>
                        <input
                          type="password"
                          value={asString(registryRec["password"])}
                          onChange={(e) =>
                            updateNestedVarField("registry", "password", e.target.value)
                          }
                          placeholder="••••••••"
                          autoComplete="new-password"
                          className="park-input font-mono-code"
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={asBool(registryRec["insecure"], false)}
                          onChange={(v) => updateNestedVarField("registry", "insecure", v)}
                          label="跳过私库 TLS 校验"
                        />
                      </div>
                    </div>
                  </div>

                  <div className="park-card p-4 space-y-3">
                    <div className="text-xs font-semibold">内置扩展组件</div>
                    <div className="space-y-3">
                      <Switch
                        checked={asBool(addonsRec["nodelocaldns"], true)}
                        onChange={(v) => updateNestedVarField("addons", "nodelocaldns", v)}
                        label="NodeLocalDNS"
                      />
                      <Switch
                        checked={asBool(addonsRec["openebs"], true)}
                        onChange={(v) => updateNestedVarField("addons", "openebs", v)}
                        label="OpenEBS LocalPV"
                      />
                      <Switch
                        checked={asBool(addonsRec["metrics_server"], true)}
                        onChange={(v) => updateNestedVarField("addons", "metrics_server", v)}
                        label="Metrics Server"
                      />
                    </div>
                  </div>
                </div>
              ),
            },
            {
              value: "role_vars",
              label: "角色分档",
              content: (
                <div className="space-y-4">
                  <div className="flex flex-wrap gap-2">
                    {(
                      [
                        { key: "kube_control_plane", label: "Master (kube_control_plane)" },
                        { key: "kube_node", label: "Worker (kube_node)" },
                        { key: "etcd", label: "etcd" },
                      ] as const
                    ).map((g) => (
                      <Button
                        key={g.key}
                        variant={roleVarTab === g.key ? "primary" : "secondary"}
                        size="sm"
                        onClick={() => setRoleVarTab(g.key)}
                      >
                        {g.label}
                      </Button>
                    ))}
                  </div>

                  <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                    <div className="park-card p-4 space-y-3">
                      <div className="text-xs font-semibold font-mono-code">{roleVarTab}</div>
                      {roleVarTab === "etcd" ? (
                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                          <div>
                            <label className="block mb-1 text-xs font-medium">
                              etcd_quota_backend_bytes
                            </label>
                            <input
                              type="text"
                              value={asString(activeRoleVars["etcd_quota_backend_bytes"])}
                              onChange={(e) =>
                                updateRoleVarField(
                                  "etcd",
                                  "etcd_quota_backend_bytes",
                                  e.target.value,
                                )
                              }
                              placeholder="8589934592"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                          <div>
                            <label className="block mb-1 text-xs font-medium">
                              etcd_auto_compaction_retention
                            </label>
                            <input
                              type="text"
                              value={asString(activeRoleVars["etcd_auto_compaction_retention"])}
                              onChange={(e) =>
                                updateRoleVarField(
                                  "etcd",
                                  "etcd_auto_compaction_retention",
                                  e.target.value,
                                )
                              }
                              placeholder="1"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                        </div>
                      ) : (
                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                          <div>
                            <label className="block mb-1 text-xs font-medium">
                              kube_reserved.cpu
                            </label>
                            <input
                              type="text"
                              value={asString(kubeReserved["cpu"])}
                              onChange={(e) =>
                                updateRoleVarNested(roleVarTab, "kube_reserved", "cpu", e.target.value)
                              }
                              placeholder="500m"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                          <div>
                            <label className="block mb-1 text-xs font-medium">
                              kube_reserved.memory
                            </label>
                            <input
                              type="text"
                              value={asString(kubeReserved["memory"])}
                              onChange={(e) =>
                                updateRoleVarNested(
                                  roleVarTab,
                                  "kube_reserved",
                                  "memory",
                                  e.target.value,
                                )
                              }
                              placeholder="2Gi"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                          <div>
                            <label className="block mb-1 text-xs font-medium">
                              system_reserved.cpu
                            </label>
                            <input
                              type="text"
                              value={asString(systemReserved["cpu"])}
                              onChange={(e) =>
                                updateRoleVarNested(
                                  roleVarTab,
                                  "system_reserved",
                                  "cpu",
                                  e.target.value,
                                )
                              }
                              placeholder="500m"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                          <div>
                            <label className="block mb-1 text-xs font-medium">
                              system_reserved.memory
                            </label>
                            <input
                              type="text"
                              value={asString(systemReserved["memory"])}
                              onChange={(e) =>
                                updateRoleVarNested(
                                  roleVarTab,
                                  "system_reserved",
                                  "memory",
                                  e.target.value,
                                )
                              }
                              placeholder="1Gi"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                          <div>
                            <label className="block mb-1 text-xs font-medium">
                              eviction_hard.memory.available
                            </label>
                            <input
                              type="text"
                              value={asString(evictionHard["memory.available"])}
                              onChange={(e) =>
                                updateRoleVarNested(
                                  roleVarTab,
                                  "eviction_hard",
                                  "memory.available",
                                  e.target.value,
                                )
                              }
                              placeholder="500Mi"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                          <div>
                            <label className="block mb-1 text-xs font-medium">max_pods</label>
                            <input
                              type="number"
                              value={asString(activeRoleVars["max_pods"])}
                              onChange={(e) => {
                                const v = e.target.value.trim();
                                updateRoleVarField(
                                  roleVarTab,
                                  "max_pods",
                                  v ? Number.parseInt(v, 10) : undefined,
                                );
                              }}
                              placeholder="110"
                              className="park-input tabular-nums font-mono-code"
                            />
                          </div>
                        </div>
                      )}
                    </div>

                    <div className="park-card p-4 space-y-2.5">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-xs font-semibold font-mono-code">
                          role_vars.{roleVarTab} (JSON)
                        </span>
                        <Button variant="secondary" size="sm" onClick={applyRoleVarJson}>
                          应用 JSON
                        </Button>
                      </div>
                      <textarea
                        rows={10}
                        value={roleVarJsonDraft}
                        onChange={(e) => setRoleVarJsonDraft(e.target.value)}
                        className="park-textarea"
                      />
                    </div>
                  </div>
                </div>
              ),
            },
            {
              value: "secrets",
              label: "托管凭据",
              badge: Object.keys(secretFingerprints).length,
              content: (
                <ClusterSecretsPanel
                  clusterId={activeClusterId}
                  secretFingerprints={secretFingerprints}
                  onSecretsUpdated={loadConfig}
                />
              ),
            },
            {
              value: "manifests",
              label: "自定义清单",
              content: <ClusterManifestsPanel clusterId={activeClusterId} />,
            },
            {
              value: "yaml",
              label: "YAML 源码",
              content: (
                <div className="park-card p-4 space-y-3">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs font-mono-code" style={{ color: "var(--text-muted)" }}>
                      脱敏 YAML（保存后自动同步结构化视图）
                    </span>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={<Copy size={13} />}
                      onClick={() =>
                        void copyTextToClipboard(rawYaml).then((ok) =>
                          pushToast(ok ? "success" : "error", ok ? "已复制" : "复制失败"),
                        )
                      }
                    >
                      复制
                    </Button>
                  </div>
                  <textarea
                    rows={22}
                    value={rawYaml}
                    onChange={(e) => {
                      setRawYaml(e.target.value);
                      setEditMode("yaml");
                    }}
                    className="park-textarea"
                  />
                </div>
              ),
            },
          ]}
        />
      </StateView>

      <RevisionDiffDrawer
        open={revisionDrawerOpen}
        onOpenChange={setRevisionDrawerOpen}
        clusterId={activeClusterId}
        currentRevision={revision}
        onRolledBack={async () => {
          await Promise.all([loadConfig(), refreshClusters(activeClusterId)]);
        }}
      />

      <Dialog
        open={probeOpen}
        onOpenChange={setProbeOpen}
        title="主机探测结果"
        maxWidthClass="max-w-3xl"
        footer={
          <Button variant="primary" size="sm" onClick={() => setProbeOpen(false)}>
            关闭
          </Button>
        }
      >
        <DataTable
          rows={probeResults}
          getRowKey={(r) => r.host}
          columns={probeColumns}
          emptyText="无探测结果"
        />
      </Dialog>
    </div>
  );
}
