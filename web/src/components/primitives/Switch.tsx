import { Switch as ArkSwitch } from "@ark-ui/react";

export interface SwitchProps {
  checked: boolean;
  onChange: (nextChecked: boolean) => void;
  label?: string;
  description?: string;
  disabled?: boolean;
  ariaLabel?: string;
  inline?: boolean;
}

export function Switch({
  checked,
  onChange,
  label,
  description,
  disabled = false,
  ariaLabel,
  inline = false,
}: SwitchProps) {
  return (
    <ArkSwitch.Root
      checked={checked}
      disabled={disabled}
      onCheckedChange={(details) => onChange(details.checked)}
      className={`${inline ? "inline-flex" : "flex w-full"} items-center justify-between gap-3 ${
        disabled ? "opacity-45 cursor-not-allowed" : "cursor-pointer"
      }`}
    >
      {label || description ? (
        <div className="min-w-0">
          {label ? (
            <ArkSwitch.Label className="block text-xs font-medium" style={{ color: "var(--text)" }}>
              {label}
            </ArkSwitch.Label>
          ) : null}
          {description ? (
            <span className="block text-[11px] mt-0.5" style={{ color: "var(--text-muted)" }}>
              {description}
            </span>
          ) : null}
        </div>
      ) : null}
      <ArkSwitch.Control
        aria-label={ariaLabel ?? label}
        className="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors duration-200 p-0.5"
        style={{
          backgroundColor: checked ? "var(--accent)" : "var(--switch-track-off)",
        }}
      >
        <ArkSwitch.Thumb
          className="block h-3.5 w-3.5 rounded-full bg-white transition-transform duration-200"
          style={{
            boxShadow: "0 1px 2px rgba(0, 0, 0, 0.28)",
            transform: checked ? "translateX(16px)" : "translateX(1px)",
          }}
        />
      </ArkSwitch.Control>
      <ArkSwitch.HiddenInput />
    </ArkSwitch.Root>
  );
}
