import {
  Activity,
  Code2,
  Copy,
  FileCode2,
  FileText,
  FileUp,
  KeyRound,
  Layers,
  Plus,
  RotateCcw,
  Save,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Trash2,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import { ApiClientError } from "../../lib/api/client";
import {
  deleteClusterRegistryCa,
  deleteClusterSshKey,
  fetchClusterConfig,
  fetchClusterManifests,
  probeClusterHosts,
  putClusterRegistryCa,
  putClusterSshKey,
  saveClusterConfig,
  type ClusterConfigWritePayload,
  type ClusterManifestRecord,
  type HostProbeResult,
} from "../../lib/api/clusters";
import {
  STACK_VERSION_FIELDS,
  type BecomeMethod,
  type CniPlugin,
  type ConnectorType,
  type RegistryScheme,
} from "../../lib/api/enums";
import { fetchArtifactSources, type RecommendedVersions } from "../../lib/api/settings";
import { copyTextToClipboard } from "../../lib/clipboard";
import { expandIpv4Range } from "../../lib/format";
import { Button } from "../primitives/Button";
import { Checkbox } from "../primitives/Checkbox";
import { ClusterSelector } from "../primitives/ClusterSelector";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { DataTable, type DataTableColumn } from "../primitives/DataTable";
import { Dialog } from "../primitives/Dialog";
import { Drawer } from "../primitives/Drawer";
import { Select, type SelectOption } from "../primitives/Select";
import { StateView } from "../primitives/StateView";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";
import { ClusterManifestsPanel } from "../studio/ClusterSecretsAndManifestsPanel";
import {
  CiliumNetworkControls,
  ClusterAdvancedVarsSection,
  RegistryMirrorControls,
  RegistryMirrorsDrawer,
} from "./ClusterConfigAdvanced";
import { TemplatePreviewDrawer } from "./TemplatePreviewDrawer";

export interface ClusterConfigTabProps {
  clusterId: string;
  view: "nodes" | "config";
  onSelectCluster: (clusterId: string) => void;
  onClusterMutated: () => Promise<void>;
}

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
  { value: "ssh", label: "SSH" },
  { value: "local", label: "本机" },
];

const BECOME_METHOD_OPTIONS: readonly SelectOption[] = [
  { value: "sudo", label: "sudo" },
  { value: "su", label: "su (PTY)" },
];

const REGISTRY_SCHEME_OPTIONS: readonly SelectOption[] = [
  { value: "auto", label: "自动协商" },
  { value: "https", label: "HTTPS" },
  { value: "http", label: "HTTP" },
];

const CNI_OPTIONS: readonly SelectOption[] = [
  { value: "cilium", label: "Cilium" },
  { value: "custom", label: "自定义" },
  { value: "none", label: "不安装" },
];

const CILIUM_ROUTING_MODE_OPTIONS: readonly SelectOption[] = [
  { value: "tunnel", label: "VXLAN 隧道" },
  { value: "native", label: "同二层直连" },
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

export function ClusterConfigTab({
  clusterId,
  view,
  onSelectCluster,
  onClusterMutated,
}: ClusterConfigTabProps) {
  const { pushToast } = useToast();

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [configured, setConfigured] = useState(false);
  const [inventoryDoc, setInventoryDoc] = useState<Record<string, unknown>>({});
  const [rawYaml, setRawYaml] = useState("");
  const [editMode, setEditMode] = useState<"structured" | "yaml">("structured");
  const [yamlDrawerOpen, setYamlDrawerOpen] = useState(false);
  const [manifestsDrawerOpen, setManifestsDrawerOpen] = useState(false);
  const [mirrorsDrawerOpen, setMirrorsDrawerOpen] = useState(false);
  const [manifests, setManifests] = useState<ClusterManifestRecord[]>([]);
  const [secretFingerprints, setSecretFingerprints] = useState<Record<string, string>>({});
  const [recommendedVersions, setRecommendedVersions] = useState<RecommendedVersions | null>(null);
  const [warnings, setWarnings] = useState<string[]>([]);

  const [selectedHosts, setSelectedHosts] = useState<Set<string>>(new Set());
  const [singleAddOpen, setSingleAddOpen] = useState(false);
  const [batchAddOpen, setBatchAddOpen] = useState(false);
  const [singleHostName, setSingleHostName] = useState("");
  const [singleHostIp, setSingleHostIp] = useState("");
  const [batchPrefix, setBatchPrefix] = useState("");
  const [batchRange, setBatchRange] = useState("");
  const [batchRole, setBatchRole] = useState<BatchRolePreset>("kube_node");
  const [ntpDraft, setNtpDraft] = useState("");
  const [dnsDraft, setDnsDraft] = useState("");
  const [sshPortDraft, setSshPortDraft] = useState("22");
  const [dirty, setDirty] = useState(false);

  const [saving, setSaving] = useState(false);
  const [probing, setProbing] = useState(false);
  const [probeOpen, setProbeOpen] = useState(false);
  const [probeResults, setProbeResults] = useState<HostProbeResult[]>([]);
  const [previewOpen, setPreviewOpen] = useState(false);

  // Integrated SSH Key & Registry CA dialogs
  const [sshKeyModalOpen, setSshKeyModalOpen] = useState(false);
  const [sshKeyPem, setSshKeyPem] = useState("");
  const [sshPassphrase, setSshPassphrase] = useState("");
  const [savingSshKey, setSavingSshKey] = useState(false);
  const [confirmDeleteSsh, setConfirmDeleteSsh] = useState(false);
  const sshFileRef = useRef<HTMLInputElement | null>(null);

  const [caModalOpen, setCaModalOpen] = useState(false);
  const [caPem, setCaPem] = useState("");
  const [savingCa, setSavingCa] = useState(false);
  const [confirmDeleteCa, setConfirmDeleteCa] = useState(false);
  const caFileRef = useRef<HTMLInputElement | null>(null);

  const refreshManifests = useCallback(async () => {
    try {
      const res = await fetchClusterManifests(clusterId);
      setManifests(res.items);
    } catch {
      // keep existing badge count on transient failure
    }
  }, [clusterId]);

  const loadConfig = useCallback(
    async (silent = false) => {
      if (!silent) {
        setLoading(true);
      }
      setError(null);
      try {
        const [res, mfRes] = await Promise.all([
          fetchClusterConfig(clusterId),
          fetchClusterManifests(clusterId).catch(() => ({ items: [] as ClusterManifestRecord[] })),
        ]);
        setConfigured(res.configured);
        setInventoryDoc(res.inventory);
        setRawYaml(res.masked_yaml);
        setManifests(mfRes.items);
        setSecretFingerprints(res.secret_fingerprints);
        setWarnings(res.warnings);
        const loadedVars = asRecord(res.inventory["vars"]);
        setNtpDraft(asStringArray(loadedVars["ntp_servers"]).join(", "));
        const loadedDnsServers = asStringArray(loadedVars["dns_servers"]);
        setDnsDraft(
          loadedDnsServers.length > 0
            ? loadedDnsServers.join(", ")
            : asString(loadedVars["dns_upstream"]),
        );
        const loadedPort = asNumber(
          loadedVars["ansible_port"] ?? loadedVars["ssh_port"],
          22,
        );
        setSshPortDraft(String(loadedPort));
        setDirty(false);
        setEditMode("structured");
      } catch (err) {
        setError(
          err instanceof ApiClientError ? `${err.message} (${err.code})` : "集群配置读取失败",
        );
      } finally {
        if (!silent) {
          setLoading(false);
        }
      }
    },
    [clusterId],
  );

  useEffect(() => {
    void loadConfig();
    fetchArtifactSources()
      .then((res) => setRecommendedVersions(res.recommended_versions))
      .catch(() => setRecommendedVersions(null));
  }, [loadConfig]);

  const handleFillRecommendedVersions = () => {
    if (!recommendedVersions) {
      return;
    }
    setInventoryDoc((prev) => {
      const nextVars = { ...asRecord(prev["vars"]) };
      for (const field of STACK_VERSION_FIELDS) {
        nextVars[field.key] = recommendedVersions[field.key];
      }
      return { ...prev, vars: nextVars };
    });
    setDirty(true);
    pushToast("info", "已填充推荐版本，保存后生效");
  };

  const varsRec = useMemo(() => asRecord(inventoryDoc["vars"]), [inventoryDoc]);
  const registryRec = useMemo(() => asRecord(varsRec["registry"]), [varsRec]);
  const addonsRec = useMemo(() => asRecord(varsRec["addons"]), [varsRec]);
  const hostsMap = useMemo(() => asRecord(inventoryDoc["hosts"]), [inventoryDoc]);
  const rolesMap = useMemo(() => asRecord(inventoryDoc["roles"]), [inventoryDoc]);

  const updateVarField = useCallback(
    (key: string, value: unknown, removeAliases: readonly string[] = []) => {
      setInventoryDoc((prev) => {
        const next = cloneDeepRecord(prev);
        const nextVars = asRecord(next["vars"]);
        for (const alias of removeAliases) {
          delete nextVars[alias];
        }
        if (value === undefined) {
          delete nextVars[key];
        } else {
          nextVars[key] = value;
        }
        next["vars"] = nextVars;
        return next;
      });
      setDirty(true);
      setEditMode("structured");
    },
    [],
  );

  const updateNestedVarField = useCallback((sectionKey: string, key: string, value: unknown) => {
    setInventoryDoc((prev) => {
      const next = cloneDeepRecord(prev);
      const nextVars = asRecord(next["vars"]);
      const sub = asRecord(nextVars[sectionKey]);
      if (value === undefined || value === "") {
        delete sub[key];
      } else {
        sub[key] = value;
      }
      nextVars[sectionKey] = sub;
      next["vars"] = nextVars;
      return next;
    });
    setDirty(true);
    setEditMode("structured");
  }, []);

  const updateRegistryUrl = useCallback((nextUrl: string) => {
    setInventoryDoc((prev) => {
      const next = cloneDeepRecord(prev);
      const nextVars = asRecord(next["vars"]);
      const sub = asRecord(nextVars["registry"]);
      const trimmed = nextUrl.trim();
      if (!trimmed) {
        delete sub["url"];
        delete sub["host"];
      } else {
        sub["url"] = nextUrl;
        const derivedHost = trimmed.replace(/^https?:\/\//i, "").split("/")[0] ?? "";
        if (derivedHost) {
          sub["host"] = derivedHost;
        }
      }
      nextVars["registry"] = sub;
      next["vars"] = nextVars;
      return next;
    });
    setDirty(true);
    setEditMode("structured");
  }, []);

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
      .sort((a, b) =>
        a.hostname.localeCompare(b.hostname, undefined, { numeric: true, sensitivity: "base" }),
      );
  }, [hostsMap, rolesMap]);

  const hostSelectOptions = useMemo<SelectOption[]>(
    () =>
      hostRows.map((h) => ({
        value: h.hostname,
        label: h.ip ? `${h.hostname} (${h.ip})` : h.hostname,
      })),
    [hostRows],
  );

  const readinessMissing = useMemo<string[]>(() => {
    const missing: string[] = [];
    if (asStringArray(rolesMap["kube_control_plane"]).length === 0) {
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
    updater: (hosts: Record<string, unknown>, roles: Record<string, string[]>) => void,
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
    setDirty(true);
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
    setSingleAddOpen(false);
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
    setBatchAddOpen(false);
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

  const buildPayload = (explicitMode?: "structured" | "yaml"): ClusterConfigWritePayload => {
    const modeToUse = explicitMode ?? editMode;
    if (modeToUse === "yaml") {
      return { mode: "yaml", raw_yaml: rawYaml };
    }
    return { mode: "structured", inventory: inventoryDoc };
  };

  const handleSave = async (explicitMode?: "structured" | "yaml") => {
    setSaving(true);
    try {
      const res = await saveClusterConfig(clusterId, buildPayload(explicitMode));
      setConfigured(res.configured);
      setSecretFingerprints(res.secret_fingerprints);
      setWarnings(res.warnings);
      await Promise.all([loadConfig(true), onClusterMutated()]);
      if (explicitMode === "yaml") {
        setYamlDrawerOpen(false);
      }
      pushToast("success", `配置已保存 (r${res.revision})`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "配置保存失败");
    } finally {
      setSaving(false);
    }
  };

  const handleProbe = async () => {
    setProbing(true);
    try {
      const targetHosts = Array.from(selectedHosts);
      const res = await probeClusterHosts(clusterId, targetHosts);
      setProbeResults(res.results);
      setProbeOpen(true);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "主机探测失败");
    } finally {
      setProbing(false);
    }
  };

  const handleReadFile = async (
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

  const handleSaveSshKey = async () => {
    if (!sshKeyPem.trim()) {
      pushToast("error", "私钥内容不能为空");
      return;
    }
    setSavingSshKey(true);
    try {
      const res = await putClusterSshKey(clusterId, {
        private_key_pem: sshKeyPem,
        passphrase: sshPassphrase.length > 0 ? sshPassphrase : undefined,
      });
      setSshKeyPem("");
      setSshPassphrase("");
      setSshKeyModalOpen(false);
      await loadConfig(true);
      pushToast("success", `SSH 私钥已托管 (${res.fingerprint})`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "SSH 私钥保存失败");
    } finally {
      setSavingSshKey(false);
    }
  };

  const handleDeleteSshKey = async () => {
    setSavingSshKey(true);
    try {
      await deleteClusterSshKey(clusterId);
      setConfirmDeleteSsh(false);
      setSshKeyModalOpen(false);
      await loadConfig(true);
      pushToast("success", "SSH 私钥已移除");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "SSH 私钥移除失败");
    } finally {
      setSavingSshKey(false);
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
      setCaModalOpen(false);
      await loadConfig(true);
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
      setCaModalOpen(false);
      await loadConfig(true);
      pushToast("success", "私库 CA 已移除");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "私库 CA 移除失败");
    } finally {
      setSavingCa(false);
    }
  };

  const sshFp = secretFingerprints["ssh_private_key"] ?? "";
  const caFp = secretFingerprints["registry_ca_crt"] ?? "";
  const becomePassFp = secretFingerprints["become_password"] ?? "";
  const registryPassFp = secretFingerprints["registry_password"] ?? "";
  const roleVarsCount = Object.keys(asRecord(inventoryDoc["role_vars"])).length;
  const hasManifestL2Pool = useMemo(
    () =>
      manifests.some(
        (m) =>
          m.enabled &&
          (m.content.includes("CiliumLoadBalancerIPPool") ||
            m.name.toLowerCase().includes("l2-lb")),
      ),
    [manifests],
  );

  const hostColumns: DataTableColumn<HostRow>[] = [
    {
      key: "hostname",
      header: "主机名",
      widthClass: "whitespace-nowrap",
      render: (r) => <span className="font-mono-code text-xs font-medium">{r.hostname}</span>,
    },
    {
      key: "ip",
      header: "IP 地址",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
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
      header: "Etcd",
      render: (r) => (
        <Checkbox
          checked={r.isEtcd}
          ariaLabel={`${r.hostname} Etcd`}
          onChange={(v) => handleToggleHostRole(r.hostname, "etcd", v)}
        />
      ),
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      widthClass: "whitespace-nowrap",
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
        <span className={`park-badge ${r.reachable ? "park-badge-ok" : "park-badge-err"}`}>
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
      key: "nic",
      header: "主网卡",
      render: (r) => (
        <span className="font-mono-code text-xs">
          {r.primary_nic || r.nics[0] || "—"}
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

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        {view === "nodes" ? (
          <>
            <div className="flex flex-wrap items-center gap-2 min-w-0">
              <ClusterSelector clusterId={clusterId} onSelect={onSelectCluster} />
              <span className="text-xs font-mono-code tabular-nums shrink-0" style={{ color: "var(--text-muted)" }}>
                共 {hostRows.length} 台
                {selectedHosts.size > 0 ? ` · 已选 ${selectedHosts.size}` : ""}
              </span>
              {dirty ? <span className="park-badge park-badge-warn">未保存</span> : null}
              {!configured ? (
                <span className="park-badge park-badge-warn">
                  缺项: {readinessMissing.join(" / ") || "拓扑未完备"}
                </span>
              ) : null}
            </div>

            <div className="flex flex-wrap items-center gap-1.5 shrink-0">
              <Button
                variant="secondary"
                size="sm"
                icon={<Layers size={13} />}
                onClick={() => setBatchAddOpen(true)}
              >
                批量生成
              </Button>
              <Button
                variant="secondary"
                size="sm"
                icon={<Plus size={13} />}
                onClick={() => setSingleAddOpen(true)}
              >
                添加节点
              </Button>
              <Button
                variant="secondary"
                size="sm"
                icon={<Activity size={13} />}
                disabled={probing || hostRows.length === 0}
                onClick={() => void handleProbe()}
              >
                {probing
                  ? "探测中…"
                  : selectedHosts.size > 0
                    ? `探测 (${selectedHosts.size})`
                    : "探测主机"}
              </Button>
              <span
                aria-hidden="true"
                className="hidden sm:block h-4 w-px mx-0.5 shrink-0"
                style={{ backgroundColor: "var(--border)" }}
              />
              {dirty ? (
                <Button
                  variant="ghost"
                  size="sm"
                  icon={<RotateCcw size={12} />}
                  disabled={saving}
                  onClick={() => void loadConfig()}
                >
                  放弃
                </Button>
              ) : null}
              <Button
                variant="primary"
                size="sm"
                icon={<Save size={13} />}
                disabled={saving || !dirty}
                onClick={() => void handleSave("structured")}
              >
                {saving ? "保存中…" : "保存配置"}
              </Button>
            </div>
          </>
        ) : (
          <>
            <div className="flex flex-wrap items-center gap-2 min-w-0">
              <ClusterSelector clusterId={clusterId} onSelect={onSelectCluster} />
              {!configured ? (
                <span className="park-badge park-badge-warn">
                  缺项: {readinessMissing.join(" / ") || "拓扑未完备"}
                </span>
              ) : null}
              {dirty ? <span className="park-badge park-badge-warn">未保存</span> : null}
            </div>

            <div className="flex flex-wrap items-center gap-1.5 shrink-0">
              <Button
                variant="secondary"
                size="sm"
                icon={<FileText size={13} />}
                onClick={() => setManifestsDrawerOpen(true)}
                data-testid="custom-manifests-drawer-btn"
              >
                {manifests.length > 0 ? `自定义清单 · ${manifests.length}` : "自定义清单"}
              </Button>
              <Button
                variant="secondary"
                size="sm"
                icon={<Code2 size={13} />}
                onClick={() => setYamlDrawerOpen(true)}
                data-testid="raw-yaml-drawer-btn"
              >
                YAML 源码
              </Button>
              <Button
                variant="secondary"
                size="sm"
                icon={<FileCode2 size={13} />}
                disabled={hostRows.length === 0}
                onClick={() => setPreviewOpen(true)}
              >
                预览渲染
              </Button>
              <span
                aria-hidden="true"
                className="hidden sm:block h-4 w-px mx-0.5 shrink-0"
                style={{ backgroundColor: "var(--border)" }}
              />
              {dirty ? (
                <Button
                  variant="ghost"
                  size="sm"
                  icon={<RotateCcw size={12} />}
                  disabled={saving}
                  onClick={() => void loadConfig()}
                >
                  放弃
                </Button>
              ) : null}
              <Button
                variant="primary"
                size="sm"
                icon={<Save size={13} />}
                disabled={saving || !dirty}
                onClick={() => void handleSave("structured")}
              >
                {saving ? "保存中…" : "保存配置"}
              </Button>
            </div>
          </>
        )}
      </div>

      {warnings.length > 0 ? (
        <div
          className="park-card p-3 space-y-1 text-xs"
          style={{ borderColor: "var(--status-warn-border)" }}
        >
          <div
            className="font-semibold inline-flex items-center gap-1.5"
            style={{ color: "var(--status-warn-fg)" }}
          >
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

      {view === "config" && roleVarsCount > 0 ? (
        <div className="park-card px-4 py-2.5 flex items-center justify-between gap-2 text-xs">
          <div className="flex items-center gap-2 min-w-0">
            <span className="font-semibold">角色覆写 ({roleVarsCount})</span>
            <span className="truncate" style={{ color: "var(--text-muted)" }}>
              存在按角色覆盖变量，在 YAML 源码中编辑
            </span>
          </div>
          <Button variant="secondary" size="sm" onClick={() => setYamlDrawerOpen(true)}>
            查看源码
          </Button>
        </div>
      ) : null}

      <StateView loading={loading} error={error} onRetry={() => void loadConfig()}>
        {view === "nodes" ? (
          <DataTable
            rows={hostRows}
            getRowKey={(r) => r.hostname}
            columns={hostColumns}
            selection={{
              selectedKeys: selectedHosts,
              onChangeSelectedKeys: setSelectedHosts,
            }}
            emptyText="暂无集群节点"
          />
        ) : (
          <div className="space-y-4">
            <div className="park-card p-4 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-xs font-semibold">组件版本 (14 项)</span>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Sparkles size={13} />}
                  disabled={!recommendedVersions}
                  onClick={handleFillRecommendedVersions}
                  data-testid="fill-recommended-versions-btn"
                >
                  推荐版本
                </Button>
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 lg:grid-cols-4 gap-3">
                {STACK_VERSION_FIELDS.map((field) => {
                  const explicit = asString(varsRec[field.key]);
                  return (
                    <div key={field.key}>
                      <label
                        htmlFor={`cluster-ver-${field.key}`}
                        className="block mb-1 text-xs font-medium truncate"
                      >
                        {field.label}
                      </label>
                      <input
                        id={`cluster-ver-${field.key}`}
                        type="text"
                        value={explicit}
                        onChange={(e) =>
                          updateVarField(field.key, e.target.value ? e.target.value : undefined)
                        }
                        placeholder={field.placeholder}
                        title={explicit || field.placeholder}
                        className="park-input font-mono-code tabular-nums"
                      />
                    </div>
                  );
                })}
              </div>
            </div>

            <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 items-start">
              <div className="space-y-4">
                <div className="park-card p-4 space-y-3">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs font-semibold">SSH 连接与认证</span>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={<KeyRound size={12} />}
                      onClick={() => setSshKeyModalOpen(true)}
                      data-testid="manage-ssh-key-btn"
                    >
                      {sshFp ? "SSH 私钥 · 已托管" : "配置 SSH 私钥"}
                    </Button>
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <Select
                      label="连接器"
                      value={asString(
                        varsRec["ansible_connection"] ??
                          varsRec["connector_type"] ??
                          varsRec["connector"],
                        "ssh",
                      )}
                      options={CONNECTOR_OPTIONS}
                      onChange={(v) =>
                        updateVarField("ansible_connection", v as ConnectorType, [
                          "connector",
                          "connector_type",
                        ])
                      }
                    />
                    <div>
                      <label htmlFor="studio-ssh-port" className="block mb-1 text-xs font-medium">
                        SSH 端口
                      </label>
                      <input
                        id="studio-ssh-port"
                        type="number"
                        min={1}
                        max={65535}
                        value={sshPortDraft}
                        onChange={(e) => {
                          setSshPortDraft(e.target.value);
                          const parsed = Number.parseInt(e.target.value.trim(), 10);
                          if (Number.isFinite(parsed) && parsed >= 1 && parsed <= 65535) {
                            updateVarField("ansible_port", parsed, ["ssh_port"]);
                          }
                        }}
                        onBlur={() => {
                          const parsed = Number.parseInt(sshPortDraft.trim(), 10);
                          const finalPort =
                            Number.isFinite(parsed) && parsed >= 1 && parsed <= 65535 ? parsed : 22;
                          setSshPortDraft(String(finalPort));
                          updateVarField("ansible_port", finalPort, ["ssh_port"]);
                        }}
                        placeholder="22"
                        className="park-input tabular-nums font-mono-code"
                      />
                    </div>
                    <div>
                      <label htmlFor="studio-ssh-user" className="block mb-1 text-xs font-medium">
                        SSH 用户
                      </label>
                      <input
                        id="studio-ssh-user"
                        type="text"
                        value={asString(varsRec["ansible_user"] ?? varsRec["ssh_user"])}
                        onChange={(e) =>
                          updateVarField("ansible_user", e.target.value, ["ssh_user"])
                        }
                        placeholder="root"
                        className="park-input font-mono-code"
                      />
                    </div>
                    <div>
                      <label htmlFor="studio-ssh-pass" className="block mb-1 text-xs font-medium">
                        SSH 密码
                      </label>
                      <input
                        id="studio-ssh-pass"
                        type="password"
                        value={asString(varsRec["ansible_ssh_pass"] ?? varsRec["ssh_password"])}
                        onChange={(e) =>
                          updateVarField("ansible_ssh_pass", e.target.value, ["ssh_password"])
                        }
                        placeholder="••••••••"
                        autoComplete="new-password"
                        className="park-input font-mono-code"
                      />
                    </div>
                    <Select
                      label="提权方式"
                      value={asString(
                        varsRec["ansible_become_method"] ?? varsRec["become_method"],
                        "sudo",
                      )}
                      options={BECOME_METHOD_OPTIONS}
                      onChange={(v) =>
                        updateVarField("ansible_become_method", v as BecomeMethod, [
                          "become_method",
                        ])
                      }
                    />
                    <div>
                      <label htmlFor="studio-become-pass" className="block mb-1 text-xs font-medium">
                        提权密码
                        {becomePassFp ? (
                          <span className="ml-1.5 font-normal text-[11px]" style={{ color: "var(--status-ok-fg)" }}>
                            已托管
                          </span>
                        ) : null}
                      </label>
                      <input
                        id="studio-become-pass"
                        type="password"
                        value={asString(
                          varsRec["ansible_become_pass"] ??
                            varsRec["ansible_become_password"] ??
                            varsRec["become_pass"] ??
                            varsRec["become_password"],
                        )}
                        onChange={(e) =>
                          updateVarField("ansible_become_pass", e.target.value, [
                            "become_password",
                            "become_pass",
                            "ansible_become_password",
                          ])
                        }
                        placeholder="••••••••"
                        autoComplete="new-password"
                        className="park-input font-mono-code"
                      />
                    </div>
                  </div>
                  <Switch
                    checked={asBool(varsRec["ansible_become"] ?? varsRec["become"], false)}
                    onChange={(v) => updateVarField("ansible_become", v, ["become"])}
                    label="启用提权"
                  />
                </div>

                <div className="park-card p-4 space-y-3">
                  <div className="text-xs font-semibold">集群网络与时钟</div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <div>
                      <label htmlFor="studio-cp-endpoint" className="block mb-1 text-xs font-medium">
                        控制面 VIP:端口
                      </label>
                      <input
                        id="studio-cp-endpoint"
                        type="text"
                        value={asString(varsRec["control_plane_endpoint"])}
                        onChange={(e) => updateVarField("control_plane_endpoint", e.target.value)}
                        placeholder="192.168.10.10:6443"
                        className="park-input tabular-nums font-mono-code"
                      />
                    </div>
                    <div>
                      <label htmlFor="studio-vip-iface" className="block mb-1 text-xs font-medium">
                        VIP 网卡
                      </label>
                      <input
                        id="studio-vip-iface"
                        type="text"
                        value={asString(varsRec["vip_interface"])}
                        onChange={(e) => updateVarField("vip_interface", e.target.value)}
                        placeholder="auto"
                        className="park-input font-mono-code"
                      />
                    </div>
                    <div>
                      <label htmlFor="studio-pod-cidr" className="block mb-1 text-xs font-medium">
                        Pod CIDR
                      </label>
                      <input
                        id="studio-pod-cidr"
                        type="text"
                        value={asString(varsRec["pod_subnet"])}
                        onChange={(e) => updateVarField("pod_subnet", e.target.value)}
                        placeholder="10.233.0.0/18"
                        className="park-input tabular-nums font-mono-code"
                      />
                    </div>
                    <div>
                      <label htmlFor="studio-svc-cidr" className="block mb-1 text-xs font-medium">
                        Service CIDR
                      </label>
                      <input
                        id="studio-svc-cidr"
                        type="text"
                        value={asString(varsRec["service_subnet"])}
                        onChange={(e) => updateVarField("service_subnet", e.target.value)}
                        placeholder="10.233.64.0/18"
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
                      <label htmlFor="studio-ntp-servers" className="block mb-1 text-xs font-medium">
                        NTP 服务器
                      </label>
                      <input
                        id="studio-ntp-servers"
                        type="text"
                        value={ntpDraft}
                        onChange={(e) => {
                          setNtpDraft(e.target.value);
                          const list = e.target.value
                            .split(/[\s,]+/)
                            .map((s) => s.trim())
                            .filter(Boolean);
                          updateVarField("ntp_servers", list);
                        }}
                        placeholder="192.168.10.1, ntp.internal"
                        className="park-input font-mono-code"
                      />
                    </div>
                    <div>
                      <label htmlFor="studio-dns-servers" className="block mb-1 text-xs font-medium">
                        DNS 服务器
                      </label>
                      <input
                        id="studio-dns-servers"
                        type="text"
                        value={dnsDraft}
                        onChange={(e) => {
                          setDnsDraft(e.target.value);
                          const list = e.target.value
                            .split(/[\s,]+/)
                            .map((s) => s.trim())
                            .filter(Boolean);
                          updateVarField("dns_servers", list);
                          updateVarField("dns_upstream", list[0] ?? "");
                        }}
                        placeholder="192.168.26.1, 223.5.5.5"
                        className="park-input font-mono-code"
                      />
                    </div>
                    <div className="sm:col-span-2 pt-1">
                      <Switch
                        checked={asBool(varsRec["require_time_sync"], false)}
                        onChange={(v) => updateVarField("require_time_sync", v)}
                        label="强制校验 NTP 同步"
                        description="开启后在预检与加固阶段要求时钟已同步，未同步则阻断执行"
                      />
                    </div>
                  </div>
                  {asString(varsRec["cni_plugin"], "cilium") === "cilium" ? (
                    <CiliumNetworkControls
                      varsRec={varsRec}
                      hasManifestL2Pool={hasManifestL2Pool}
                      updateVarField={updateVarField}
                    />
                  ) : null}
                </div>
              </div>

              <div className="space-y-4">
                <div className="park-card p-4 space-y-3">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs font-semibold">私有镜像仓库</span>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={<ShieldCheck size={12} />}
                      onClick={() => setCaModalOpen(true)}
                      data-testid="manage-registry-ca-btn"
                    >
                      {caFp ? "私库 CA · 已托管" : "配置私库 CA"}
                    </Button>
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <div className="sm:col-span-2">
                      <label htmlFor="studio-registry-url" className="block mb-1 text-xs font-medium">
                        私库地址
                      </label>
                      <input
                        id="studio-registry-url"
                        type="text"
                        value={asString(registryRec["url"])}
                        onChange={(e) => updateRegistryUrl(e.target.value)}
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
                      <label htmlFor="studio-registry-user" className="block mb-1 text-xs font-medium">
                        私库用户
                      </label>
                      <input
                        id="studio-registry-user"
                        type="text"
                        value={asString(registryRec["username"])}
                        onChange={(e) =>
                          updateNestedVarField("registry", "username", e.target.value)
                        }
                        placeholder="admin"
                        className="park-input font-mono-code"
                      />
                    </div>
                    <div className="sm:col-span-2">
                      <label htmlFor="studio-registry-pass" className="block mb-1 text-xs font-medium">
                        私库密码
                        {registryPassFp ? (
                          <span className="ml-1.5 font-normal text-[11px]" style={{ color: "var(--status-ok-fg)" }}>
                            已托管
                          </span>
                        ) : null}
                      </label>
                      <input
                        id="studio-registry-pass"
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
                  </div>
                  <Switch
                    checked={asBool(registryRec["insecure"], false)}
                    onChange={(v) => updateNestedVarField("registry", "insecure", v)}
                    label="跳过私库 TLS 校验"
                  />
                  <RegistryMirrorControls
                    varsRec={varsRec}
                    registryRec={registryRec}
                    updateVarField={updateVarField}
                    updateNestedVarField={updateNestedVarField}
                    onOpenMirrorsDrawer={() => setMirrorsDrawerOpen(true)}
                  />
                </div>

                <div className="park-card p-4 space-y-3">
                  <div className="text-xs font-semibold">证书有效期</div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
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
                        {CA_VALIDITY_PRESETS.map((p) => (
                          <button
                            key={p.value}
                            type="button"
                            data-active={
                              asString(varsRec["ca_cert_validity"], "867240h") === p.value
                                ? "true"
                                : "false"
                            }
                            onClick={() => updateVarField("ca_cert_validity", p.value)}
                            className="rtkk-chip h-6 px-2 text-[11px]"
                          >
                            {p.label}
                          </button>
                        ))}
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
                        {LEAF_VALIDITY_PRESETS.map((p) => (
                          <button
                            key={p.value}
                            type="button"
                            data-active={
                              asString(varsRec["cert_validity"], "867240h") === p.value
                                ? "true"
                                : "false"
                            }
                            onClick={() => updateVarField("cert_validity", p.value)}
                            className="rtkk-chip h-6 px-2 text-[11px]"
                          >
                            {p.label}
                          </button>
                        ))}
                      </div>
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
                      checked={asBool(addonsRec["openebs_localpv"], true)}
                      onChange={(v) => updateNestedVarField("addons", "openebs_localpv", v)}
                      label="OpenEBS LocalPV"
                    />
                    <Switch
                      checked={asBool(addonsRec["metrics_server"], false)}
                      onChange={(v) => updateNestedVarField("addons", "metrics_server", v)}
                      label="Metrics Server"
                    />
                  </div>
                </div>
              </div>
            </div>

            <ClusterAdvancedVarsSection
              varsRec={varsRec}
              updateVarField={updateVarField}
            />
          </div>
        )}
      </StateView>

      <Drawer
        open={yamlDrawerOpen}
        onOpenChange={setYamlDrawerOpen}
        title="YAML 源码（脱敏）"
        side="right"
        widthClass="max-w-3xl"
      >
        <div className="space-y-3 h-full flex flex-col">
          <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
            <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
              不含自定义清单与定时巡检策略
            </span>
            <div className="flex flex-wrap items-center gap-1.5 shrink-0">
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
              <Button
                variant="primary"
                size="sm"
                icon={<Save size={13} />}
                disabled={saving}
                onClick={() => void handleSave("yaml")}
              >
                {saving ? "保存中…" : "保存源码"}
              </Button>
            </div>
          </div>
          <textarea
            id="cluster-raw-yaml"
            aria-label="脱敏 YAML"
            value={rawYaml}
            onChange={(e) => {
              setRawYaml(e.target.value);
              setDirty(true);
              setEditMode("yaml");
            }}
            className="park-textarea flex-1 min-h-[420px] resize-none"
          />
        </div>
      </Drawer>

      <Drawer
        open={manifestsDrawerOpen}
        onOpenChange={setManifestsDrawerOpen}
        title="自定义清单"
        side="right"
        widthClass="max-w-3xl"
      >
        <ClusterManifestsPanel clusterId={clusterId} onMutated={() => void refreshManifests()} />
      </Drawer>

      <RegistryMirrorsDrawer
        open={mirrorsDrawerOpen}
        onOpenChange={setMirrorsDrawerOpen}
        varsRec={varsRec}
        registryRec={registryRec}
        updateVarField={updateVarField}
        updateNestedVarField={updateNestedVarField}
      />

      <TemplatePreviewDrawer
        open={previewOpen}
        onOpenChange={setPreviewOpen}
        clusterId={clusterId}
        hostOptions={hostSelectOptions}
      />

      <Dialog
        open={singleAddOpen}
        onOpenChange={setSingleAddOpen}
        title="添加节点"
        footer={
          <>
            <Button variant="secondary" onClick={() => setSingleAddOpen(false)}>
              取消
            </Button>
            <Button variant="primary" onClick={handleAddSingleHost}>
              添加节点
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div>
            <label htmlFor="single-host-name" className="block mb-1 text-xs font-medium">
              主机名
            </label>
            <input
              id="single-host-name"
              type="text"
              value={singleHostName}
              onChange={(e) => setSingleHostName(e.target.value)}
              placeholder="worker-1"
              aria-label="主机名"
              className="park-input font-mono-code"
              autoFocus
            />
          </div>
          <div>
            <label htmlFor="single-host-ip" className="block mb-1 text-xs font-medium">
              IP 地址
            </label>
            <input
              id="single-host-ip"
              type="text"
              value={singleHostIp}
              onChange={(e) => setSingleHostIp(e.target.value)}
              placeholder="192.168.10.21"
              aria-label="IP 地址"
              className="park-input tabular-nums font-mono-code"
            />
          </div>
        </div>
      </Dialog>

      <Dialog
        open={batchAddOpen}
        onOpenChange={setBatchAddOpen}
        title="批量生成节点"
        footer={
          <>
            <Button variant="secondary" onClick={() => setBatchAddOpen(false)}>
              取消
            </Button>
            <Button variant="primary" onClick={handleBatchAdd}>
              批量添加
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div>
            <label htmlFor="batch-host-prefix" className="block mb-1 text-xs font-medium">
              主机名前缀
            </label>
            <input
              id="batch-host-prefix"
              type="text"
              value={batchPrefix}
              onChange={(e) => setBatchPrefix(e.target.value)}
              placeholder="node-"
              aria-label="主机名前缀"
              className="park-input font-mono-code"
              autoFocus
            />
          </div>
          <div>
            <label htmlFor="batch-ip-range" className="block mb-1 text-xs font-medium">
              IP 范围
            </label>
            <input
              id="batch-ip-range"
              type="text"
              value={batchRange}
              onChange={(e) => setBatchRange(e.target.value)}
              placeholder="192.168.10.21-26"
              aria-label="IP 范围"
              className="park-input tabular-nums font-mono-code"
            />
          </div>
          <Select
            label="默认角色"
            ariaLabel="默认角色"
            value={batchRole}
            options={BATCH_ROLE_OPTIONS}
            onChange={(v) => setBatchRole(v as BatchRolePreset)}
          />
        </div>
      </Dialog>

      <Dialog
        open={sshKeyModalOpen}
        onOpenChange={setSshKeyModalOpen}
        title="SSH 私钥与口令"
        footer={
          <div className="flex items-center justify-between w-full gap-2">
            {sshFp ? (
              <Button
                variant="danger"
                size="sm"
                icon={<Trash2 size={13} />}
                disabled={savingSshKey}
                onClick={() => setConfirmDeleteSsh(true)}
              >
                移除密钥
              </Button>
            ) : (
              <span />
            )}
            <div className="flex items-center gap-2">
              <Button variant="secondary" onClick={() => setSshKeyModalOpen(false)}>
                取消
              </Button>
              <Button
                variant="primary"
                disabled={savingSshKey || !sshKeyPem.trim()}
                onClick={() => void handleSaveSshKey()}
              >
                {savingSshKey ? "保存中…" : "保存密钥"}
              </Button>
            </div>
          </div>
        }
      >
        <div className="space-y-3" data-testid="ssh-key-secret-card">
          {sshFp ? (
            <div className="text-xs font-mono-code" style={{ color: "var(--status-ok-fg)" }}>
              当前已托管 · {sshFp}
            </div>
          ) : null}
          <div className="flex items-center justify-between gap-2">
            <label htmlFor="modal-ssh-pem" className="text-xs font-medium">
              私钥 PEM（加密存储，不回显明文）
            </label>
            <div>
              <input
                ref={sshFileRef}
                type="file"
                accept=".pem,.key,text/plain"
                className="hidden"
                onChange={(e) => void handleReadFile(e, setSshKeyPem)}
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
            id="modal-ssh-pem"
            rows={6}
            value={sshKeyPem}
            onChange={(e) => setSshKeyPem(e.target.value)}
            placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
            className="park-textarea"
          />
          <div>
            <label htmlFor="modal-ssh-passphrase" className="block mb-1 text-xs font-medium">
              私钥口令（可选）
            </label>
            <input
              id="modal-ssh-passphrase"
              type="password"
              value={sshPassphrase}
              onChange={(e) => setSshPassphrase(e.target.value)}
              placeholder="passphrase"
              autoComplete="new-password"
              className="park-input font-mono-code"
            />
          </div>
        </div>
      </Dialog>

      <Dialog
        open={caModalOpen}
        onOpenChange={setCaModalOpen}
        title="私库 CA 证书"
        footer={
          <div className="flex items-center justify-between w-full gap-2">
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
            <div className="flex items-center gap-2">
              <Button variant="secondary" onClick={() => setCaModalOpen(false)}>
                取消
              </Button>
              <Button
                variant="primary"
                disabled={savingCa || !caPem.trim()}
                onClick={() => void handleSaveCa()}
              >
                {savingCa ? "保存中…" : "保存证书"}
              </Button>
            </div>
          </div>
        }
      >
        <div className="space-y-3" data-testid="registry-ca-secret-card">
          {caFp ? (
            <div className="text-xs font-mono-code" style={{ color: "var(--status-ok-fg)" }}>
              当前已托管 · {caFp}
            </div>
          ) : null}
          <div className="flex items-center justify-between gap-2">
            <label htmlFor="modal-ca-pem" className="text-xs font-medium">
              CA 证书 PEM
            </label>
            <div>
              <input
                ref={caFileRef}
                type="file"
                accept=".crt,.pem,.cer,text/plain"
                className="hidden"
                onChange={(e) => void handleReadFile(e, setCaPem)}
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
            id="modal-ca-pem"
            rows={8}
            value={caPem}
            onChange={(e) => setCaPem(e.target.value)}
            placeholder="-----BEGIN CERTIFICATE-----"
            className="park-textarea"
          />
        </div>
      </Dialog>

      <ConfirmModal
        open={confirmDeleteSsh}
        onOpenChange={setConfirmDeleteSsh}
        title="移除 SSH 私钥"
        consequence={<span>将删除该集群加密存储的 SSH 私钥与私钥口令。</span>}
        confirmLabel="删除"
        cancelLabel="取消"
        danger
        busy={savingSshKey}
        onConfirm={() => void handleDeleteSshKey()}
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
