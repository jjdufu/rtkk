import { Menu as ArkMenu, Portal } from "@ark-ui/react";
import type { ReactNode } from "react";

export interface DropdownMenuItem {
  readonly key: string;
  readonly label: string;
  readonly icon?: ReactNode;
  readonly danger?: boolean;
  readonly disabled?: boolean;
  readonly dividerBefore?: boolean;
  readonly onSelect: () => void;
}

export interface DropdownMenuProps {
  trigger: ReactNode;
  items: readonly DropdownMenuItem[];
  align?: "start" | "end";
}

export function DropdownMenu({ trigger, items, align = "end" }: DropdownMenuProps) {
  return (
    <ArkMenu.Root
      positioning={{
        placement: align === "end" ? "bottom-end" : "bottom-start",
        gutter: 4,
      }}
      onSelect={(details) => {
        const hit = items.find((item) => item.key === details.value);
        if (hit && !hit.disabled) {
          hit.onSelect();
        }
      }}
    >
      <ArkMenu.Trigger asChild>{trigger}</ArkMenu.Trigger>
      <Portal>
        <ArkMenu.Positioner style={{ zIndex: 92 }}>
          <ArkMenu.Content
            className="min-w-[152px] p-1 rounded-lg border rtkk-glass-popover space-y-0.5 focus:outline-none"
            style={{ color: "var(--text)" }}
          >
            {items.map((item) => (
              <div key={item.key}>
                {item.dividerBefore ? (
                  <ArkMenu.Separator
                    className="my-1 border-t"
                    style={{ borderColor: "var(--border-subtle)" }}
                  />
                ) : null}
                <ArkMenu.Item
                  value={item.key}
                  disabled={item.disabled}
                  className={`rtkk-menu-item flex w-full h-8 items-center gap-2 rounded-md px-2.5 text-xs transition-colors select-none ${
                    item.disabled ? "opacity-45 pointer-events-none" : "cursor-pointer"
                  }`}
                  style={{
                    color: item.danger ? "var(--status-err-fg)" : "var(--text)",
                  }}
                >
                  {item.icon ? <span className="shrink-0 inline-flex">{item.icon}</span> : null}
                  <span className="truncate">{item.label}</span>
                </ArkMenu.Item>
              </div>
            ))}
          </ArkMenu.Content>
        </ArkMenu.Positioner>
      </Portal>
    </ArkMenu.Root>
  );
}
