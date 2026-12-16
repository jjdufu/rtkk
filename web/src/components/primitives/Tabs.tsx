import { Tabs as ArkTabs } from "@ark-ui/react";
import type { ReactNode } from "react";

export interface TabItem {
  value: string;
  label: string;
  badge?: string | number;
  content: ReactNode;
}

export interface TabsProps {
  value: string;
  onChange: (nextValue: string) => void;
  items: readonly TabItem[];
  actions?: ReactNode;
  className?: string;
}

export function Tabs({ value, onChange, items, actions, className = "" }: TabsProps) {
  return (
    <ArkTabs.Root
      value={value}
      onValueChange={(details) => onChange(details.value)}
      lazyMount
      className={className}
    >
      <div
        className="flex flex-wrap items-center justify-between gap-2 mb-3 border-b"
        style={{ borderColor: "var(--border-subtle)" }}
      >
        <ArkTabs.List className="inline-flex flex-wrap items-center gap-1 -mb-px">
          {items.map((tab) => {
            const active = tab.value === value;
            return (
              <ArkTabs.Trigger
                key={tab.value}
                value={tab.value}
                className={`relative h-9 px-3 text-xs inline-flex items-center gap-1.5 cursor-pointer select-none transition-colors duration-150 ${
                  active ? "font-semibold" : "font-medium"
                }`}
                style={{
                  color: active ? "var(--xblue)" : "var(--text-muted)",
                  borderBottom: active ? "2px solid var(--accent)" : "2px solid transparent",
                }}
              >
                <span>{tab.label}</span>
                {tab.badge !== undefined ? (
                  <span
                    className="tabular-nums font-mono-code text-[10px] px-1.5 py-0.5 rounded-full leading-none"
                    style={{
                      backgroundColor: active ? "var(--xblue-soft)" : "var(--surface-2)",
                      color: active ? "var(--xblue)" : "var(--text-muted)",
                    }}
                  >
                    {tab.badge}
                  </span>
                ) : null}
              </ArkTabs.Trigger>
            );
          })}
        </ArkTabs.List>

        {actions ? (
          <div className="flex flex-wrap items-center gap-1.5 pb-1.5 min-w-0">{actions}</div>
        ) : null}
      </div>

      {items.map((tab) => (
        <ArkTabs.Content key={tab.value} value={tab.value}>
          {tab.content}
        </ArkTabs.Content>
      ))}
    </ArkTabs.Root>
  );
}
