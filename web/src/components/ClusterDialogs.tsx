import { FileUp } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { ApiClientError } from "../lib/api/client";
import {
  cloneCluster,
  createCluster,
  deleteCluster,
  importClusterYaml,
} from "../lib/api/clusters";
import type { ClusterPreset } from "../lib/api/enums";
import { Button } from "./primitives/Button";
import { ConfirmModal } from "./primitives/ConfirmModal";
import { Dialog } from "./primitives/Dialog";
import { Select, type SelectOption } from "./primitives/Select";
import { Switch } from "./primitives/Switch";
import { useToast } from "./primitives/Toast";

const PRESET_OPTIONS: readonly SelectOption[] = [
  { value: "blank", label: "空白集群 (blank)" },
  { value: "single", label: "单节点体验 (single)" },
  { value: "ha3", label: "三节点高可用 (ha3)" },
];

export interface ClusterDialogsProps {
  onClusterCreatedOrImported?: (clusterId: string) => void;
  onClusterDeleted?: (clusterId: string) => void;
}

export function ClusterDialogs({
  onClusterCreatedOrImported,
  onClusterDeleted,
}: ClusterDialogsProps = {}) {
  const {
    clusters,
    refreshClusters,
    createModalOpen,
    setCreateModalOpen,
    importModalOpen,
    setImportModalOpen,
    cloneTarget,
    setCloneTarget,
    deleteTarget,
    setDeleteTarget,
  } = useActiveCluster();
  const { pushToast } = useToast();

  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newPreset, setNewPreset] = useState<ClusterPreset>("blank");
  const [versionSource, setVersionSource] = useState<string>("recommended");
  const [creating, setCreating] = useState(false);

  const [importName, setImportName] = useState("");
  const [importYaml, setImportYaml] = useState("");
  const [importing, setImporting] = useState(false);
  const yamlFileInputRef = useRef<HTMLInputElement | null>(null);

  const [cloneName, setCloneName] = useState("");
  const [cloneDesc, setCloneDesc] = useState("");
  const [copySecrets, setCopySecrets] = useState(false);
  const [cloning, setCloning] = useState(false);

  const [deleting, setDeleting] = useState(false);

  const versionSourceOptions = useMemo<SelectOption[]>(
    () => [
      { value: "recommended", label: "推荐版本预设 (v1.37.2)" },
      { value: "blank", label: "空白（稍后填写）" },
      ...clusters.map((c) => ({
        value: `copy:${c.id}`,
        label: `复制集群 · ${c.name}`,
      })),
    ],
    [clusters],
  );

  useEffect(() => {
    if (cloneTarget) {
      setCloneName(`${cloneTarget.name}-copy`);
      setCloneDesc(cloneTarget.description);
      setCopySecrets(false);
    }
  }, [cloneTarget]);

  const handleCreate = async () => {
    const trimmed = newName.trim();
    if (!trimmed) {
      pushToast("error", "集群名称不能为空");
      return;
    }
    setCreating(true);
    try {
      const copyClusterId = versionSource.startsWith("copy:") ? versionSource.slice(5) : undefined;
      const created = await createCluster({
        name: trimmed,
        description: newDesc.trim() || undefined,
        preset: newPreset,
        fill_recommended_versions: versionSource === "recommended",
        copy_versions_from_cluster_id: copyClusterId,
      });
      setCreateModalOpen(false);
      setNewName("");
      setNewDesc("");
      setNewPreset("blank");
      setVersionSource("recommended");
      await refreshClusters(created.id);
      pushToast("success", `已创建集群 ${created.name}`);
      onClusterCreatedOrImported?.(created.id);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "创建集群失败");
    } finally {
      setCreating(false);
    }
  };

  const handleYamlFileChange = async (evt: ChangeEvent<HTMLInputElement>) => {
    const file = evt.target.files?.[0];
    if (!file) {
      return;
    }
    try {
      const text = await file.text();
      setImportYaml(text);
      if (!importName.trim()) {
        const stem = file.name.replace(/\.(ya?ml)$/i, "");
        if (stem && stem !== "inventory") {
          setImportName(stem);
        }
      }
    } catch {
      pushToast("error", "文件读取失败");
    } finally {
      evt.target.value = "";
    }
  };

  const handleImport = async () => {
    if (!importYaml.trim()) {
      pushToast("error", "YAML 内容不能为空");
      return;
    }
    setImporting(true);
    try {
      const created = await importClusterYaml(importYaml, {
        name: importName.trim() || undefined,
      });
      setImportModalOpen(false);
      setImportName("");
      setImportYaml("");
      await refreshClusters(created.id);
      pushToast("success", `已导入集群 ${created.name}`);
      onClusterCreatedOrImported?.(created.id);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "导入配置失败");
    } finally {
      setImporting(false);
    }
  };

  const handleClone = async () => {
    if (!cloneTarget) {
      return;
    }
    const trimmed = cloneName.trim();
    if (!trimmed) {
      pushToast("error", "目标名称不能为空");
      return;
    }
    setCloning(true);
    try {
      const cloned = await cloneCluster(cloneTarget.id, {
        name: trimmed,
        description: cloneDesc.trim() || undefined,
        copy_secrets: copySecrets,
      });
      setCloneTarget(null);
      await refreshClusters(cloned.id);
      pushToast("success", `已克隆集群 ${cloned.name}`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "克隆集群失败");
    } finally {
      setCloning(false);
    }
  };

  const handleDelete = async () => {
    if (!deleteTarget) {
      return;
    }
    setDeleting(true);
    try {
      const removedId = deleteTarget.id;
      const removedName = deleteTarget.name;
      await deleteCluster(removedId);
      setDeleteTarget(null);
      await refreshClusters();
      pushToast("success", `已删除集群 ${removedName}`);
      onClusterDeleted?.(removedId);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "删除集群失败");
    } finally {
      setDeleting(false);
    }
  };

  return (
    <>
      <Dialog
        open={createModalOpen}
        onOpenChange={setCreateModalOpen}
        title="新建集群"
        footer={
          <>
            <Button variant="secondary" disabled={creating} onClick={() => setCreateModalOpen(false)}>
              取消
            </Button>
            <Button variant="primary" disabled={creating} onClick={() => void handleCreate()}>
              {creating ? "创建中…" : "新建集群"}
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div>
            <label htmlFor="new-cluster-name" className="block mb-1 text-xs font-medium">
              集群名称
            </label>
            <input
              id="new-cluster-name"
              type="text"
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
              placeholder="prod-k8s-01"
              className="park-input font-mono-code"
              autoFocus
            />
          </div>
          <div>
            <label htmlFor="new-cluster-desc" className="block mb-1 text-xs font-medium">
              备注
            </label>
            <input
              id="new-cluster-desc"
              type="text"
              value={newDesc}
              onChange={(e) => setNewDesc(e.target.value)}
              placeholder="production-east-1"
              className="park-input"
            />
          </div>
          <Select
            label="拓扑预设"
            value={newPreset}
            options={PRESET_OPTIONS}
            onChange={(val) => setNewPreset(val as ClusterPreset)}
          />
          <Select
            label="组件版本"
            value={versionSource}
            options={versionSourceOptions}
            onChange={setVersionSource}
          />
        </div>
      </Dialog>

      <Dialog
        open={importModalOpen}
        onOpenChange={setImportModalOpen}
        title="导入配置"
        maxWidthClass="max-w-xl"
        footer={
          <>
            <Button variant="secondary" disabled={importing} onClick={() => setImportModalOpen(false)}>
              取消
            </Button>
            <Button variant="primary" disabled={importing} onClick={() => void handleImport()}>
              {importing ? "导入中…" : "导入配置"}
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div className="flex flex-wrap items-end justify-between gap-2">
            <div className="flex-1 min-w-[180px]">
              <label htmlFor="import-cluster-name" className="block mb-1 text-xs font-medium">
                集群名称
              </label>
              <input
                id="import-cluster-name"
                type="text"
                value={importName}
                onChange={(e) => setImportName(e.target.value)}
                placeholder="imported-k8s"
                className="park-input font-mono-code"
              />
            </div>
            <div>
              <input
                ref={yamlFileInputRef}
                type="file"
                accept=".yaml,.yml,text/yaml"
                className="hidden"
                onChange={(e) => void handleYamlFileChange(e)}
              />
              <Button
                variant="secondary"
                size="md"
                icon={<FileUp size={13} />}
                onClick={() => yamlFileInputRef.current?.click()}
              >
                读取文件
              </Button>
            </div>
          </div>

          <div>
            <label htmlFor="import-cluster-yaml" className="block mb-1 text-xs font-medium">
              inventory.yaml
            </label>
            <textarea
              id="import-cluster-yaml"
              rows={10}
              value={importYaml}
              onChange={(e) => setImportYaml(e.target.value)}
              placeholder={'vars:\n  control_plane_endpoint: "192.168.10.10:6443"\nhosts:\n  master-1: "192.168.10.11"'}
              className="park-textarea"
            />
          </div>
        </div>
      </Dialog>

      <Dialog
        open={cloneTarget !== null}
        onOpenChange={(open) => {
          if (!open) {
            setCloneTarget(null);
          }
        }}
        title="克隆集群"
        footer={
          <>
            <Button variant="secondary" disabled={cloning} onClick={() => setCloneTarget(null)}>
              取消
            </Button>
            <Button variant="primary" disabled={cloning} onClick={() => void handleClone()}>
              {cloning ? "克隆中…" : "克隆集群"}
            </Button>
          </>
        }
      >
        <div className="space-y-3.5">
          <div>
            <label htmlFor="clone-cluster-name" className="block mb-1 text-xs font-medium">
              新集群名称
            </label>
            <input
              id="clone-cluster-name"
              type="text"
              value={cloneName}
              onChange={(e) => setCloneName(e.target.value)}
              placeholder="staging-k8s-02"
              className="park-input font-mono-code"
            />
          </div>
          <div>
            <label htmlFor="clone-cluster-desc" className="block mb-1 text-xs font-medium">
              备注
            </label>
            <input
              id="clone-cluster-desc"
              type="text"
              value={cloneDesc}
              onChange={(e) => setCloneDesc(e.target.value)}
              placeholder="staging"
              className="park-input"
            />
          </div>
          <Switch
            checked={copySecrets}
            onChange={setCopySecrets}
            label="复制密文凭据"
            description="仅复制 SSH 密钥与私库凭据，证书与备份不复制"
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
        title="删除集群"
        consequence={
          <span>
            将从数据库永久移除集群{" "}
            <code className="font-mono-code font-semibold">{deleteTarget?.name ?? ""}</code>{" "}
            的配置修订、加密凭据、证书与备份记录，该操作不可恢复。
          </span>
        }
        confirmLabel="删除"
        cancelLabel="取消"
        danger
        busy={deleting}
        onConfirm={() => void handleDelete()}
      />
    </>
  );
}
