import { ChevronDown, ChevronRight, Globe2, Plus, Trash2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button } from "../primitives/Button";
import { Drawer } from "../primitives/Drawer";
import { Select, type SelectOption } from "../primitives/Select";
import { Switch } from "../primitives/Switch";

export interface MirrorPair {
  host: string;
  project: string;
}

export interface VarUpdaterProps {
  varsRec: Record<string, unknown>;
  registryRec: Record<string, unknown>;
  updateVarField: (key: string, value: unknown, removeAliases?: readonly string[]) => void;
  updateNestedVarField: (sectionKey: string, key: string, value: unknown) => void;
}

const LRP_OPTIONS: readonly SelectOption[] = [
  { value: "auto", label: "自动" },
  { value: "true", label: "开启" },
  { value: "false", label: "关闭" },
];

const RECLAIM_POLICY_OPTIONS: readonly SelectOption[] = [
  { value: "Delete", label: "Delete" },
  { value: "Retain", label: "Retain" },
];

const COMPACTION_MODE_OPTIONS: readonly SelectOption[] = [
  { value: "periodic", label: "periodic" },
  { value: "revision", label: "revision" },
];

const PUSH_EMPTY_POLICY_OPTIONS: readonly SelectOption[] = [
  { value: "warn_ok", label: "警告放行" },
  { value: "fail", label: "失败中止" },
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

function parseMirrors(raw: unknown): MirrorPair[] {
  if (!Array.isArray(raw)) {
    return [];
  }
  const out: MirrorPair[] = [];
  for (const item of raw) {
    const rec = asRecord(item);
    const host = asString(rec["host"]).trim();
    const project = asString(rec["project"]).trim();
    if (host || project) {
      out.push({ host, project });
    }
  }
  return out;
}

function parseOptionalInt(raw: string): number | undefined {
  const trimmed = raw.trim();
  if (!trimmed) {
    return undefined;
  }
  const num = Number.parseInt(trimmed, 10);
  return Number.isFinite(num) ? num : undefined;
}

interface CommaListInputProps {
  id: string;
  label: string;
  values: string[];
  placeholder: string;
  onCommit: (next: string[]) => void;
}

function CommaListInput({ id, label, values, placeholder, onCommit }: CommaListInputProps) {
  const serialized = values.join(", ");
  const [draft, setDraft] = useState(serialized);
  const [focused, setFocused] = useState(false);

  useEffect(() => {
    if (!focused) {
      setDraft(serialized);
    }
  }, [serialized, focused]);

  return (
    <div>
      <label htmlFor={id} className="block mb-1 text-xs font-medium">
        {label}
      </label>
      <input
        id={id}
        type="text"
        value={draft}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onChange={(e) => {
          setDraft(e.target.value);
          const next = e.target.value
            .split(/[\s,]+/)
            .map((s) => s.trim())
            .filter(Boolean);
          onCommit(next);
        }}
        placeholder={placeholder}
        className="park-input font-mono-code"
      />
    </div>
  );
}

interface TextVarInputProps {
  id: string;
  label: string;
  value: string;
  placeholder: string;
  tabular?: boolean;
  onChange: (next: string | undefined) => void;
}

function TextVarInput({
  id,
  label,
  value,
  placeholder,
  tabular = false,
  onChange,
}: TextVarInputProps) {
  return (
    <div>
      <label htmlFor={id} className="block mb-1 text-xs font-medium truncate">
        {label}
      </label>
      <input
        id={id}
        type="text"
        value={value}
        onChange={(e) => onChange(e.target.value ? e.target.value : undefined)}
        placeholder={placeholder}
        className={`park-input font-mono-code${tabular ? " tabular-nums" : ""}`}
      />
    </div>
  );
}

interface IntVarInputProps {
  id: string;
  label: string;
  value: unknown;
  placeholder: string;
  onChange: (next: number | undefined) => void;
}

function IntVarInput({ id, label, value, placeholder, onChange }: IntVarInputProps) {
  return (
    <div>
      <label htmlFor={id} className="block mb-1 text-xs font-medium truncate">
        {label}
      </label>
      <input
        id={id}
        type="number"
        value={asString(value)}
        onChange={(e) => onChange(parseOptionalInt(e.target.value))}
        placeholder={placeholder}
        className="park-input font-mono-code tabular-nums"
      />
    </div>
  );
}

export interface CiliumNetworkControlsProps {
  varsRec: Record<string, unknown>;
  hasManifestL2Pool: boolean;
  updateVarField: (key: string, value: unknown, removeAliases?: readonly string[]) => void;
}

export function CiliumNetworkControls({
  varsRec,
  hasManifestL2Pool,
  updateVarField,
}: CiliumNetworkControlsProps) {
  const l2Enabled = asBool(varsRec["cilium_l2_announcements"], false);
  const envoyEnabled = asBool(varsRec["cilium_envoy_enabled"], true);
  const hasPoolInput =
    asString(varsRec["cilium_l2_pool_start"]).trim().length > 0 ||
    asString(varsRec["cilium_l2_pool_stop"]).trim().length > 0;

  return (
    <div
      className="pt-3 mt-1 border-t space-y-3"
      style={{ borderColor: "var(--border-subtle)" }}
    >
      <div className="text-xs font-semibold">Cilium 与 L2 公告</div>
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-2.5">
        <Switch
          checked={asBool(varsRec["cilium_kube_proxy_replacement"], false)}
          onChange={(v) => updateVarField("cilium_kube_proxy_replacement", v)}
          label="替代 kube-proxy"
        />
        <Switch
          checked={l2Enabled}
          onChange={(v) => updateVarField("cilium_l2_announcements", v)}
          label="L2 公告"
        />
        <Switch
          checked={asBool(varsRec["cilium_auto_direct_node_routes"], false)}
          onChange={(v) => updateVarField("cilium_auto_direct_node_routes", v)}
          label="直连节点路由"
        />
        <Switch
          checked={asBool(varsRec["cilium_bpf_masquerade"], false)}
          onChange={(v) => updateVarField("cilium_bpf_masquerade", v)}
          label="BPF 伪装"
        />
        <Switch
          checked={asBool(varsRec["cilium_socket_lb"], false)}
          onChange={(v) => updateVarField("cilium_socket_lb", v)}
          label="Socket LB"
        />
        <Switch
          checked={asBool(varsRec["cilium_l2_external_ips"], false)}
          onChange={(v) => updateVarField("cilium_l2_external_ips", v)}
          label="L2 externalIPs"
        />
        <Switch
          checked={envoyEnabled}
          onChange={(v) => updateVarField("cilium_envoy_enabled", v)}
          label="Envoy 代理"
        />
        <Switch
          checked={asBool(varsRec["cilium_envoy_access_log_enabled"], false)}
          disabled={!envoyEnabled}
          onChange={(v) => updateVarField("cilium_envoy_access_log_enabled", v)}
          label="Envoy 访问日志"
        />
        <Switch
          checked={asBool(varsRec["cilium_hubble_enabled"], true)}
          onChange={(v) => updateVarField("cilium_hubble_enabled", v)}
          label="Hubble 可观测"
        />
      </div>

      {l2Enabled ? (
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-1">
          <TextVarInput
            id="studio-l2-start"
            label="LB 起始 IP"
            value={asString(varsRec["cilium_l2_pool_start"])}
            placeholder="192.168.26.34"
            tabular
            onChange={(v) => updateVarField("cilium_l2_pool_start", v)}
          />
          <TextVarInput
            id="studio-l2-stop"
            label="LB 结束 IP"
            value={asString(varsRec["cilium_l2_pool_stop"])}
            placeholder="192.168.26.39"
            tabular
            onChange={(v) => updateVarField("cilium_l2_pool_stop", v)}
          />
          <div className="sm:col-span-2">
            <CommaListInput
              id="studio-l2-ifaces"
              label="公告网卡"
              values={asStringArray(varsRec["cilium_l2_interfaces"])}
              placeholder="^ens18$"
              onCommit={(next) => updateVarField("cilium_l2_interfaces", next)}
            />
          </div>
          {hasManifestL2Pool ? (
            <div
              className="sm:col-span-2 text-[11px]"
              style={{
                color: hasPoolInput ? "var(--status-warn-fg)" : "var(--text-muted)",
              }}
            >
              {hasPoolInput
                ? "检测到清单内已存在 L2 池，请删除重复清单避免地址池重叠。"
                : "当前 L2 池由自定义清单提供。"}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

export interface RegistryMirrorControlsProps extends VarUpdaterProps {
  onOpenMirrorsDrawer: () => void;
}

export function RegistryMirrorControls({
  varsRec,
  registryRec,
  updateVarField,
  updateNestedVarField,
  onOpenMirrorsDrawer,
}: RegistryMirrorControlsProps) {
  const mirrorsCount = useMemo(
    () => parseMirrors(varsRec["public_registry_mirrors"]).length,
    [varsRec],
  );
  const mirrorsEnabled = asBool(varsRec["enable_public_registry_mirrors"], false);

  return (
    <div
      className="pt-3 mt-1 border-t space-y-2.5"
      style={{ borderColor: "var(--border-subtle)" }}
    >
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-semibold">Harbor 与镜像劫持</span>
        <Button
          variant="secondary"
          size="sm"
          icon={<Globe2 size={12} />}
          onClick={onOpenMirrorsDrawer}
          data-testid="manage-registry-mirrors-btn"
        >
          {mirrorsCount > 0 ? `镜像映射 · ${mirrorsCount}` : "镜像映射"}
        </Button>
      </div>
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-2.5">
        <Switch
          checked={asBool(registryRec["harbor_project_public"], true)}
          onChange={(v) => updateNestedVarField("registry", "harbor_project_public", v)}
          label="公开 Harbor 项目"
        />
        <Switch
          checked={mirrorsEnabled}
          onChange={(v) => updateVarField("enable_public_registry_mirrors", v)}
          label="启用镜像劫持"
        />
        <Switch
          checked={asBool(varsRec["auto_create_mirror_projects"], true)}
          disabled={!mirrorsEnabled}
          onChange={(v) => updateVarField("auto_create_mirror_projects", v)}
          label="自动建镜像项目"
        />
        <Switch
          checked={asBool(varsRec["public_registry_mirrors_fallback"], false)}
          disabled={!mirrorsEnabled}
          onChange={(v) => updateVarField("public_registry_mirrors_fallback", v)}
          label="允许回退外网"
        />
      </div>
    </div>
  );
}

export interface RegistryMirrorsDrawerProps extends VarUpdaterProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function RegistryMirrorsDrawer({
  open,
  onOpenChange,
  varsRec,
  registryRec,
  updateVarField,
  updateNestedVarField,
}: RegistryMirrorsDrawerProps) {
  const imageSyncRec = useMemo(() => asRecord(varsRec["image_sync"]), [varsRec]);
  const mirrors = useMemo(
    () => parseMirrors(varsRec["public_registry_mirrors"]),
    [varsRec],
  );
  const [newHost, setNewHost] = useState("");
  const [newProject, setNewProject] = useState("");

  const setMirrors = (next: MirrorPair[]) => {
    updateVarField("public_registry_mirrors", next);
  };

  const handleAddMirror = () => {
    const host = newHost.trim();
    const project = newProject.trim();
    if (!host || !project) {
      return;
    }
    setMirrors([...mirrors, { host, project }]);
    setNewHost("");
    setNewProject("");
  };

  const handleUpdateMirror = (idx: number, patch: Partial<MirrorPair>) => {
    const next = mirrors.map((row, i) => (i === idx ? { ...row, ...patch } : row));
    setMirrors(next);
  };

  const handleRemoveMirror = (idx: number) => {
    setMirrors(mirrors.filter((_, i) => i !== idx));
  };

  return (
    <Drawer
      open={open}
      onOpenChange={onOpenChange}
      title="镜像劫持与同步"
      side="right"
      widthClass="max-w-2xl"
    >
      <div className="space-y-4">
        <div className="park-card p-3.5 space-y-3">
          <div className="text-xs font-semibold">仓库与同步策略</div>
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <TextVarInput
              id="mirror-default-project"
              label="默认兜底项目"
              value={asString(varsRec["public_registry_default_mirror_project"])}
              placeholder="external"
              onChange={(v) => updateVarField("public_registry_default_mirror_project", v)}
            />
            <Select
              label="空匹配推送策略"
              value={asString(registryRec["push_empty_policy"], "warn_ok")}
              options={PUSH_EMPTY_POLICY_OPTIONS}
              onChange={(v) => updateNestedVarField("registry", "push_empty_policy", v)}
            />
            <TextVarInput
              id="sync-platform"
              label="目标平台"
              value={asString(imageSyncRec["platform"])}
              placeholder="linux/amd64"
              onChange={(v) => updateNestedVarField("image_sync", "platform", v)}
            />
            <IntVarInput
              id="sync-retries"
              label="拉取重试次数"
              value={imageSyncRec["retries"]}
              placeholder="3"
              onChange={(v) => updateNestedVarField("image_sync", "retries", v)}
            />
            <IntVarInput
              id="sync-concurrency"
              label="层并发数"
              value={imageSyncRec["layer_concurrency"]}
              placeholder="4"
              onChange={(v) => updateNestedVarField("image_sync", "layer_concurrency", v)}
            />
            <IntVarInput
              id="sync-timeout"
              label="HTTP 超时 (秒)"
              value={imageSyncRec["http_timeout_secs"]}
              placeholder="600"
              onChange={(v) => updateNestedVarField("image_sync", "http_timeout_secs", v)}
            />
          </div>
          <Switch
            checked={asBool(imageSyncRec["insecure"], false)}
            onChange={(v) => updateNestedVarField("image_sync", "insecure", v)}
            label="跳过上游源 TLS 校验"
          />
        </div>

        <div className="park-card p-3.5 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-semibold">
              域名映射表 <span className="tabular-nums font-mono-code">({mirrors.length})</span>
            </span>
          </div>

          <div className="grid grid-cols-[1fr_160px_auto] gap-2 items-end">
            <div>
              <label htmlFor="mirror-new-host" className="block mb-1 text-[11px] font-medium">
                源域名
              </label>
              <input
                id="mirror-new-host"
                type="text"
                value={newHost}
                onChange={(e) => setNewHost(e.target.value)}
                placeholder="docker.io"
                className="park-input font-mono-code"
              />
            </div>
            <div>
              <label htmlFor="mirror-new-project" className="block mb-1 text-[11px] font-medium">
                Harbor 项目
              </label>
              <input
                id="mirror-new-project"
                type="text"
                value={newProject}
                onChange={(e) => setNewProject(e.target.value)}
                placeholder="dockerhub"
                className="park-input font-mono-code"
              />
            </div>
            <Button
              variant="secondary"
              size="sm"
              icon={<Plus size={13} />}
              disabled={!newHost.trim() || !newProject.trim()}
              onClick={handleAddMirror}
            >
              添加
            </Button>
          </div>

          {mirrors.length === 0 ? (
            <div className="text-xs py-4 text-center" style={{ color: "var(--text-muted)" }}>
              暂无映射
            </div>
          ) : (
            <div
              className="divide-y rounded-md border"
              style={{ borderColor: "var(--border-subtle)" }}
            >
              {mirrors.map((row, idx) => (
                <div
                  key={`${idx}-${row.host}`}
                  className="grid grid-cols-[1fr_150px_auto] gap-2 items-center p-2"
                >
                  <input
                    type="text"
                    aria-label={`源域名 ${idx + 1}`}
                    value={row.host}
                    onChange={(e) => handleUpdateMirror(idx, { host: e.target.value })}
                    className="park-input font-mono-code"
                  />
                  <input
                    type="text"
                    aria-label={`Harbor 项目 ${idx + 1}`}
                    value={row.project}
                    onChange={(e) => handleUpdateMirror(idx, { project: e.target.value })}
                    className="park-input font-mono-code"
                  />
                  <Button
                    variant="ghost"
                    size="sm"
                    icon={<Trash2 size={12} />}
                    aria-label={`删除映射 ${row.host}`}
                    onClick={() => handleRemoveMirror(idx)}
                  />
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </Drawer>
  );
}

export function ClusterAdvancedVarsSection({
  varsRec,
  updateVarField,
}: Omit<VarUpdaterProps, "registryRec" | "updateNestedVarField">) {
  const [open, setOpen] = useState(false);

  return (
    <div className="park-card overflow-hidden">
      <button
        type="button"
        onClick={() => setOpen((prev) => !prev)}
        aria-expanded={open}
        data-testid="toggle-advanced-vars-btn"
        className="w-full px-4 py-3 flex items-center justify-between gap-2 text-left cursor-pointer hover:bg-[var(--hover-bg)] transition-colors"
      >
        <div className="flex items-center gap-2 min-w-0">
          {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          <span className="text-xs font-semibold">高级参数</span>
          <span
            className="text-[11px] font-mono-code truncate"
            style={{ color: "var(--text-muted)" }}
          >
            Cilium · DNS · kube-vip · API Server · OpenEBS · etcd · Kubelet · Sysctl · APT
          </span>
        </div>
        <span className="text-[11px] shrink-0" style={{ color: "var(--text-muted)" }}>
          {open ? "收起" : "展开"}
        </span>
      </button>

      {open ? (
        <div
          className="p-4 pt-3 border-t grid grid-cols-1 lg:grid-cols-2 gap-4 items-start"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <div className="space-y-4">
            <div className="rounded-md border p-3.5 space-y-3" style={{ borderColor: "var(--border-subtle)" }}>
              <div className="text-xs font-semibold">Cilium 进阶与 DNS</div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <TextVarInput
                  id="adv-cluster-dns"
                  label="Cluster DNS IP"
                  value={asString(varsRec["cluster_dns_ip"])}
                  placeholder="10.233.64.10"
                  tabular
                  onChange={(v) => updateVarField("cluster_dns_ip", v)}
                />
                <TextVarInput
                  id="adv-cluster-domain"
                  label="集群域名"
                  value={asString(varsRec["cluster_domain"])}
                  placeholder="cluster.local"
                  onChange={(v) => updateVarField("cluster_domain", v)}
                />
                <TextVarInput
                  id="adv-nodelocaldns-ip"
                  label="NodeLocalDNS IP"
                  value={asString(varsRec["nodelocaldns_ip"])}
                  placeholder="169.254.20.10"
                  tabular
                  onChange={(v) => updateVarField("nodelocaldns_ip", v)}
                />
                <IntVarInput
                  id="adv-coredns-replicas"
                  label="CoreDNS 副本 (0=自动)"
                  value={varsRec["coredns_replicas"]}
                  placeholder="0"
                  onChange={(v) => updateVarField("coredns_replicas", v)}
                />
                <TextVarInput
                  id="adv-pool-mask"
                  label="Pod CIDR 掩码"
                  value={asString(varsRec["cluster_pool_mask_size"])}
                  placeholder="24"
                  tabular
                  onChange={(v) => updateVarField("cluster_pool_mask_size", v)}
                />
                <Select
                  label="LocalRedirectPolicy"
                  value={asString(varsRec["cilium_local_redirect_policy"], "auto")}
                  options={LRP_OPTIONS}
                  onChange={(v) => updateVarField("cilium_local_redirect_policy", v)}
                />
                <IntVarInput
                  id="adv-cilium-qps"
                  label="Cilium API QPS"
                  value={varsRec["cilium_k8s_client_qps"]}
                  placeholder="20"
                  onChange={(v) => updateVarField("cilium_k8s_client_qps", v)}
                />
                <IntVarInput
                  id="adv-cilium-burst"
                  label="Cilium API Burst"
                  value={varsRec["cilium_k8s_client_burst"]}
                  placeholder="40"
                  onChange={(v) => updateVarField("cilium_k8s_client_burst", v)}
                />
                <div className="sm:col-span-2">
                  <CommaListInput
                    id="adv-cilium-devices"
                    label="Cilium 网卡"
                    values={asStringArray(varsRec["cilium_devices"])}
                    placeholder="eth0, ens18"
                    onCommit={(next) => updateVarField("cilium_devices", next)}
                  />
                </div>
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-2.5 pt-1">
                <Switch
                  checked={asBool(varsRec["cilium_external_ips"], false)}
                  onChange={(v) => updateVarField("cilium_external_ips", v)}
                  label="Cilium externalIPs"
                />
                <Switch
                  checked={asBool(varsRec["coredns_exclude_control_plane"], false)}
                  onChange={(v) => updateVarField("coredns_exclude_control_plane", v)}
                  label="CoreDNS 排除控制面"
                />
              </div>
            </div>

            <div className="rounded-md border p-3.5 space-y-3" style={{ borderColor: "var(--border-subtle)" }}>
              <div className="text-xs font-semibold">kube-vip 租约与 API Server 安全</div>
              <div className="grid grid-cols-1 sm:grid-cols-4 gap-3">
                <TextVarInput
                  id="adv-kv-lease"
                  label="Lease (s)"
                  value={asString(varsRec["kube_vip_lease_duration"])}
                  placeholder="15"
                  tabular
                  onChange={(v) => updateVarField("kube_vip_lease_duration", v)}
                />
                <TextVarInput
                  id="adv-kv-renew"
                  label="Renew (s)"
                  value={asString(varsRec["kube_vip_renew_deadline"])}
                  placeholder="10"
                  tabular
                  onChange={(v) => updateVarField("kube_vip_renew_deadline", v)}
                />
                <TextVarInput
                  id="adv-kv-retry"
                  label="Retry (s)"
                  value={asString(varsRec["kube_vip_retry_period"])}
                  placeholder="2"
                  tabular
                  onChange={(v) => updateVarField("kube_vip_retry_period", v)}
                />
                <IntVarInput
                  id="adv-kv-hc-port"
                  label="健康端口"
                  value={varsRec["kube_vip_health_check_port"]}
                  placeholder="2113"
                  onChange={(v) => updateVarField("kube_vip_health_check_port", v)}
                />
              </div>
              <div className="pt-1 space-y-2.5">
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-2.5">
                  <Switch
                    checked={asBool(varsRec["apiserver_audit_log_enabled"], false)}
                    onChange={(v) => updateVarField("apiserver_audit_log_enabled", v)}
                    label="审计日志"
                  />
                  <Switch
                    checked={asBool(varsRec["apiserver_encryption_enabled"], false)}
                    onChange={(v) => updateVarField("apiserver_encryption_enabled", v)}
                    label="Secret 静态加密"
                  />
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <TextVarInput
                    id="adv-audit-path"
                    label="审计日志路径"
                    value={asString(varsRec["apiserver_audit_log_path"])}
                    placeholder="/var/log/kubernetes/audit/audit.log"
                    onChange={(v) => updateVarField("apiserver_audit_log_path", v)}
                  />
                  <TextVarInput
                    id="adv-audit-policy"
                    label="审计策略文件"
                    value={asString(varsRec["apiserver_audit_policy_file"])}
                    placeholder="/etc/kubernetes/audit/policy.yaml"
                    onChange={(v) => updateVarField("apiserver_audit_policy_file", v)}
                  />
                  <IntVarInput
                    id="adv-audit-age"
                    label="保留天数"
                    value={varsRec["apiserver_audit_log_maxage"]}
                    placeholder="30"
                    onChange={(v) => updateVarField("apiserver_audit_log_maxage", v)}
                  />
                  <IntVarInput
                    id="adv-audit-backup"
                    label="保留份数"
                    value={varsRec["apiserver_audit_log_maxbackup"]}
                    placeholder="10"
                    onChange={(v) => updateVarField("apiserver_audit_log_maxbackup", v)}
                  />
                  <IntVarInput
                    id="adv-audit-size"
                    label="单文件 MB"
                    value={varsRec["apiserver_audit_log_maxsize"]}
                    placeholder="100"
                    onChange={(v) => updateVarField("apiserver_audit_log_maxsize", v)}
                  />
                  <TextVarInput
                    id="adv-enc-cfg"
                    label="Secret 加密配置"
                    value={asString(varsRec["apiserver_encryption_config_path"])}
                    placeholder="/etc/kubernetes/enc/encryption.yaml"
                    onChange={(v) => updateVarField("apiserver_encryption_config_path", v)}
                  />
                </div>
              </div>
            </div>

            <div className="rounded-md border p-3.5 space-y-3" style={{ borderColor: "var(--border-subtle)" }}>
              <div className="text-xs font-semibold">etcd 与定期快照</div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <TextVarInput
                  id="adv-etcd-quota"
                  label="后端配额 (B)"
                  value={asString(varsRec["etcd_quota_backend_bytes"])}
                  placeholder="4294967296"
                  tabular
                  onChange={(v) => updateVarField("etcd_quota_backend_bytes", v)}
                />
                <Select
                  label="压缩模式"
                  value={asString(varsRec["etcd_auto_compaction_mode"], "periodic")}
                  options={COMPACTION_MODE_OPTIONS}
                  onChange={(v) => updateVarField("etcd_auto_compaction_mode", v)}
                />
                <TextVarInput
                  id="adv-etcd-compact"
                  label="压缩保留"
                  value={asString(varsRec["etcd_auto_compaction_retention"])}
                  placeholder="1h"
                  tabular
                  onChange={(v) => updateVarField("etcd_auto_compaction_retention", v)}
                />
                <TextVarInput
                  id="adv-etcd-nofile"
                  label="LimitNOFILE"
                  value={asString(varsRec["etcd_limit_nofile"])}
                  placeholder="1048576"
                  tabular
                  onChange={(v) => updateVarField("etcd_limit_nofile", v)}
                />
                <TextVarInput
                  id="adv-etcd-snap-interval"
                  label="快照周期"
                  value={asString(varsRec["etcd_snapshot_interval"])}
                  placeholder="6h"
                  tabular
                  onChange={(v) => updateVarField("etcd_snapshot_interval", v)}
                />
                <IntVarInput
                  id="adv-etcd-snap-days"
                  label="保留天数"
                  value={varsRec["etcd_snapshot_retention_days"]}
                  placeholder="7"
                  onChange={(v) => updateVarField("etcd_snapshot_retention_days", v)}
                />
                <div className="sm:col-span-2">
                  <TextVarInput
                    id="adv-etcd-snap-dir"
                    label="快照目录"
                    value={asString(varsRec["etcd_snapshot_dir"])}
                    placeholder="/var/backups/etcd"
                    onChange={(v) => updateVarField("etcd_snapshot_dir", v)}
                  />
                </div>
              </div>
              <Switch
                checked={asBool(varsRec["etcd_snapshot_enabled"], true)}
                onChange={(v) => updateVarField("etcd_snapshot_enabled", v)}
                label="定期快照"
              />
            </div>

            <div className="rounded-md border p-3.5 space-y-3" style={{ borderColor: "var(--border-subtle)" }}>
              <div className="text-xs font-semibold">OpenEBS 存储</div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <Select
                  label="回收策略"
                  value={asString(varsRec["openebs_reclaim_policy"], "Delete")}
                  options={RECLAIM_POLICY_OPTIONS}
                  onChange={(v) => updateVarField("openebs_reclaim_policy", v)}
                />
                <TextVarInput
                  id="adv-openebs-base"
                  label="默认 BasePath"
                  value={asString(varsRec["openebs_base_path"])}
                  placeholder="/var/openebs/local"
                  onChange={(v) => updateVarField("openebs_base_path", v)}
                />
                <TextVarInput
                  id="adv-openebs-hdd-base"
                  label="HDD BasePath"
                  value={asString(varsRec["openebs_hdd_base_path"])}
                  placeholder="/var/openebs/local-hdd"
                  onChange={(v) => updateVarField("openebs_hdd_base_path", v)}
                />
                <TextVarInput
                  id="adv-openebs-hdd-label"
                  label="HDD 节点标签键"
                  value={asString(varsRec["openebs_hdd_node_selector_key"])}
                  placeholder="storage-tier/hdd"
                  onChange={(v) => updateVarField("openebs_hdd_node_selector_key", v)}
                />
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-2.5">
                <Switch
                  checked={asBool(varsRec["openebs_create_retain_sc"], true)}
                  onChange={(v) => updateVarField("openebs_create_retain_sc", v)}
                  label="创建 Retain 类"
                />
                <Switch
                  checked={asBool(varsRec["openebs_hdd_enabled"], false)}
                  onChange={(v) => updateVarField("openebs_hdd_enabled", v)}
                  label="HDD XFS 配额类"
                />
              </div>
            </div>
          </div>

          <div className="space-y-4">
            <div className="rounded-md border p-3.5 space-y-3" style={{ borderColor: "var(--border-subtle)" }}>
              <div className="text-xs font-semibold">Kubelet 资源预留与驱逐</div>
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                <TextVarInput
                  id="adv-sys-cpu"
                  label="System CPU"
                  value={asString(varsRec["kubelet_system_reserved_cpu"])}
                  placeholder="200m"
                  tabular
                  onChange={(v) => updateVarField("kubelet_system_reserved_cpu", v)}
                />
                <TextVarInput
                  id="adv-sys-mem"
                  label="System 内存"
                  value={asString(varsRec["kubelet_system_reserved_memory"])}
                  placeholder="256Mi"
                  tabular
                  onChange={(v) => updateVarField("kubelet_system_reserved_memory", v)}
                />
                <TextVarInput
                  id="adv-sys-disk"
                  label="System 临时盘"
                  value={asString(varsRec["kubelet_system_reserved_ephemeral_storage"])}
                  placeholder="1Gi"
                  tabular
                  onChange={(v) => updateVarField("kubelet_system_reserved_ephemeral_storage", v)}
                />
                <TextVarInput
                  id="adv-kube-cpu"
                  label="Kube CPU"
                  value={asString(varsRec["kubelet_kube_reserved_cpu"])}
                  placeholder="200m"
                  tabular
                  onChange={(v) => updateVarField("kubelet_kube_reserved_cpu", v)}
                />
                <TextVarInput
                  id="adv-kube-mem"
                  label="Kube 内存"
                  value={asString(varsRec["kubelet_kube_reserved_memory"])}
                  placeholder="256Mi"
                  tabular
                  onChange={(v) => updateVarField("kubelet_kube_reserved_memory", v)}
                />
                <TextVarInput
                  id="adv-kube-disk"
                  label="Kube 临时盘"
                  value={asString(varsRec["kubelet_kube_reserved_ephemeral_storage"])}
                  placeholder="1Gi"
                  tabular
                  onChange={(v) => updateVarField("kubelet_kube_reserved_ephemeral_storage", v)}
                />
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <TextVarInput
                  id="adv-evict-mem"
                  label="Hard 内存驱逐"
                  value={asString(varsRec["kubelet_eviction_hard_memory_available"])}
                  placeholder="500Mi"
                  tabular
                  onChange={(v) => updateVarField("kubelet_eviction_hard_memory_available", v)}
                />
                <TextVarInput
                  id="adv-evict-nodefs"
                  label="Hard nodefs"
                  value={asString(varsRec["kubelet_eviction_hard_nodefs_available"])}
                  placeholder="10%"
                  tabular
                  onChange={(v) => updateVarField("kubelet_eviction_hard_nodefs_available", v)}
                />
                <TextVarInput
                  id="adv-evict-inodes"
                  label="Hard inodes"
                  value={asString(varsRec["kubelet_eviction_hard_nodefs_inodes_free"])}
                  placeholder="5%"
                  tabular
                  onChange={(v) => updateVarField("kubelet_eviction_hard_nodefs_inodes_free", v)}
                />
                <TextVarInput
                  id="adv-evict-imagefs"
                  label="Hard imagefs"
                  value={asString(varsRec["kubelet_eviction_hard_imagefs_available"])}
                  placeholder="15%"
                  tabular
                  onChange={(v) => updateVarField("kubelet_eviction_hard_imagefs_available", v)}
                />
                <TextVarInput
                  id="adv-evict-soft-mem"
                  label="Soft 内存驱逐"
                  value={asString(varsRec["kubelet_eviction_soft_memory_available"])}
                  placeholder="1Gi"
                  tabular
                  onChange={(v) => updateVarField("kubelet_eviction_soft_memory_available", v)}
                />
                <TextVarInput
                  id="adv-evict-soft-grace"
                  label="Soft 宽限期"
                  value={asString(varsRec["kubelet_eviction_soft_grace_memory_available"])}
                  placeholder="1m30s"
                  tabular
                  onChange={(v) => updateVarField("kubelet_eviction_soft_grace_memory_available", v)}
                />
                <TextVarInput
                  id="adv-log-size"
                  label="容器日志大小"
                  value={asString(varsRec["kubelet_container_log_max_size"])}
                  placeholder="50Mi"
                  tabular
                  onChange={(v) => updateVarField("kubelet_container_log_max_size", v)}
                />
                <IntVarInput
                  id="adv-log-files"
                  label="日志轮转份数"
                  value={varsRec["kubelet_container_log_max_files"]}
                  placeholder="5"
                  onChange={(v) => updateVarField("kubelet_container_log_max_files", v)}
                />
                <IntVarInput
                  id="adv-pull-parallel"
                  label="并行拉取镜像数"
                  value={varsRec["kubelet_max_parallel_image_pulls"]}
                  placeholder="3"
                  onChange={(v) => updateVarField("kubelet_max_parallel_image_pulls", v)}
                />
              </div>
              <Switch
                checked={asBool(varsRec["kubelet_serialize_image_pulls"], false)}
                onChange={(v) => updateVarField("kubelet_serialize_image_pulls", v)}
                label="串行拉取镜像"
              />
            </div>

            <div className="rounded-md border p-3.5 space-y-3" style={{ borderColor: "var(--border-subtle)" }}>
              <div className="text-xs font-semibold">内核 Sysctl</div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <TextVarInput
                  id="adv-sys-swappiness"
                  label="vm.swappiness"
                  value={asString(varsRec["sysctl_vm_swappiness"])}
                  placeholder="1"
                  tabular
                  onChange={(v) => updateVarField("sysctl_vm_swappiness", v)}
                />
                <TextVarInput
                  id="adv-sys-dirty-bg"
                  label="dirty_background_bytes"
                  value={asString(varsRec["sysctl_vm_dirty_background_bytes"])}
                  placeholder="67108864"
                  tabular
                  onChange={(v) => updateVarField("sysctl_vm_dirty_background_bytes", v)}
                />
                <TextVarInput
                  id="adv-sys-dirty"
                  label="dirty_bytes"
                  value={asString(varsRec["sysctl_vm_dirty_bytes"])}
                  placeholder="268435456"
                  tabular
                  onChange={(v) => updateVarField("sysctl_vm_dirty_bytes", v)}
                />
                <TextVarInput
                  id="adv-sys-somaxconn"
                  label="net.somaxconn"
                  value={asString(varsRec["sysctl_net_somaxconn"])}
                  placeholder="32768"
                  tabular
                  onChange={(v) => updateVarField("sysctl_net_somaxconn", v)}
                />
                <TextVarInput
                  id="adv-sys-conntrack"
                  label="nf_conntrack_max"
                  value={asString(varsRec["sysctl_nf_conntrack_max"])}
                  placeholder="262144"
                  tabular
                  onChange={(v) => updateVarField("sysctl_nf_conntrack_max", v)}
                />
              </div>
            </div>

            <div className="rounded-md border p-3.5 space-y-3" style={{ borderColor: "var(--border-subtle)" }}>
              <div className="text-xs font-semibold">主机与 APT</div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <TextVarInput
                  id="adv-become-user"
                  label="提权目标用户"
                  value={asString(varsRec["ansible_become_user"])}
                  placeholder="root"
                  onChange={(v) => updateVarField("ansible_become_user", v)}
                />
                <CommaListInput
                  id="adv-extra-apt"
                  label="额外 APT 包"
                  values={asStringArray(varsRec["extra_apt_packages"])}
                  placeholder="curl, jq"
                  onCommit={(next) => updateVarField("extra_apt_packages", next)}
                />
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-2.5 pt-1">
                <Switch
                  checked={asBool(varsRec["ansible_ssh_host_key_checking"], false)}
                  onChange={(v) => updateVarField("ansible_ssh_host_key_checking", v)}
                  label="校验 SSH 指纹"
                />
                <Switch
                  checked={asBool(varsRec["sync_login_user_kubeconfig"], false)}
                  onChange={(v) => updateVarField("sync_login_user_kubeconfig", v)}
                  label="同步 kubeconfig"
                />
                <Switch
                  checked={asBool(varsRec["auto_install_apt_deps"], true)}
                  onChange={(v) => updateVarField("auto_install_apt_deps", v)}
                  label="自动安装依赖"
                />
              </div>
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
