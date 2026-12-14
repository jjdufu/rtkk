import { Dialog as ArkDialog, Portal } from "@ark-ui/react";
import { X } from "lucide-react";
import type { ReactNode } from "react";

export interface DrawerProps {
  open: boolean;
  onOpenChange: (nextOpen: boolean) => void;
  title: string;
  side?: "left" | "right";
  widthClass?: string;
  children: ReactNode;
  footer?: ReactNode;
}

export function Drawer({
  open,
  onOpenChange,
  title,
  side = "right",
  widthClass = "max-w-md",
  children,
  footer,
}: DrawerProps) {
  const justifyClass = side === "left" ? "justify-start" : "justify-end";
  const borderSideClass = side === "left" ? "border-r" : "border-l";
  const enterClass = side === "left" ? "rtkk-drawer-left-enter" : "rtkk-drawer-enter";

  return (
    <ArkDialog.Root
      open={open}
      onOpenChange={(details) => onOpenChange(details.open)}
      lazyMount
      unmountOnExit
    >
      <Portal>
        <ArkDialog.Backdrop
          className="fixed inset-0 rtkk-glass-backdrop rtkk-backdrop-enter"
          style={{ zIndex: 75 }}
        />
        <ArkDialog.Positioner
          className={`fixed inset-0 flex ${justifyClass}`}
          style={{ zIndex: 76 }}
        >
          <ArkDialog.Content
            className={`h-full w-full ${widthClass} flex flex-col ${borderSideClass} rtkk-glass-dialog ${enterClass}`}
            style={{ color: "var(--text)" }}
          >
            <div
              className="px-5 pt-4 pb-3 border-b flex items-center justify-between gap-2 shrink-0"
              style={{ borderColor: "var(--border-subtle)" }}
            >
              <ArkDialog.Title className="text-sm font-semibold" style={{ color: "var(--text)" }}>
                {title}
              </ArkDialog.Title>
              <ArkDialog.CloseTrigger
                aria-label="关闭"
                className="inline-flex h-7 w-7 items-center justify-center rounded-md rtkk-btn-ghost cursor-pointer shrink-0"
              >
                <X size={15} />
              </ArkDialog.CloseTrigger>
            </div>

            <div className="flex-1 overflow-y-auto px-5 py-3 text-xs">{children}</div>

            {footer ? (
              <div
                className="px-5 py-3 border-t flex items-center justify-end gap-2 shrink-0"
                style={{ borderColor: "var(--border-subtle)" }}
              >
                {footer}
              </div>
            ) : null}
          </ArkDialog.Content>
        </ArkDialog.Positioner>
      </Portal>
    </ArkDialog.Root>
  );
}
