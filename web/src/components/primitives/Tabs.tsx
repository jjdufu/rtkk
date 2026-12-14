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
  className?: string;
}

export function Tabs({ value, onChange, items, className = "" }: TabsProps) {
  return (
    <ArkTabs.Root
      value={value}
      onValueChange={(details) => onChange(details.value)}
      className={className}
    >
      <ArkTabs.List
        className="inline-flex flex-wrap items-center gap-0.5 p-0.5 rounded-lg mb-4"
        style={{
          backgroundColor: "color-mix(in srgb, var(--muted) 88%, transparent)",
        }}
      >
        {items.map((tab) => {
          const active = tab.value === value;
          return (
            <ArkTabs.Trigger
              key={tab.value}
              value={tab.value}
              className={`h-7 px-2.5 rounded-md text-xs inline-flex items-center gap-1.5 cursor-pointer select-none transition-[background-color,color,box-shadow] duration-150 ${
                active ? "font-semibold" : "font-medium rtkk-nav-item"
              }`}
              style={
                active
                  ? {
                      backgroundColor: "var(--card)",
                      color: "var(--text)",
                      boxShadow: "0 1px 2px rgba(15, 23, 42, 0.08)",
                    }
                  : {
                      backgroundColor: "transparent",
                      color: "var(--text-muted)",
                    }
              }
            >
              <span>{tab.label}</span>
              {tab.badge !== undefined ? (
                <span
                  className="tabular-nums font-mono-code text-[10px] px-1.5 py-0.2 rounded-full"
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

      {items.map((tab) => (
        <ArkTabs.Content key={tab.value} value={tab.value}>
          {tab.content}
        </ArkTabs.Content>
      ))}
    </ArkTabs.Root>
  );
}
