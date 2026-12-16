import { FileUp, Plus, Server } from "lucide-react";
import { useActiveCluster } from "../../hooks/useActiveCluster";
import { Button } from "./Button";

export interface NoClusterEmptyStateProps {
  title?: string;
  description?: string;
  testId?: string;
}

export function NoClusterEmptyState({
  title = "暂无集群",
  description = "导入现有 YAML 或新建集群后管理节点、配置与离线资产",
  testId = "no-cluster-empty-state",
}: NoClusterEmptyStateProps) {
  const { setCreateModalOpen, setImportModalOpen } = useActiveCluster();

  return (
    <div
      className="park-card p-10 flex flex-col items-center justify-center text-center gap-4"
      data-testid={testId}
    >
      <span
        className="inline-flex h-11 w-11 items-center justify-center rounded-xl"
        style={{ backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }}
      >
        <Server size={20} />
      </span>
      <div className="space-y-1">
        <div className="text-sm font-semibold">{title}</div>
        <div className="text-xs" style={{ color: "var(--text-muted)" }}>
          {description}
        </div>
      </div>
      <div className="flex flex-wrap items-center justify-center gap-2">
        <Button
          variant="primary"
          size="md"
          icon={<FileUp size={14} />}
          onClick={() => setImportModalOpen(true)}
        >
          导入配置
        </Button>
        <Button
          variant="secondary"
          size="md"
          icon={<Plus size={14} />}
          onClick={() => setCreateModalOpen(true)}
        >
          新建集群
        </Button>
      </div>
    </div>
  );
}
