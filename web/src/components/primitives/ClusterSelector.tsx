import { Portal, Select as ArkSelect, createListCollection } from "@ark-ui/react";
import { Check, ChevronDown } from "lucide-react";
import { useMemo } from "react";
import { useActiveCluster } from "../../hooks/useActiveCluster";
import type { ClusterRecord } from "../../lib/api/clusters";
import { clusterStatusLabel, type ClusterStatus } from "../../lib/api/enums";

export interface ClusterSelectorProps {
  clusterId: string | null;
  onSelect: (clusterId: string) => void;
  className?: string;
}

function statusColorVar(status: ClusterStatus): string {
  switch (status) {
    case "healthy":
      return "var(--status-ok-fg)";
    case "degraded":
      return "var(--status-warn-fg)";
    case "error":
      return "var(--status-err-fg)";
    case "configured":
      return "var(--xblue)";
    default:
      return "var(--text-muted)";
  }
}

function formatClusterHealth(cluster: ClusterRecord): string {
  const label = clusterStatusLabel(cluster.status);
  return cluster.health_score !== null ? `${label} ${cluster.health_score}` : label;
}

export function ClusterSelector({ clusterId, onSelect, className = "" }: ClusterSelectorProps) {
  const { clusters } = useActiveCluster();

  const collection = useMemo(
    () =>
      createListCollection({
        items: clusters,
        itemToString: (item) => item.name,
        itemToValue: (item) => item.id,
      }),
    [clusters],
  );

  const selected = useMemo(
    () => clusters.find((c) => c.id === clusterId) ?? null,
    [clusters, clusterId],
  );

  if (clusters.length === 0) {
    return null;
  }

  return (
    <ArkSelect.Root
      collection={collection}
      value={selected ? [selected.id] : []}
      positioning={{ sameWidth: true, gutter: 4 }}
      onValueChange={(details) => {
        const next = details.value[0];
        if (next && next !== clusterId) {
          onSelect(next);
        }
      }}
      className={`w-56 sm:w-64 shrink-0 ${className}`}
      data-testid="cluster-page-switcher"
    >
      <ArkSelect.Control>
        <ArkSelect.Trigger
          aria-label="当前集群"
          className="rtkk-select-trigger w-full h-7 px-2.5 flex items-center justify-between gap-2 text-left text-xs rounded-md border cursor-pointer transition-[background-color,border-color,color,box-shadow] duration-150"
        >
          {selected ? (
            <span className="flex items-center justify-between gap-2 min-w-0 flex-1">
              <span className="flex items-center gap-1.5 min-w-0">
                <span
                  className="w-1.5 h-1.5 rounded-full shrink-0"
                  style={{ backgroundColor: statusColorVar(selected.status) }}
                />
                <span className="font-medium truncate" style={{ color: "var(--text)" }}>
                  {selected.name}
                </span>
              </span>
              <span
                className="text-[11px] font-medium font-mono-code tabular-nums shrink-0"
                style={{ color: statusColorVar(selected.status) }}
              >
                {formatClusterHealth(selected)}
              </span>
            </span>
          ) : (
            <span className="truncate" style={{ color: "var(--text-muted)" }}>
              选择集群
            </span>
          )}
          <ArkSelect.Indicator
            className="shrink-0 inline-flex items-center"
            style={{ color: "var(--text-muted)" }}
          >
            <ChevronDown size={13} />
          </ArkSelect.Indicator>
        </ArkSelect.Trigger>
      </ArkSelect.Control>
      <Portal>
        <ArkSelect.Positioner style={{ zIndex: 90 }}>
          <ArkSelect.Content
            className="max-h-64 overflow-y-auto p-1 rounded-lg border rtkk-glass-popover space-y-0.5"
            style={{ color: "var(--text)" }}
          >
            {collection.items.map((item) => (
              <ArkSelect.Item
                key={item.id}
                item={item}
                className="rtkk-select-item px-2 py-1.5 rounded-md flex items-center justify-between gap-2 text-xs cursor-pointer transition-colors"
              >
                <div className="flex items-center gap-1.5 min-w-0 flex-1">
                  <span
                    className="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ backgroundColor: statusColorVar(item.status) }}
                  />
                  <ArkSelect.ItemText className="block truncate">{item.name}</ArkSelect.ItemText>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  <span
                    className="text-[11px] font-mono-code tabular-nums"
                    style={{ color: statusColorVar(item.status) }}
                  >
                    {formatClusterHealth(item)}
                  </span>
                  <ArkSelect.ItemIndicator
                    className="shrink-0 inline-flex items-center"
                    style={{ color: "var(--accent)" }}
                  >
                    <Check size={13} />
                  </ArkSelect.ItemIndicator>
                </div>
              </ArkSelect.Item>
            ))}
          </ArkSelect.Content>
        </ArkSelect.Positioner>
      </Portal>
    </ArkSelect.Root>
  );
}
