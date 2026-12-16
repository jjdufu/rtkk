import {
  Activity,
  Download,
  FileUp,
  Layers,
  Lock,
  MoreHorizontal,
  RefreshCw,
  RotateCcw,
  Search,
  Settings2,
  Upload,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import { Button, IconButton } from "../components/primitives/Button";
import { Checkbox } from "../components/primitives/Checkbox";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { Dialog } from "../components/primitives/Dialog";
import { DropdownMenu } from "../components/primitives/DropdownMenu";
import { NoClusterEmptyState } from "../components/primitives/NoClusterEmptyState";
import { PageToolbar } from "../components/primitives/PageToolbar";
import { Select, type SelectOption } from "../components/primitives/Select";
import { StateView } from "../components/primitives/StateView";
import { useToast } from "../components/primitives/Toast";
import { useActiveCluster } from "../hooks/useActiveCluster";
import {
  fetchArtifactsStatus,
  pingRegistry,
  startArtifactsDownload,
  startRegistryPull,
  startRegistryPush,
  uploadArtifactFile,
  type ArtifactsStatusResponse,
  type ArtifactUploadResponse,
  type ImageArtifactItem,
  type RegistryPingResponse,
} from "../lib/api/artifacts";
import { ApiClientError } from "../lib/api/client";
import type { ArtifactUploadCategory, TargetArch } from "../lib/api/enums";
import {
  planHarborMirror,
  startHarborMirrorImport,
  syncHarborProjects,
  type HarborMirrorPlanResponse,
  type TransparentMirrorTarget,
} from "../lib/api/harbor";
import { formatBytes, formatTimestampMs } from "../lib/format";
import { buildClusterPath, buildJobPath } from "../modules/registry";

export interface ArtifactsPageProps {
  mode: "packages" | "images";
  dataDir: string;
  onNavigate: (path: string) => void;
}

interface ComponentRow {
  key: string;
  category: "二进制" | "归档包";
  name: string;
  version: string;
  rel_path: string;
  exists: boolean;
  optional: boolean;
  legacy_path: boolean;
  size_bytes: number;
  modified_ms: number | null;
}

const UPLOAD_CATEGORY_OPTIONS: readonly SelectOption[] = [
  { value: "bin", label: "二进制 (bin)" },
  { value: "tar", label: "归档包 (tar)" },
  { value: "debs", label: "离线依赖 (debs)" },
  { value: "images", label: "镜像包 (images)" },
];

const ARCH_OPTIONS: readonly SelectOption[] = [
  { value: "amd64", label: "amd64" },
  { value: "arm64", label: "arm64" },
];

const BIN_COMPONENT_OPTIONS: readonly SelectOption[] = [
  { value: "kubeadm", label: "kubeadm" },
  { value: "kubelet", label: "kubelet" },
  { value: "kubectl", label: "kubectl" },
  { value: "runc", label: "runc" },
  { value: "helm", label: "helm" },
];

const TAR_COMPONENT_OPTIONS: readonly SelectOption[] = [
  { value: "containerd", label: "containerd" },
  { value: "etcd", label: "etcd" },
  { value: "cni_plugins", label: "cni_plugins" },
  { value: "helm_archive", label: "helm_archive" },
  { value: "cilium_chart", label: "cilium_chart" },
];

const PLATFORM_OPTIONS: readonly SelectOption[] = [
  { value: "linux/amd64", label: "linux/amd64" },
  { value: "linux/arm64", label: "linux/arm64" },
];

export function ArtifactsPage({ mode, dataDir, onNavigate }: ArtifactsPageProps) {
  const { pushToast } = useToast();
  const { activeClusterId } = useActiveCluster();

  const [statusData, setStatusData] = useState<ArtifactsStatusResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [imageQuery, setImageQuery] = useState("");
  const [selectedImages, setSelectedImages] = useState<Set<string>>(new Set());

  const [pingBusy, setPingBusy] = useState(false);
  const [pingResult, setPingResult] = useState<RegistryPingResponse | null>(null);
  const [syncBusy, setSyncBusy] = useState(false);

  const [uploadOpen, setUploadOpen] = useState(false);
  const [uploadCategory, setUploadCategory] = useState<ArtifactUploadCategory>(
    mode === "images" ? "images" : "bin",
  );
  const [uploadArch, setUploadArch] = useState<TargetArch>("amd64");
  const [uploadComponent, setUploadComponent] = useState(mode === "images" ? "" : "kubectl");
  const [uploadVersion, setUploadVersion] = useState("");
  const [uploadTag, setUploadTag] = useState("");
  const [uploadFile, setUploadFile] = useState<File | null>(null);
  const [uploadSha256, setUploadSha256] = useState("");
  const [uploading, setUploading] = useState(false);
  const [lastUpload, setLastUpload] = useState<ArtifactUploadResponse | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const [mirrorOpen, setMirrorOpen] = useState(false);
  const [rawImagesInput, setRawImagesInput] = useState("");
  const [platform, setPlatform] = useState("linux/amd64");
  const [forceImport, setForceImport] = useState(false);
  const [saveTar, setSaveTar] = useState(false);
  const [insecurePull, setInsecurePull] = useState(false);
  const [appendExtraImages, setAppendExtraImages] = useState(false);
  const [planBusy, setPlanBusy] = useState(false);
  const [importBusy, setImportBusy] = useState(false);
  const [planResult, setPlanResult] = useState<HarborMirrorPlanResponse | null>(null);

  const loadStatus = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchArtifactsStatus(
        activeClusterId ? { clusterId: activeClusterId } : undefined,
      );
      setStatusData(res);
      if (res.arch === "arm64" || res.arch === "amd64") {
        setUploadArch(res.arch);
      }
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "制品状态读取失败");
    } finally {
      setLoading(false);
    }
  }, [activeClusterId]);

  useEffect(() => {
    void loadStatus();
    setPingResult(null);
    setSelectedImages(new Set());
  }, [loadStatus]);

  const componentRows = useMemo<ComponentRow[]>(() => {
    if (!statusData) {
      return [];
    }
    const bins: ComponentRow[] = statusData.binaries.map((b) => ({
      key: `bin:${b.name}:${b.rel_path}`,
      category: "二进制",
      name: b.name,
      version: b.version,
      rel_path: b.rel_path,
      exists: b.exists,
      optional: b.optional,
      legacy_path: b.legacy_path,
      size_bytes: b.size_bytes,
      modified_ms: b.modified_ms,
    }));
    const tars: ComponentRow[] = statusData.archives.map((a) => ({
      key: `tar:${a.name}:${a.rel_path}`,
      category: "归档包",
      name: a.name,
      version: a.version,
      rel_path: a.rel_path,
      exists: a.exists,
      optional: a.optional,
      legacy_path: a.legacy_path,
      size_bytes: a.size_bytes,
      modified_ms: a.modified_ms,
    }));
    return [...bins, ...tars];
  }, [statusData]);

  const visibleImages = useMemo<ImageArtifactItem[]>(() => {
    if (!statusData) {
      return [];
    }
    const q = imageQuery.trim().toLowerCase();
    if (!q) {
      return statusData.images;
    }
    return statusData.images.filter(
      (img) =>
        img.name.toLowerCase().includes(q) ||
        img.source.toLowerCase().includes(q) ||
        img.target.toLowerCase().includes(q),
    );
  }, [statusData, imageQuery]);

  const requiredComponents = useMemo(
    () => componentRows.filter((r) => !r.optional),
    [componentRows],
  );
  const componentReadyCount = useMemo(
    () => requiredComponents.filter((r) => r.exists).length,
    [requiredComponents],
  );
  const componentBytes = useMemo(
    () => componentRows.reduce((acc, r) => acc + (r.exists ? r.size_bytes : 0), 0),
    [componentRows],
  );
  const imageBytes = useMemo(
    () => (statusData?.images ?? []).reduce((acc, r) => acc + (r.exists ? r.size_bytes : 0), 0),
    [statusData],
  );

  const canDownload = statusData !== null && statusData.scope === "cluster";

  const launchJob = async (fn: () => Promise<{ job_id: string }>, title: string) => {
    try {
      const res = await fn();
      pushToast("info", `${title}已启动`);
      onNavigate(buildJobPath(res.job_id));
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : `${title}启动失败`);
    }
  };

  const handlePing = async () => {
    if (!activeClusterId) {
      return;
    }
    setPingBusy(true);
    try {
      const res = await pingRegistry(activeClusterId, null);
      setPingResult(res);
      pushToast(res.reachable ? "success" : "error", res.reachable ? "私库可达" : "私库不可达");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "私库探测失败");
    } finally {
      setPingBusy(false);
    }
  };

  const handleSyncProjects = async () => {
    if (!activeClusterId) {
      return;
    }
    setSyncBusy(true);
    try {
      const res = await syncHarborProjects(activeClusterId, [], false);
      pushToast("success", `已同步 Harbor 项目（新建 ${res.created.length}，已有 ${res.existing.length}）`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "补建项目失败");
    } finally {
      setSyncBusy(false);
    }
  };

  const handlePlanMirror = async () => {
    if (!activeClusterId || !rawImagesInput.trim()) {
      pushToast("error", "镜像地址不能为空");
      return;
    }
    setPlanBusy(true);
    try {
      const res = await planHarborMirror(activeClusterId, [rawImagesInput], true);
      setPlanResult(res);
      const errCount = res.plans.filter((p) => p.error).length;
      pushToast(
        errCount > 0 ? "error" : "success",
        errCount > 0 ? `${errCount} 条镜像解析异常` : `已解析 ${res.plans.length} 条映射`,
      );
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "映射解析失败");
    } finally {
      setPlanBusy(false);
    }
  };

  const handleImportMirror = async () => {
    if (!activeClusterId || !rawImagesInput.trim()) {
      pushToast("error", "镜像地址不能为空");
      return;
    }
    setImportBusy(true);
    try {
      const res = await startHarborMirrorImport(activeClusterId, {
        images: [rawImagesInput],
        platform,
        save_tar: saveTar,
        insecure: insecurePull,
        force: forceImport,
        append_extra_images: appendExtraImages,
      });
      setMirrorOpen(false);
      pushToast("info", "透明镜像导入已启动");
      onNavigate(buildJobPath(res.job_id));
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "镜像导入启动失败");
    } finally {
      setImportBusy(false);
    }
  };

  const handleCategoryChange = (next: ArtifactUploadCategory) => {
    setUploadCategory(next);
    if (next === "bin") {
      setUploadComponent("kubectl");
    } else if (next === "tar") {
      setUploadComponent("containerd");
    } else if (next === "images") {
      setUploadComponent("");
    }
  };

  const handleFilePick = (evt: ChangeEvent<HTMLInputElement>) => {
    const f = evt.target.files?.[0] ?? null;
    setUploadFile(f);
    if (!f) {
      return;
    }
    if (f.name === "debian13-deps.tar.gz") {
      setUploadCategory("debs");
    } else if (f.name.endsWith(".tar")) {
      setUploadCategory("images");
      setUploadComponent(f.name.replace(/\.tar$/, ""));
    } else if (f.name.endsWith(".tar.gz") || f.name.endsWith(".tgz")) {
      setUploadCategory("tar");
      if (f.name.includes("containerd")) {
        setUploadComponent("containerd");
      } else if (f.name.includes("etcd")) {
        setUploadComponent("etcd");
      } else if (f.name.includes("cni")) {
        setUploadComponent("cni_plugins");
      } else if (f.name.includes("cilium")) {
        setUploadComponent("cilium_chart");
      } else if (f.name.includes("helm")) {
        setUploadComponent("helm_archive");
      }
    } else {
      setUploadCategory("bin");
      if (BIN_COMPONENT_OPTIONS.some((o) => o.value === f.name)) {
        setUploadComponent(f.name);
      }
    }
  };

  const handleUploadSubmit = async () => {
    if (!uploadFile) {
      pushToast("error", "未指定本地文件");
      return;
    }
    setUploading(true);
    try {
      const res = await uploadArtifactFile({
        category: uploadCategory,
        arch: uploadArch,
        component: uploadCategory === "debs" ? undefined : uploadComponent.trim() || undefined,
        version:
          uploadCategory === "bin" || uploadCategory === "tar"
            ? uploadVersion.trim() || undefined
            : undefined,
        tag: uploadCategory === "images" ? uploadTag.trim() || undefined : undefined,
        file: uploadFile,
        sha256: uploadSha256.trim() || undefined,
      });
      setLastUpload(res);
      setUploadOpen(false);
      setUploadFile(null);
      setUploadSha256("");
      pushToast("success", `已上传 ${res.rel_path}`);
      await loadStatus();
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "上传制品失败");
    } finally {
      setUploading(false);
    }
  };

  const componentColumns: DataTableColumn<ComponentRow>[] = [
    {
      key: "name",
      header: "组件名",
      widthClass: "whitespace-nowrap",
      render: (r) => <span className="font-mono-code font-medium">{r.name}</span>,
    },
    {
      key: "category",
      header: "类别",
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <span className="text-xs" style={{ color: "var(--text-muted)" }}>
          {r.category}
        </span>
      ),
    },
    {
      key: "version",
      header: "版本",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
      render: (r) => <span className="font-mono-code text-xs">{r.version || "—"}</span>,
    },
    {
      key: "path",
      header: "相对路径",
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <span className="font-mono-code text-xs whitespace-nowrap" style={{ color: "var(--text-muted)" }}>
          {r.rel_path}
        </span>
      ),
    },
    {
      key: "exists",
      header: "状态",
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <div className="flex flex-wrap items-center gap-1">
          <span
            className={`park-badge ${
              r.exists ? "park-badge-ok" : r.optional ? "" : "park-badge-warn"
            }`}
          >
            {r.exists ? "已就绪" : r.optional ? "可选项" : "缺失"}
          </span>
          {r.exists && r.legacy_path ? <span className="park-badge">旧路径</span> : null}
        </div>
      ),
    },
    {
      key: "size",
      header: "体积",
      align: "right",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <span className="font-mono-code text-xs">{r.exists ? formatBytes(r.size_bytes) : "—"}</span>
      ),
    },
    {
      key: "mtime",
      header: "修改时间",
      align: "right",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {formatTimestampMs(r.modified_ms)}
        </span>
      ),
    },
  ];

  const imageColumns: DataTableColumn<ImageArtifactItem>[] = [
    {
      key: "name",
      header: "镜像标识",
      widthClass: "whitespace-nowrap",
      render: (r) => <span className="font-mono-code font-medium">{r.name}</span>,
    },
    {
      key: "source",
      header: "上游地址",
      widthClass: "min-w-[220px]",
      render: (r) => (
        <span className="font-mono-code text-xs break-all" style={{ color: "var(--text-muted)" }}>
          {r.source}
        </span>
      ),
    },
    {
      key: "target",
      header: "私库目标",
      widthClass: "min-w-[220px]",
      render: (r) => <span className="font-mono-code text-xs break-all">{r.target}</span>,
    },
    {
      key: "status",
      header: "状态",
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <div className="flex flex-wrap items-center gap-1">
          <span
            className={`park-badge ${
              r.cache_ready ? "park-badge-ok" : r.exists ? "park-badge-warn" : ""
            }`}
          >
            {r.cache_ready ? "已缓存" : r.exists ? "待校验" : "未拉取"}
          </span>
          {r.exists && !r.repo_tags_matched ? <span className="park-badge">重标</span> : null}
          {r.exists && r.legacy_path ? <span className="park-badge">旧路径</span> : null}
        </div>
      ),
    },
    {
      key: "size",
      header: "体积",
      align: "right",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <span className="font-mono-code text-xs">{r.exists ? formatBytes(r.size_bytes) : "—"}</span>
      ),
    },
  ];

  const planColumns: DataTableColumn<TransparentMirrorTarget>[] = [
    {
      key: "source",
      header: "源镜像",
      widthClass: "min-w-[180px]",
      render: (r) => (
        <span className="font-mono-code text-xs break-all">
          {r.normalized_source || r.raw_input}
        </span>
      ),
    },
    {
      key: "target",
      header: "私库目标",
      widthClass: "min-w-[180px]",
      render: (r) =>
        r.error ? (
          <span className="text-xs" style={{ color: "var(--danger)" }}>
            {r.error}
          </span>
        ) : (
          <span className="font-mono-code text-xs break-all font-medium">{r.target_ref}</span>
        ),
    },
    {
      key: "status",
      header: "状态",
      widthClass: "whitespace-nowrap",
      render: (r) => (
        <span
          className={`park-badge ${
            r.error ? "park-badge-err" : r.already_exists ? "park-badge-ok" : "park-badge-warn"
          }`}
        >
          {r.error ? "异常" : r.already_exists ? "已存在" : "待导入"}
        </span>
      ),
    },
  ];

  const selectedImageArray = Array.from(selectedImages);
  const lockText = statusData
    ? statusData.lock.writing
      ? `写入中 · ${statusData.lock.writer_holder ?? ""}`
      : statusData.lock.active_readers > 0
        ? `只读并发 (${statusData.lock.active_readers})`
        : "空闲"
    : "";

  return (
    <div className="space-y-3 w-full min-w-0 flex-1 flex flex-col">
      {statusData?.scope === "cluster" ? (
        <PageToolbar
          left={
            mode === "packages" ? (
              <div
                className="flex flex-wrap items-center gap-2 text-xs min-w-0"
                data-testid="shared-downloads-banner"
              >
                <span className="park-badge font-mono-code">{statusData.arch}</span>
                <span className="font-mono-code tabular-nums">
                  必需 {componentReadyCount}/{requiredComponents.length}
                </span>
                <span className="font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
                  · {formatBytes(componentBytes)}
                </span>
                <span
                  className={`park-badge ${statusData.summary.debs_bundle_ready ? "park-badge-ok" : ""}`}
                >
                  {statusData.summary.debs_bundle_ready ? "Debian 离线包就绪" : "在线 APT"}
                </span>
                <span
                  className="hidden xl:inline font-mono-code truncate"
                  style={{ color: "var(--text-muted)" }}
                >
                  {dataDir}/downloads/
                </span>
                <span
                  className="inline-flex items-center gap-1 font-mono-code tabular-nums"
                  style={{
                    color: statusData.lock.writing ? "var(--status-warn-fg)" : "var(--text-muted)",
                  }}
                >
                  <Lock size={11} />
                  <span>{lockText}</span>
                </span>
                {lastUpload ? (
                  <span className="font-mono-code tabular-nums" style={{ color: "var(--success)" }}>
                    · 已传 {lastUpload.filename}
                  </span>
                ) : null}
              </div>
            ) : (
              <div
                className="flex flex-wrap items-center gap-2 text-xs min-w-0"
                data-testid="shared-downloads-banner"
              >
                <div className="relative w-44 sm:w-56">
                  <Search
                    size={13}
                    className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2"
                    style={{ color: "var(--text-muted)" }}
                  />
                  <input
                    id="artifacts-image-search"
                    name="artifacts_image_search"
                    type="search"
                    value={imageQuery}
                    onChange={(e) => setImageQuery(e.target.value)}
                    placeholder="coredns / cilium"
                    aria-label="筛选镜像"
                    className="park-input w-full h-7 text-xs pl-8"
                  />
                </div>
                <span className="park-badge font-mono-code">{statusData.arch}</span>
                <span className="font-mono-code tabular-nums">
                  已缓存 {statusData.summary.images_ready}/{statusData.summary.images_total}
                </span>
                <span className="font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
                  · {formatBytes(imageBytes)}
                </span>
                {selectedImages.size > 0 ? (
                  <span className="font-mono-code tabular-nums" style={{ color: "var(--xblue)" }}>
                    · 已选 {selectedImages.size}
                  </span>
                ) : null}
                <span
                  className="hidden lg:inline-flex items-center gap-1 font-mono-code tabular-nums"
                  style={{
                    color: statusData.lock.writing ? "var(--status-warn-fg)" : "var(--text-muted)",
                  }}
                >
                  <Lock size={11} />
                  <span>{lockText}</span>
                </span>
              </div>
            )
          }
          right={
            mode === "packages" ? (
              <>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Download size={13} />}
                  disabled={!canDownload || !statusData.target_id}
                  onClick={() =>
                    statusData.target_id &&
                    void launchJob(
                      () =>
                        startArtifactsDownload({
                          cluster_id: statusData.target_id!,
                          scopes: ["binaries", "archives", "charts", "debs"],
                          force: false,
                        }),
                      "拉取制品",
                    )
                  }
                >
                  拉取制品
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  icon={<FileUp size={13} />}
                  onClick={() => {
                    handleCategoryChange("bin");
                    setUploadOpen(true);
                  }}
                >
                  上传制品
                </Button>
                <IconButton size="sm" aria-label="刷新" title="刷新" onClick={() => void loadStatus()}>
                  <RefreshCw size={13} />
                </IconButton>
              </>
            ) : (
              <>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Activity size={13} />}
                  disabled={!activeClusterId || pingBusy}
                  onClick={() => void handlePing()}
                >
                  {pingBusy ? "探测中…" : "探测私库"}
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Download size={13} />}
                  disabled={!activeClusterId || !canDownload}
                  onClick={() =>
                    activeClusterId &&
                    void launchJob(
                      () =>
                        startRegistryPull(activeClusterId, {
                          image_names: selectedImageArray,
                          force: false,
                          insecure: false,
                        }),
                      "拉取镜像",
                    )
                  }
                >
                  {selectedImages.size > 0 ? `拉取镜像 (${selectedImages.size})` : "拉取镜像"}
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  icon={<Upload size={13} />}
                  disabled={!activeClusterId || !canDownload}
                  onClick={() =>
                    activeClusterId &&
                    void launchJob(
                      () => startRegistryPush(activeClusterId, selectedImageArray),
                      "推送私库",
                    )
                  }
                >
                  {selectedImages.size > 0 ? `推送私库 (${selectedImages.size})` : "推送私库"}
                </Button>
                <DropdownMenu
                  trigger={
                    <IconButton size="sm" aria-label="更多镜像操作" title="更多镜像操作">
                      <MoreHorizontal size={14} />
                    </IconButton>
                  }
                  items={[
                    {
                      key: "force-pull",
                      label: "强制重拉镜像",
                      icon: <RotateCcw size={13} />,
                      disabled: !activeClusterId || !canDownload,
                      onSelect: () => {
                        if (activeClusterId) {
                          void launchJob(
                            () =>
                              startRegistryPull(activeClusterId, {
                                image_names: selectedImageArray,
                                force: true,
                                insecure: false,
                              }),
                            "强制重拉",
                          );
                        }
                      },
                    },
                    {
                      key: "sync-projects",
                      label: "补建 Harbor 项目",
                      icon: <Layers size={13} />,
                      disabled: !activeClusterId || syncBusy,
                      onSelect: () => void handleSyncProjects(),
                    },
                    {
                      key: "mirror-import",
                      label: "导入额外镜像",
                      icon: <Download size={13} />,
                      disabled: !activeClusterId,
                      onSelect: () => setMirrorOpen(true),
                    },
                    {
                      key: "upload-tar",
                      label: "上传镜像包",
                      icon: <FileUp size={13} />,
                      dividerBefore: true,
                      onSelect: () => {
                        handleCategoryChange("images");
                        setUploadOpen(true);
                      },
                    },
                  ]}
                />
                <IconButton size="sm" aria-label="刷新" title="刷新" onClick={() => void loadStatus()}>
                  <RefreshCw size={13} />
                </IconButton>
              </>
            )
          }
        />
      ) : null}

      {mode === "images" && pingResult ? (
        <div
          className="park-card px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs"
          style={{
            borderColor: pingResult.reachable
              ? "var(--status-ok-border)"
              : "var(--status-err-border)",
          }}
        >
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="font-semibold">
              {pingResult.reachable ? "私库连通正常" : "私库连接异常"}
            </span>
            <span className="font-mono-code" style={{ color: "var(--text-muted)" }}>
              {pingResult.resolved_scheme || "—"} · {pingResult.auth_mode || "—"} ·{" "}
              {pingResult.is_harbor ? "Harbor v2" : "OCI v2"} · {pingResult.project || "—"} (
              {pingResult.project_exists ? "已存在" : "待创建"})
            </span>
          </div>
          <span className="tabular-nums font-mono-code" style={{ color: "var(--text-muted)" }}>
            {pingResult.latency_ms} ms {pingResult.detail ? `· ${pingResult.detail}` : ""}
          </span>
        </div>
      ) : null}

      <StateView loading={loading} error={error} onRetry={() => void loadStatus()}>
        {statusData?.scope === "empty" ? (
          <NoClusterEmptyState
            testId="artifacts-empty-state"
            description="导入或创建集群后按组件版本盘点与拉取离线制品"
          />
        ) : statusData?.scope === "cluster_unconfigured" ? (
          <div
            className="park-card p-10 flex flex-col items-center justify-center text-center gap-4"
            data-testid="artifacts-unconfigured-state"
          >
            <span
              className="inline-flex h-11 w-11 items-center justify-center rounded-xl"
              style={{ backgroundColor: "var(--muted)", color: "var(--text-muted)" }}
            >
              <Settings2 size={20} />
            </span>
            <div className="space-y-1">
              <div className="text-sm font-semibold">
                集群 {statusData.target_name ?? ""} 尚未配置组件版本
              </div>
              <div className="text-xs" style={{ color: "var(--text-muted)" }}>
                补齐 14 项组件版本后即可盘点与拉取离线缓存
              </div>
            </div>
            {statusData.target_id ? (
              <Button
                variant="primary"
                size="md"
                onClick={() => onNavigate(buildClusterPath(statusData.target_id!, "config"))}
              >
                前往配置
              </Button>
            ) : null}
          </div>
        ) : statusData ? (
          mode === "packages" ? (
            <DataTable
              rows={componentRows}
              getRowKey={(r) => r.key}
              columns={componentColumns}
              emptyText="暂无组件条目"
            />
          ) : (
            <DataTable
              rows={visibleImages}
              getRowKey={(r) => r.name}
              columns={imageColumns}
              selection={{
                selectedKeys: selectedImages,
                onChangeSelectedKeys: setSelectedImages,
              }}
              emptyText="暂无镜像条目"
            />
          )
        ) : null}
      </StateView>

      <Dialog
        open={uploadOpen}
        onOpenChange={setUploadOpen}
        title="上传制品"
        footer={
          <>
            <Button variant="secondary" disabled={uploading} onClick={() => setUploadOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={uploading || !uploadFile}
              onClick={() => void handleUploadSubmit()}
            >
              {uploading ? "上传中…" : "上传制品"}
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Select
              label="制品类别"
              value={uploadCategory}
              options={UPLOAD_CATEGORY_OPTIONS}
              onChange={(v) => handleCategoryChange(v as ArtifactUploadCategory)}
            />
            <Select
              label="目标架构"
              value={uploadArch}
              options={ARCH_OPTIONS}
              onChange={(v) => setUploadArch(v as TargetArch)}
            />
          </div>

          {uploadCategory === "bin" ? (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <Select
                label="组件"
                value={uploadComponent}
                options={BIN_COMPONENT_OPTIONS}
                onChange={setUploadComponent}
              />
              <div>
                <label htmlFor="upload-version" className="block mb-1 text-xs font-medium">
                  版本号
                </label>
                <input
                  id="upload-version"
                  type="text"
                  value={uploadVersion}
                  onChange={(e) => setUploadVersion(e.target.value)}
                  placeholder="v1.37.2"
                  className="park-input font-mono-code tabular-nums"
                />
              </div>
            </div>
          ) : uploadCategory === "tar" ? (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <Select
                label="归档组件"
                value={uploadComponent}
                options={TAR_COMPONENT_OPTIONS}
                onChange={setUploadComponent}
              />
              <div>
                <label htmlFor="upload-version" className="block mb-1 text-xs font-medium">
                  版本号
                </label>
                <input
                  id="upload-version"
                  type="text"
                  value={uploadVersion}
                  onChange={(e) => setUploadVersion(e.target.value)}
                  placeholder="2.4.2"
                  className="park-input font-mono-code tabular-nums"
                />
              </div>
            </div>
          ) : uploadCategory === "images" ? (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div>
                <label htmlFor="upload-img-component" className="block mb-1 text-xs font-medium">
                  镜像标识
                </label>
                <input
                  id="upload-img-component"
                  type="text"
                  value={uploadComponent}
                  onChange={(e) => setUploadComponent(e.target.value)}
                  placeholder="kube-apiserver"
                  className="park-input font-mono-code"
                />
              </div>
              <div>
                <label htmlFor="upload-img-tag" className="block mb-1 text-xs font-medium">
                  标签 / 摘要
                </label>
                <input
                  id="upload-img-tag"
                  type="text"
                  value={uploadTag}
                  onChange={(e) => setUploadTag(e.target.value)}
                  placeholder="v1.37.2"
                  className="park-input font-mono-code tabular-nums"
                />
              </div>
            </div>
          ) : null}

          <div className="space-y-1.5">
            <label className="block text-xs font-medium">本地文件</label>
            <input ref={fileInputRef} type="file" className="hidden" onChange={handleFilePick} />
            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="secondary"
                size="sm"
                icon={<FileUp size={13} />}
                onClick={() => fileInputRef.current?.click()}
              >
                浏览文件
              </Button>
              <span
                className="text-xs font-mono-code tabular-nums truncate"
                style={{ color: "var(--text-muted)" }}
              >
                {uploadFile ? `${uploadFile.name} (${formatBytes(uploadFile.size)})` : "—"}
              </span>
            </div>
          </div>

          <div>
            <label htmlFor="upload-sha256" className="block mb-1 text-xs font-medium">
              SHA256 校验
            </label>
            <input
              id="upload-sha256"
              type="text"
              value={uploadSha256}
              onChange={(e) => setUploadSha256(e.target.value)}
              placeholder="e3b0c44298fc1c149afbf4c8996fb924..."
              className="park-input font-mono-code"
            />
          </div>
        </div>
      </Dialog>

      <Dialog
        open={mirrorOpen}
        onOpenChange={setMirrorOpen}
        title="导入额外镜像至私库"
        maxWidthClass="max-w-2xl"
        footer={
          <>
            <Button
              variant="secondary"
              disabled={planBusy || importBusy}
              onClick={() => setMirrorOpen(false)}
            >
              取消
            </Button>
            <Button
              variant="secondary"
              disabled={planBusy}
              icon={<Search size={13} />}
              onClick={() => void handlePlanMirror()}
            >
              {planBusy ? "解析中…" : "预检映射"}
            </Button>
            <Button
              variant="primary"
              disabled={importBusy}
              icon={<Download size={13} />}
              onClick={() => void handleImportMirror()}
            >
              {importBusy ? "导入中…" : "开始导入"}
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div>
            <label htmlFor="mirror-raw-images" className="block mb-1 text-xs font-medium">
              镜像列表
            </label>
            <textarea
              id="mirror-raw-images"
              rows={5}
              value={rawImagesInput}
              onChange={(e) => setRawImagesInput(e.target.value)}
              placeholder={"nginx:1.27\nregistry.k8s.io/ingress-nginx/controller:v1.12.1"}
              className="park-textarea font-mono-code"
            />
          </div>
          <div className="space-y-3">
            <div className="w-full sm:w-48">
              <Select
                label="目标平台"
                value={platform}
                onChange={setPlatform}
                options={PLATFORM_OPTIONS}
              />
            </div>
            <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
              <Checkbox checked={forceImport} onChange={setForceImport} label="覆盖已有" />
              <Checkbox checked={saveTar} onChange={setSaveTar} label="保留归档" />
              <Checkbox checked={insecurePull} onChange={setInsecurePull} label="跳过 TLS" />
              <Checkbox
                checked={appendExtraImages}
                onChange={setAppendExtraImages}
                label="追加清单"
              />
            </div>
          </div>
          {planResult ? (
            <DataTable
              rows={planResult.plans}
              getRowKey={(r) => `${r.raw_input}:${r.target_ref}`}
              columns={planColumns}
              emptyText="无映射结果"
            />
          ) : null}
        </div>
      </Dialog>
    </div>
  );
}
