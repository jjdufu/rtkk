import {
  Activity,
  Download,
  FileUp,
  FolderArchive,
  HardDrive,
  Layers,
  Lock,
  MoreHorizontal,
  Package,
  RefreshCw,
  RotateCcw,
  Search,
  Upload,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import { Button, IconButton } from "../components/primitives/Button";
import { Checkbox } from "../components/primitives/Checkbox";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { Dialog } from "../components/primitives/Dialog";
import { DropdownMenu } from "../components/primitives/DropdownMenu";
import { PageToolbar } from "../components/primitives/PageToolbar";
import { Select, type SelectOption } from "../components/primitives/Select";
import { StateView } from "../components/primitives/StateView";
import { Tabs } from "../components/primitives/Tabs";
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
import type { ArtifactUploadCategory } from "../lib/api/enums";
import {
  planHarborMirror,
  startHarborMirrorImport,
  syncHarborProjects,
  type HarborMirrorPlanResponse,
  type TransparentMirrorTarget,
} from "../lib/api/harbor";
import { formatBytes, formatTimestampMs } from "../lib/format";
import { buildJobPath } from "../modules/registry";

export interface ArtifactsPageProps {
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
  size_bytes: number;
  modified_ms: number | null;
}

const UPLOAD_CATEGORY_OPTIONS: readonly SelectOption[] = [
  { value: "bin", label: "二进制 (downloads/bin)" },
  { value: "tar", label: "归档包 (downloads/tar)" },
  { value: "images", label: "镜像包 (downloads/images)" },
];

const PLATFORM_OPTIONS: readonly SelectOption[] = [
  { value: "linux/amd64", label: "linux/amd64" },
  { value: "linux/arm64", label: "linux/arm64" },
];

export function ArtifactsPage({ dataDir, onNavigate }: ArtifactsPageProps) {
  const { pushToast } = useToast();
  const { clusters } = useActiveCluster();

  const [targetClusterId, setTargetClusterId] = useState<string>("");
  const [statusData, setStatusData] = useState<ArtifactsStatusResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [activeTab, setActiveTab] = useState("components");
  const [imageQuery, setImageQuery] = useState("");
  const [selectedImages, setSelectedImages] = useState<Set<string>>(new Set());

  const [pingBusy, setPingBusy] = useState(false);
  const [pingResult, setPingResult] = useState<RegistryPingResponse | null>(null);
  const [syncBusy, setSyncBusy] = useState(false);

  const [uploadOpen, setUploadOpen] = useState(false);
  const [uploadCategory, setUploadCategory] = useState<ArtifactUploadCategory>("tar");
  const [uploadFile, setUploadFile] = useState<File | null>(null);
  const [uploadFilename, setUploadFilename] = useState("");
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

  useEffect(() => {
    setTargetClusterId((prev) => {
      if (prev && clusters.some((c) => c.id === prev)) {
        return prev;
      }
      return clusters[0]?.id ?? "";
    });
  }, [clusters]);

  const clusterOptions = useMemo<SelectOption[]>(
    () => clusters.map((c) => ({ value: c.id, label: c.name })),
    [clusters],
  );

  const loadStatus = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchArtifactsStatus(targetClusterId || undefined);
      setStatusData(res);
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "制品状态读取失败");
    } finally {
      setLoading(false);
    }
  }, [targetClusterId]);

  useEffect(() => {
    void loadStatus();
    setPingResult(null);
  }, [loadStatus]);

  const componentRows = useMemo<ComponentRow[]>(() => {
    if (!statusData) {
      return [];
    }
    const bins: ComponentRow[] = statusData.binaries.map((b) => ({
      key: `bin:${b.rel_path}`,
      category: "二进制",
      name: b.name,
      version: b.version,
      rel_path: b.rel_path,
      exists: b.exists,
      optional: b.optional,
      size_bytes: b.size_bytes,
      modified_ms: b.modified_ms,
    }));
    const tars: ComponentRow[] = statusData.archives.map((a) => ({
      key: `tar:${a.rel_path}`,
      category: "归档包",
      name: a.name,
      version: a.version,
      rel_path: a.rel_path,
      exists: a.exists,
      optional: a.optional,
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

  const componentReadyCount = useMemo(
    () => componentRows.filter((r) => r.exists).length,
    [componentRows],
  );
  const componentBytes = useMemo(
    () => componentRows.reduce((acc, r) => acc + (r.exists ? r.size_bytes : 0), 0),
    [componentRows],
  );
  const imageBytes = useMemo(
    () => (statusData?.images ?? []).reduce((acc, r) => acc + (r.exists ? r.size_bytes : 0), 0),
    [statusData],
  );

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
    if (!targetClusterId) {
      return;
    }
    setPingBusy(true);
    try {
      const res = await pingRegistry(targetClusterId, null);
      setPingResult(res);
      pushToast(res.reachable ? "success" : "error", res.reachable ? "私库可达" : "私库不可达");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "私库探测失败");
    } finally {
      setPingBusy(false);
    }
  };

  const handleSyncProjects = async () => {
    if (!targetClusterId) {
      return;
    }
    setSyncBusy(true);
    try {
      const res = await syncHarborProjects(targetClusterId, [], false);
      pushToast("success", `已同步 Harbor 项目（新建 ${res.created.length}，已有 ${res.existing.length}）`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "补建项目失败");
    } finally {
      setSyncBusy(false);
    }
  };

  const handlePlanMirror = async () => {
    if (!targetClusterId || !rawImagesInput.trim()) {
      pushToast("error", "镜像地址不能为空");
      return;
    }
    setPlanBusy(true);
    try {
      const res = await planHarborMirror(targetClusterId, [rawImagesInput], true);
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
    if (!targetClusterId || !rawImagesInput.trim()) {
      pushToast("error", "镜像地址不能为空");
      return;
    }
    setImportBusy(true);
    try {
      const res = await startHarborMirrorImport(targetClusterId, {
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

  const handleFilePick = (evt: ChangeEvent<HTMLInputElement>) => {
    const f = evt.target.files?.[0] ?? null;
    setUploadFile(f);
    if (f) {
      setUploadFilename(f.name);
      if (f.name.endsWith(".tar")) {
        setUploadCategory("images");
      } else if (f.name.endsWith(".tar.gz") || f.name.endsWith(".tgz")) {
        setUploadCategory("tar");
      } else {
        setUploadCategory("bin");
      }
    }
  };

  const handleUploadSubmit = async () => {
    if (!uploadFile) {
      pushToast("error", "未指定本地文件");
      return;
    }
    const targetName = uploadFilename.trim() || uploadFile.name;
    setUploading(true);
    try {
      const res = await uploadArtifactFile({
        category: uploadCategory,
        filename: targetName,
        file: uploadFile,
        sha256: uploadSha256.trim() || undefined,
      });
      setLastUpload(res);
      setUploadOpen(false);
      setUploadFile(null);
      setUploadFilename("");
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
      render: (r) => <span className="font-mono-code font-medium">{r.name}</span>,
    },
    {
      key: "category",
      header: "类别",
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
      render: (r) => <span className="font-mono-code text-xs">{r.version || "—"}</span>,
    },
    {
      key: "path",
      header: "相对路径",
      render: (r) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {r.rel_path}
        </span>
      ),
    },
    {
      key: "exists",
      header: "状态",
      render: (r) => (
        <span
          className={`park-badge ${
            r.exists ? "park-badge-ok" : r.optional ? "" : "park-badge-warn"
          }`}
        >
          {r.exists ? "已就绪" : r.optional ? "可选项" : "缺失"}
        </span>
      ),
    },
    {
      key: "size",
      header: "体积",
      align: "right",
      tabularNums: true,
      render: (r) => (
        <span className="font-mono-code text-xs">{r.exists ? formatBytes(r.size_bytes) : "—"}</span>
      ),
    },
    {
      key: "mtime",
      header: "修改时间",
      align: "right",
      tabularNums: true,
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
      render: (r) => <span className="font-mono-code font-medium">{r.name}</span>,
    },
    {
      key: "source",
      header: "上游地址",
      render: (r) => (
        <span className="font-mono-code text-xs break-all" style={{ color: "var(--text-muted)" }}>
          {r.source}
        </span>
      ),
    },
    {
      key: "target",
      header: "私库目标",
      render: (r) => <span className="font-mono-code text-xs break-all">{r.target}</span>,
    },
    {
      key: "status",
      header: "状态",
      render: (r) => (
        <div className="flex flex-wrap items-center gap-1">
          <span className={`park-badge ${r.exists ? "park-badge-ok" : "park-badge-warn"}`}>
            {r.exists ? "已缓存" : "未拉取"}
          </span>
          {r.exists && !r.repo_tags_matched ? <span className="park-badge">重标</span> : null}
        </div>
      ),
    },
    {
      key: "size",
      header: "体积",
      align: "right",
      tabularNums: true,
      render: (r) => (
        <span className="font-mono-code text-xs">{r.exists ? formatBytes(r.size_bytes) : "—"}</span>
      ),
    },
  ];

  const planColumns: DataTableColumn<TransparentMirrorTarget>[] = [
    {
      key: "source",
      header: "源镜像",
      render: (r) => (
        <span className="font-mono-code text-xs break-all">
          {r.normalized_source || r.raw_input}
        </span>
      ),
    },
    {
      key: "target",
      header: "私库目标",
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
    <div className="space-y-4 w-full min-w-0 flex-1 flex flex-col">
      <PageToolbar
        left={
          <div
            className="flex flex-wrap items-center gap-2.5 text-xs min-w-0"
            data-testid="shared-downloads-banner"
          >
            <span className="font-mono-code truncate" style={{ color: "var(--text-muted)" }}>
              {dataDir}/downloads/
            </span>
            {statusData ? (
              <span
                className="inline-flex items-center gap-1 font-mono-code tabular-nums"
                style={{
                  color: statusData.lock.writing ? "var(--status-warn-fg)" : "var(--text-muted)",
                }}
              >
                <Lock size={11} />
                <span>{lockText}</span>
              </span>
            ) : null}
            {lastUpload ? (
              <span className="font-mono-code tabular-nums" style={{ color: "var(--success)" }}>
                · 已传 {lastUpload.filename} ({formatBytes(lastUpload.size_bytes)})
              </span>
            ) : null}
          </div>
        }
        right={
          <>
            {activeTab === "components" ? (
              <>
                <Button
                  variant="secondary"
                  size="md"
                  icon={<Download size={13} />}
                  onClick={() =>
                    void launchJob(
                      () =>
                        startArtifactsDownload({
                          cluster_id: targetClusterId || undefined,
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
                  size="md"
                  icon={<FileUp size={13} />}
                  onClick={() => setUploadOpen(true)}
                >
                  上传制品
                </Button>
              </>
            ) : (
              <>
                <Button
                  variant="secondary"
                  size="md"
                  icon={<Activity size={13} />}
                  disabled={!targetClusterId || pingBusy}
                  onClick={() => void handlePing()}
                >
                  {pingBusy ? "探测中…" : "探测私库"}
                </Button>
                <Button
                  variant="secondary"
                  size="md"
                  icon={<Download size={13} />}
                  disabled={!targetClusterId}
                  onClick={() =>
                    targetClusterId &&
                    void launchJob(
                      () =>
                        startRegistryPull(targetClusterId, {
                          image_names: selectedImageArray,
                          force: false,
                          insecure: true,
                        }),
                      "拉取镜像",
                    )
                  }
                >
                  拉取镜像
                </Button>
                <Button
                  variant="primary"
                  size="md"
                  icon={<Upload size={13} />}
                  disabled={!targetClusterId}
                  onClick={() =>
                    targetClusterId &&
                    void launchJob(
                      () => startRegistryPush(targetClusterId, selectedImageArray),
                      "推送私库",
                    )
                  }
                >
                  推送私库
                </Button>
                <DropdownMenu
                  trigger={
                    <IconButton
                      size="md"
                      aria-label="更多镜像操作"
                      title="更多镜像操作"
                    >
                      <MoreHorizontal size={15} />
                    </IconButton>
                  }
                  items={[
                    {
                      key: "force-pull",
                      label: "强制重拉镜像",
                      icon: <RotateCcw size={13} />,
                      disabled: !targetClusterId,
                      onSelect: () => {
                        if (targetClusterId) {
                          void launchJob(
                            () =>
                              startRegistryPull(targetClusterId, {
                                image_names: selectedImageArray,
                                force: true,
                                insecure: true,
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
                      disabled: !targetClusterId || syncBusy,
                      onSelect: () => void handleSyncProjects(),
                    },
                    {
                      key: "mirror-import",
                      label: "导入额外镜像",
                      icon: <Download size={13} />,
                      disabled: !targetClusterId,
                      onSelect: () => setMirrorOpen(true),
                    },
                    {
                      key: "upload-tar",
                      label: "上传镜像包",
                      icon: <FileUp size={13} />,
                      dividerBefore: true,
                      onSelect: () => {
                        setUploadCategory("images");
                        setUploadOpen(true);
                      },
                    },
                  ]}
                />
              </>
            )}
            <IconButton
              size="md"
              aria-label="刷新"
              title="刷新"
              onClick={() => void loadStatus()}
            >
              <RefreshCw size={14} />
            </IconButton>
          </>
        }
      />

      {pingResult ? (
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
        {statusData ? (
          <div className="space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
              <div className="park-card p-3.5 flex flex-col justify-between gap-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    安装包缓存
                  </span>
                  <span
                    className="inline-flex h-6 w-6 items-center justify-center rounded-md"
                    style={{ backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }}
                  >
                    <Package size={13} />
                  </span>
                </div>
                <div className="text-lg font-semibold tabular-nums font-mono-code">
                  {componentReadyCount} / {componentRows.length}
                </div>
                <div
                  className="text-[11px] font-mono-code tabular-nums"
                  style={{ color: "var(--text-muted)" }}
                >
                  已缓存 {formatBytes(componentBytes)}
                </div>
              </div>

              <div className="park-card p-3.5 flex flex-col justify-between gap-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    Debian 13 离线依赖
                  </span>
                  <span
                    className="inline-flex h-6 w-6 items-center justify-center rounded-md"
                    style={{ backgroundColor: "var(--muted)", color: "var(--text-muted)" }}
                  >
                    <FolderArchive size={13} />
                  </span>
                </div>
                <div className="text-lg font-semibold">
                  {statusData.summary.debs_bundle_ready ? "离线包就绪" : "在线 APT"}
                </div>
                <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  {statusData.summary.debs_bundle_ready
                    ? "支持无网节点安装"
                    : "可上传 debian13-deps.tar.gz"}
                </div>
              </div>

              <div className="park-card p-3.5 flex flex-col justify-between gap-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    容器镜像缓存
                  </span>
                  <span
                    className="inline-flex h-6 w-6 items-center justify-center rounded-md"
                    style={{ backgroundColor: "var(--muted)", color: "var(--text-muted)" }}
                  >
                    <HardDrive size={13} />
                  </span>
                </div>
                <div className="text-lg font-semibold tabular-nums font-mono-code">
                  {statusData.summary.images_ready} / {statusData.summary.images_total}
                </div>
                <div
                  className="text-[11px] font-mono-code tabular-nums"
                  style={{ color: "var(--text-muted)" }}
                >
                  已缓存 {formatBytes(imageBytes)}
                </div>
              </div>
            </div>

            <Tabs
              value={activeTab}
              onChange={setActiveTab}
              items={[
                {
                  value: "components",
                  label: "安装包缓存",
                  badge: componentRows.length,
                  content: (
                    <DataTable
                      rows={componentRows}
                      getRowKey={(r) => r.key}
                      columns={componentColumns}
                      emptyText="暂无组件条目"
                    />
                  ),
                },
                {
                  value: "images",
                  label: "镜像与私库",
                  badge: statusData.images.length,
                  content: (
                    <div className="space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-2">
                          <input
                            type="search"
                            value={imageQuery}
                            onChange={(e) => setImageQuery(e.target.value)}
                            placeholder="coredns / cilium"
                            aria-label="筛选镜像"
                            className="park-input w-56"
                          />
                          {clusterOptions.length > 0 ? (
                            <div className="w-48">
                              <Select
                                ariaLabel="目标集群私库"
                                value={targetClusterId}
                                options={clusterOptions}
                                placeholder="选择目标集群"
                                onChange={setTargetClusterId}
                              />
                            </div>
                          ) : null}
                        </div>
                        <span className="text-xs tabular-nums" style={{ color: "var(--text-muted)" }}>
                          {!targetClusterId
                            ? "创建集群并配置私库后可推送镜像"
                            : selectedImages.size > 0
                              ? `已勾选 ${selectedImages.size} 项`
                              : `全量 ${statusData.images.length} 项`}
                        </span>
                      </div>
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
                    </div>
                  ),
                },
              ]}
            />
          </div>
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
          <Select
            label="目标目录"
            value={uploadCategory}
            options={UPLOAD_CATEGORY_OPTIONS}
            onChange={(v) => setUploadCategory(v as ArtifactUploadCategory)}
          />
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
            <label htmlFor="upload-filename" className="block mb-1 text-xs font-medium">
              目标文件名
            </label>
            <input
              id="upload-filename"
              type="text"
              value={uploadFilename}
              onChange={(e) => setUploadFilename(e.target.value)}
              placeholder="debian13-deps.tar.gz"
              className="park-input font-mono-code"
            />
          </div>
          <div>
            <label htmlFor="upload-sha256" className="block mb-1 text-xs font-medium">
              SHA256 校验（可选）
            </label>
            <input
              id="upload-sha256"
              type="text"
              value={uploadSha256}
              onChange={(e) => setUploadSha256(e.target.value)}
              placeholder="64 位十六进制摘要"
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
          <textarea
            rows={5}
            value={rawImagesInput}
            onChange={(e) => setRawImagesInput(e.target.value)}
            placeholder={"nginx:1.27\nregistry.k8s.io/ingress-nginx/controller:v1.12.1"}
            className="park-textarea font-mono-code"
          />
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-3 items-end">
            <Select
              label="目标平台"
              value={platform}
              onChange={setPlatform}
              options={PLATFORM_OPTIONS}
            />
            <Checkbox checked={forceImport} onChange={setForceImport} label="覆盖已有" />
            <Checkbox checked={saveTar} onChange={setSaveTar} label="保留归档" />
            <Checkbox checked={insecurePull} onChange={setInsecurePull} label="跳过 TLS" />
            <Checkbox
              checked={appendExtraImages}
              onChange={setAppendExtraImages}
              label="追加清单"
            />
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
