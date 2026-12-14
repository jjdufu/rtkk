import {
  Copy,
  Download,
  FolderPlus,
  Layers,
  RefreshCw,
  Search,
  Settings,
  Trash2,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiClientError } from "../lib/api/client";
import {
  deleteHarborArtifact,
  fetchHarborArtifacts,
  fetchHarborProjects,
  fetchHarborRepositories,
  planHarborMirror,
  startHarborMirrorImport,
  syncHarborProjects,
  type HarborArtifactInfo,
  type HarborMirrorPlanResponse,
  type HarborProjectInfo,
  type HarborProjectsResponse,
  type HarborRepositoryInfo,
  type PublicRegistryMirrorItem,
  type TransparentMirrorTarget,
} from "../lib/api/harbor";
import { copyTextToClipboard } from "../lib/clipboard";
import { formatBytes } from "../lib/format";
import { Button } from "./primitives/Button";
import { Checkbox } from "./primitives/Checkbox";
import { ConfirmModal } from "./primitives/ConfirmModal";
import { DataTable, type DataTableColumn } from "./primitives/DataTable";
import { Dialog } from "./primitives/Dialog";
import { Select, type SelectOption } from "./primitives/Select";
import { StateView } from "./primitives/StateView";
import { useToast } from "./primitives/Toast";

export interface HarborPanelProps {
  clusterId: string;
  onJobStarted: (jobId: string) => void;
  onNavigate?: (path: string) => void;
  refreshSignal: number;
}

const PLATFORM_OPTIONS: readonly SelectOption[] = [
  { value: "linux/amd64", label: "linux/amd64" },
  { value: "linux/arm64", label: "linux/arm64" },
];

function formatShortDigest(digest: string): string {
  const clean = digest.startsWith("sha256:") ? digest.slice(7) : digest;
  return clean.length > 12 ? `sha256:${clean.slice(0, 12)}` : digest || "—";
}

function formatIsoShort(iso: string): string {
  if (!iso) {
    return "—";
  }
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) {
    return iso;
  }
  return d.toLocaleString("zh-CN", { hour12: false });
}

export function HarborPanel({
  clusterId,
  onJobStarted,
  onNavigate,
  refreshSignal,
}: HarborPanelProps) {
  const { pushToast } = useToast();

  const [projectsData, setProjectsData] = useState<HarborProjectsResponse | null>(null);
  const [loadingProjects, setLoadingProjects] = useState(true);
  const [projectsError, setProjectsError] = useState<string | null>(null);

  const [rawImagesInput, setRawImagesInput] = useState("");
  const [platform, setPlatform] = useState("linux/amd64");
  const [forceImport, setForceImport] = useState(false);
  const [saveTar, setSaveTar] = useState(false);
  const [insecurePull, setInsecurePull] = useState(false);
  const [appendExtraImages, setAppendExtraImages] = useState(false);
  const [planBusy, setPlanBusy] = useState(false);
  const [importBusy, setImportBusy] = useState(false);
  const [planResult, setPlanResult] = useState<HarborMirrorPlanResponse | null>(null);

  const [selectedProject, setSelectedProject] = useState("");
  const [repoQuery, setRepoQuery] = useState("");
  const [repos, setRepos] = useState<HarborRepositoryInfo[]>([]);
  const [loadingRepos, setLoadingRepos] = useState(false);
  const [selectedRepo, setSelectedRepo] = useState("");
  const [artifacts, setArtifacts] = useState<HarborArtifactInfo[]>([]);
  const [loadingArtifacts, setLoadingArtifacts] = useState(false);

  const [syncBusy, setSyncBusy] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);
  const [newProjectName, setNewProjectName] = useState("");
  const [creatingProject, setCreatingProject] = useState(false);

  const [deleteTarget, setDeleteTarget] = useState<{
    project: string;
    repository: string;
    reference: string;
    label: string;
  } | null>(null);
  const [deleting, setDeleting] = useState(false);

  const loadProjects = useCallback(async () => {
    setLoadingProjects(true);
    setProjectsError(null);
    try {
      const res = await fetchHarborProjects(clusterId);
      setProjectsData(res);
      setSelectedProject((prev) => {
        if (prev && res.projects.some((p) => p.name === prev && p.exists)) {
          return prev;
        }
        return res.projects.find((p) => p.exists)?.name ?? "";
      });
    } catch (err) {
      setProjectsError(
        err instanceof ApiClientError ? `${err.message} (${err.code})` : "Harbor 项目加载失败",
      );
    } finally {
      setLoadingProjects(false);
    }
  }, [clusterId]);

  const loadRepos = useCallback(
    async (project: string, q: string) => {
      if (!project) {
        setRepos([]);
        setSelectedRepo("");
        setArtifacts([]);
        return;
      }
      setLoadingRepos(true);
      try {
        const res = await fetchHarborRepositories(clusterId, project, q);
        setRepos(res.repositories);
        setSelectedRepo((prev) => {
          if (prev && res.repositories.some((r) => r.short_name === prev)) {
            return prev;
          }
          return res.repositories[0]?.short_name ?? "";
        });
      } catch (err) {
        pushToast("error", err instanceof ApiClientError ? err.message : "仓库列表读取失败");
        setRepos([]);
      } finally {
        setLoadingRepos(false);
      }
    },
    [clusterId, pushToast],
  );

  const loadArtifacts = useCallback(
    async (project: string, repoShort: string) => {
      if (!project || !repoShort) {
        setArtifacts([]);
        return;
      }
      setLoadingArtifacts(true);
      try {
        const res = await fetchHarborArtifacts(clusterId, project, repoShort);
        setArtifacts(res.artifacts);
      } catch (err) {
        pushToast("error", err instanceof ApiClientError ? err.message : "标签读取失败");
        setArtifacts([]);
      } finally {
        setLoadingArtifacts(false);
      }
    },
    [clusterId, pushToast],
  );

  useEffect(() => {
    void loadProjects();
  }, [loadProjects, refreshSignal]);

  useEffect(() => {
    if (selectedProject) {
      void loadRepos(selectedProject, repoQuery);
    } else {
      setRepos([]);
      setSelectedRepo("");
      setArtifacts([]);
    }
  }, [selectedProject, repoQuery, loadRepos]);

  useEffect(() => {
    if (selectedProject && selectedRepo) {
      void loadArtifacts(selectedProject, selectedRepo);
    } else {
      setArtifacts([]);
    }
  }, [selectedProject, selectedRepo, loadArtifacts]);

  const handlePlan = async () => {
    if (!rawImagesInput.trim()) {
      pushToast("error", "镜像地址不能为空");
      return;
    }
    setPlanBusy(true);
    try {
      const res = await planHarborMirror(clusterId, [rawImagesInput], true);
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

  const handleImport = async () => {
    if (!rawImagesInput.trim()) {
      pushToast("error", "镜像地址不能为空");
      return;
    }
    setImportBusy(true);
    try {
      const res = await startHarborMirrorImport(clusterId, {
        images: [rawImagesInput],
        platform,
        save_tar: saveTar,
        insecure: insecurePull,
        force: forceImport,
        append_extra_images: appendExtraImages,
      });
      onJobStarted(res.job_id);
      pushToast("info", "镜像导入已启动");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "镜像导入启动失败");
    } finally {
      setImportBusy(false);
    }
  };

  const handleSyncMissingProjects = async () => {
    setSyncBusy(true);
    try {
      const res = await syncHarborProjects(clusterId, [], false);
      pushToast(
        "success",
        `已同步项目（新建 ${res.created.length}，已有 ${res.existing.length}）`,
      );
      await loadProjects();
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "项目同步失败");
    } finally {
      setSyncBusy(false);
    }
  };

  const handleCreateProject = async () => {
    const name = newProjectName.trim();
    if (!name) {
      pushToast("error", "项目名不能为空");
      return;
    }
    setCreatingProject(true);
    try {
      const res = await syncHarborProjects(clusterId, [name], true);
      pushToast(
        res.created.length > 0 ? "success" : "info",
        res.created.length > 0 ? `项目 ${name} 已创建` : `项目 ${name} 已存在`,
      );
      setNewProjectName("");
      setCreateOpen(false);
      await loadProjects();
      setSelectedProject(name);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "项目创建失败");
    } finally {
      setCreatingProject(false);
    }
  };

  const handleConfirmDelete = async () => {
    if (!deleteTarget) {
      return;
    }
    setDeleting(true);
    try {
      await deleteHarborArtifact(
        clusterId,
        deleteTarget.project,
        deleteTarget.repository,
        deleteTarget.reference,
      );
      pushToast("success", `已删除 ${deleteTarget.label}`);
      const { project, repository } = deleteTarget;
      setDeleteTarget(null);
      await loadArtifacts(project, repository);
      await loadProjects();
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "删除失败");
    } finally {
      setDeleting(false);
    }
  };

  const handleCopy = async (text: string) => {
    const ok = await copyTextToClipboard(text);
    pushToast(ok ? "success" : "error", ok ? "已复制" : "复制失败");
  };

  const existingProjectCount = useMemo(
    () => (projectsData?.projects ?? []).filter((p) => p.exists).length,
    [projectsData],
  );
  const missingCount = projectsData?.missing_mirror_projects.length ?? 0;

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
      header: "Harbor 目标",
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
      key: "rule",
      header: "映射规则",
      render: (r) => (
        <span className="park-badge font-mono-code">{r.matched_rule || "—"}</span>
      ),
    },
    {
      key: "status",
      header: "状态",
      render: (r) => (
        <span
          className="park-badge"
          style={{
            borderColor: r.error
              ? "var(--danger)"
              : r.already_exists
                ? "var(--success)"
                : "var(--warning)",
          }}
        >
          {r.error ? "异常" : r.already_exists ? "已存在" : "待导入"}
        </span>
      ),
    },
  ];

  const projectColumns: DataTableColumn<HarborProjectInfo>[] = [
    {
      key: "name",
      header: "项目",
      render: (r) => (
        <button
          type="button"
          disabled={!r.exists}
          onClick={() => setSelectedProject(r.name)}
          className="font-mono-code text-xs font-medium text-left cursor-pointer disabled:opacity-60 hover:underline"
          style={{ color: selectedProject === r.name ? "var(--accent)" : "var(--text)" }}
        >
          {r.name}
        </button>
      ),
    },
    {
      key: "exists",
      header: "状态",
      render: (r) => (
        <span
          className="park-badge"
          style={{ borderColor: r.exists ? "var(--success)" : "var(--warning)" }}
        >
          {r.exists ? "已就绪" : "缺失"}
        </span>
      ),
    },
    {
      key: "repos",
      header: "仓库数",
      align: "right",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{r.repo_count}</span>,
    },
    {
      key: "hosts",
      header: "映射源站",
      render: (r) => (
        <span className="font-mono-code text-[11px] break-all" style={{ color: "var(--text-muted)" }}>
          {r.mapped_hosts.length > 0
            ? r.mapped_hosts.join(", ")
            : r.is_default_fallback
              ? "_default"
              : "—"}
        </span>
      ),
    },
  ];

  const repoColumns: DataTableColumn<HarborRepositoryInfo>[] = [
    {
      key: "short_name",
      header: "仓库路径",
      render: (r) => (
        <button
          type="button"
          onClick={() => setSelectedRepo(r.short_name)}
          className="font-mono-code text-xs font-medium text-left cursor-pointer hover:underline break-all"
          style={{ color: selectedRepo === r.short_name ? "var(--accent)" : "var(--text)" }}
        >
          {r.short_name}
        </button>
      ),
    },
    {
      key: "artifacts",
      header: "制品",
      align: "right",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{r.artifact_count}</span>,
    },
    {
      key: "pulls",
      header: "拉取",
      align: "right",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{r.pull_count}</span>,
    },
  ];

  const artifactColumns: DataTableColumn<HarborArtifactInfo>[] = [
    {
      key: "tags",
      header: "标签 / 摘要",
      render: (r) => (
        <div className="space-y-1">
          <div className="flex flex-wrap gap-1">
            {r.tags.length > 0 ? (
              r.tags.map((t) => (
                <span key={t.name} className="park-badge font-mono-code">
                  {t.name}
                </span>
              ))
            ) : (
              <span className="park-badge font-mono-code">untagged</span>
            )}
          </div>
          <div className="font-mono-code text-[11px] tabular-nums" style={{ color: "var(--text-muted)" }}>
            {formatShortDigest(r.digest)}
          </div>
        </div>
      ),
    },
    {
      key: "size",
      header: "体积",
      align: "right",
      tabularNums: true,
      render: (r) => <span className="font-mono-code text-xs">{formatBytes(r.size)}</span>,
    },
    {
      key: "push_time",
      header: "推送时间",
      tabularNums: true,
      render: (r) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {formatIsoShort(r.push_time)}
        </span>
      ),
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      render: (r) => {
        const regHost = projectsData?.registry_host ?? "";
        const tag = r.tags[0]?.name;
        const fullRef = tag
          ? `${regHost}/${selectedProject}/${selectedRepo}:${tag}`
          : `${regHost}/${selectedProject}/${selectedRepo}@${r.digest}`;
        const deleteRef = tag ?? r.digest;
        return (
          <div className="inline-flex items-center gap-1">
            <Button variant="ghost" size="sm" icon={<Copy size={12} />} onClick={() => void handleCopy(fullRef)}>
              复制
            </Button>
            <Button
              variant="ghost"
              size="sm"
              icon={<Trash2 size={12} />}
              onClick={() =>
                setDeleteTarget({
                  project: selectedProject,
                  repository: selectedRepo,
                  reference: deleteRef,
                  label: `${selectedProject}/${selectedRepo}:${deleteRef}`,
                })
              }
            >
              删除
            </Button>
          </div>
        );
      },
    },
  ];

  const mirrorRuleColumns: DataTableColumn<PublicRegistryMirrorItem>[] = [
    {
      key: "host",
      header: "外部源站",
      render: (r) => <span className="font-mono-code text-xs font-medium">{r.host}</span>,
    },
    {
      key: "project",
      header: "Harbor 项目",
      render: (r) => <span className="park-badge font-mono-code">{r.project}</span>,
    },
    {
      key: "endpoint",
      header: "映射前缀",
      render: (r) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {projectsData?.registry_host || "registry.local"}/v2/{r.project}
        </span>
      ),
    },
  ];

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="secondary"
            size="sm"
            icon={<Layers size={13} />}
            disabled={syncBusy}
            onClick={() => void handleSyncMissingProjects()}
          >
            补建项目
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<FolderPlus size={13} />}
            onClick={() => setCreateOpen(true)}
          >
            新建项目
          </Button>
          {onNavigate ? (
            <Button
              variant="ghost"
              size="sm"
              icon={<Settings size={13} />}
              onClick={() => onNavigate("/studio")}
            >
              映射配置
            </Button>
          ) : null}
        </div>
        <Button
          variant="secondary"
          size="sm"
          icon={<RefreshCw size={13} />}
          disabled={loadingProjects}
          onClick={() => void loadProjects()}
        >
          刷新
        </Button>
      </div>

      <StateView loading={loadingProjects} error={projectsError} onRetry={() => void loadProjects()}>
        {projectsData ? (
          <div className="space-y-4">
            <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
              <div className="park-card p-3.5">
                <div className="text-xs" style={{ color: "var(--text-muted)" }}>
                  私库地址
                </div>
                <div className="mt-1 text-sm font-semibold font-mono-code truncate">
                  {projectsData.registry_host || "—"}
                </div>
              </div>
              <div className="park-card p-3.5">
                <div className="text-xs" style={{ color: "var(--text-muted)" }}>
                  项目状态
                </div>
                <div className="mt-1 text-sm font-semibold tabular-nums font-mono-code">
                  {existingProjectCount} 就绪 · {missingCount} 缺失
                </div>
              </div>
              <div className="park-card p-3.5">
                <div className="text-xs" style={{ color: "var(--text-muted)" }}>
                  兜底项目
                </div>
                <div className="mt-1 text-sm font-semibold font-mono-code">
                  {projectsData.default_fallback_project || "未启用"}
                </div>
              </div>
              <div className="park-card p-3.5">
                <div className="text-xs" style={{ color: "var(--text-muted)" }}>
                  外网回退
                </div>
                <div className="mt-1 text-sm font-semibold">
                  {projectsData.allow_fallback ? "允许" : "禁止"}
                </div>
              </div>
            </div>

            <div className="park-card p-4 space-y-3">
              <div className="text-xs font-semibold">透明镜像导入</div>
              <textarea
                rows={4}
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
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Search size={13} />}
                  disabled={planBusy}
                  onClick={() => void handlePlan()}
                >
                  {planBusy ? "解析中…" : "预检映射"}
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  icon={<Download size={13} />}
                  disabled={importBusy}
                  onClick={() => void handleImport()}
                >
                  {importBusy ? "导入中…" : "导入私库"}
                </Button>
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

            <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
              <div className="lg:col-span-5 space-y-2.5">
                <div className="text-xs font-semibold">Harbor 项目</div>
                <DataTable
                  rows={projectsData.projects}
                  getRowKey={(r) => r.name}
                  columns={projectColumns}
                  emptyText="暂无项目"
                />
              </div>
              <div className="lg:col-span-7 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-xs font-semibold font-mono-code">
                    仓库 · {selectedProject || "—"}
                  </span>
                  <input
                    type="search"
                    value={repoQuery}
                    onChange={(e) => setRepoQuery(e.target.value)}
                    placeholder="nginx"
                    aria-label="筛选仓库"
                    className="park-input w-48"
                  />
                </div>
                <StateView loading={loadingRepos} error={null} skeletonRows={2}>
                  <DataTable
                    rows={repos}
                    getRowKey={(r) => r.short_name}
                    columns={repoColumns}
                    emptyText="暂无仓库"
                  />
                </StateView>
                {selectedRepo ? (
                  <div className="space-y-2">
                    <div className="text-xs font-semibold font-mono-code">
                      标签 · {selectedProject}/{selectedRepo}
                    </div>
                    <StateView loading={loadingArtifacts} error={null} skeletonRows={2}>
                      <DataTable
                        rows={artifacts}
                        getRowKey={(r) => r.digest}
                        columns={artifactColumns}
                        emptyText="暂无标签"
                      />
                    </StateView>
                  </div>
                ) : null}
              </div>
            </div>

            {projectsData.mirrors.length > 0 ? (
              <div className="space-y-2">
                <div className="text-xs font-semibold">透明镜像映射规则</div>
                <DataTable
                  rows={projectsData.mirrors}
                  getRowKey={(r) => `${r.host}:${r.project}`}
                  columns={mirrorRuleColumns}
                  emptyText="暂无映射规则"
                />
              </div>
            ) : null}
          </div>
        ) : null}
      </StateView>

      <Dialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        title="新建项目"
        footer={
          <>
            <Button variant="secondary" disabled={creatingProject} onClick={() => setCreateOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={creatingProject}
              onClick={() => void handleCreateProject()}
            >
              {creatingProject ? "创建中…" : "新建项目"}
            </Button>
          </>
        }
      >
        <div>
          <label htmlFor="harbor-new-project" className="block mb-1 text-xs font-medium">
            项目名
          </label>
          <input
            id="harbor-new-project"
            type="text"
            value={newProjectName}
            onChange={(e) => setNewProjectName(e.target.value)}
            placeholder="dockerhub"
            className="park-input font-mono-code"
          />
        </div>
      </Dialog>

      <ConfirmModal
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) {
            setDeleteTarget(null);
          }
        }}
        title="删除制品"
        consequence={
          <span>
            将从 Harbor 删除{" "}
            <code className="font-mono-code">{deleteTarget?.label ?? ""}</code>。
          </span>
        }
        confirmLabel="删除"
        cancelLabel="取消"
        danger
        busy={deleting}
        onConfirm={() => void handleConfirmDelete()}
      />
    </div>
  );
}
