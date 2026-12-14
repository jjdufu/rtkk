import { Dialog as ArkDialog, Portal } from "@ark-ui/react";
import { X } from "lucide-react";
import type { ReactNode } from "react";

export interface DialogProps {
  open: boolean;
  onOpenChange: (nextOpen: boolean) => void;
  title: string;
  description?: string;
  children: ReactNode;
  footer?: ReactNode;
  maxWidthClass?: string;
}

export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  maxWidthClass = "max-w-lg",
}: DialogProps) {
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
          style={{ zIndex: 80 }}
        />
        <ArkDialog.Positioner
          className="fixed inset-0 flex items-center justify-center p-4 overflow-y-auto"
          style={{ zIndex: 81 }}
        >
          <ArkDialog.Content
            className={`w-full ${maxWidthClass} max-h-[88vh] rounded-xl border flex flex-col overflow-hidden rtkk-glass-dialog rtkk-modal-enter`}
            style={{ color: "var(--text)" }}
          >
            <div className="flex items-start justify-between gap-3 px-5 pt-4 pb-2.5 shrink-0">
              <div className="min-w-0 space-y-0.5">
                <ArkDialog.Title
                  className="text-sm font-semibold leading-snug"
                  style={{ color: "var(--text)" }}
                >
                  {title}
                </ArkDialog.Title>
                {description ? (
                  <ArkDialog.Description
                    className="text-xs leading-relaxed"
                    style={{ color: "var(--text-muted)" }}
                  >
                    {description}
                  </ArkDialog.Description>
                ) : null}
              </div>
              <ArkDialog.CloseTrigger
                aria-label="关闭"
                className="inline-flex h-7 w-7 items-center justify-center rounded-md rtkk-btn-ghost cursor-pointer shrink-0"
              >
                <X size={15} />
              </ArkDialog.CloseTrigger>
            </div>

            <div className="flex-1 overflow-y-auto px-5 py-3 text-xs">{children}</div>

            {footer ? (
              <div className="px-5 pt-2.5 pb-4 flex items-center justify-end gap-2 shrink-0">
                {footer}
              </div>
            ) : null}
          </ArkDialog.Content>
        </ArkDialog.Positioner>
      </Portal>
    </ArkDialog.Root>
  );
}
