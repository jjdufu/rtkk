import { Portal, Select as ArkSelect, createListCollection } from "@ark-ui/react";
import { Check, ChevronDown } from "lucide-react";
import { useMemo } from "react";

export interface SelectOption {
  label: string;
  value: string;
  description?: string;
  disabled?: boolean;
}

export interface SelectProps {
  label?: string;
  value: string;
  options: readonly SelectOption[];
  placeholder?: string;
  disabled?: boolean;
  size?: "sm" | "md";
  onChange: (nextValue: string) => void;
  className?: string;
  ariaLabel?: string;
}

const EMPTY_OPTION_SENTINEL = "__rtkk_empty__";

export function Select({
  label,
  value,
  options,
  placeholder = "—",
  disabled = false,
  size = "md",
  onChange,
  className = "",
  ariaLabel,
}: SelectProps) {
  const normalizedOptions = useMemo(
    () =>
      options.map((opt) => ({
        ...opt,
        value: opt.value === "" ? EMPTY_OPTION_SENTINEL : opt.value,
      })),
    [options],
  );

  const hasEmptyOption = useMemo(() => options.some((opt) => opt.value === ""), [options]);

  const collection = useMemo(
    () =>
      createListCollection({
        items: normalizedOptions,
        itemToString: (item) => item.label,
        itemToValue: (item) => item.value,
        isItemDisabled: (item) => Boolean(item.disabled),
      }),
    [normalizedOptions],
  );

  const selectedArray = useMemo(() => {
    if (value === "") {
      return hasEmptyOption ? [EMPTY_OPTION_SENTINEL] : [];
    }
    return [value];
  }, [value, hasEmptyOption]);

  return (
    <ArkSelect.Root
      collection={collection}
      value={selectedArray}
      disabled={disabled}
      positioning={{ sameWidth: true, gutter: 4 }}
      onValueChange={(details) => {
        const next = details.value[0];
        if (next !== undefined) {
          onChange(next === EMPTY_OPTION_SENTINEL ? "" : next);
        }
      }}
      className={`w-full ${className}`}
    >
      {label ? (
        <ArkSelect.Label className="block mb-1 text-xs font-medium" style={{ color: "var(--text)" }}>
          {label}
        </ArkSelect.Label>
      ) : null}
      <ArkSelect.Control>
        <ArkSelect.Trigger
          aria-label={ariaLabel ?? label}
          className={`rtkk-select-trigger w-full ${
            size === "sm" ? "h-7 px-2 py-0.5" : "h-8 px-2.5 py-1"
          } flex items-center justify-between gap-2 text-left text-xs rounded-md border cursor-pointer transition-[background-color,border-color,color,box-shadow] duration-150 disabled:opacity-50 disabled:cursor-not-allowed`}
        >
          <ArkSelect.ValueText placeholder={placeholder} className="truncate" />
          <ArkSelect.Indicator
            className="shrink-0 inline-flex items-center"
            style={{ color: "var(--text-muted)" }}
          >
            <ChevronDown size={size === "sm" ? 13 : 14} />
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
                key={item.value}
                item={item}
                className="rtkk-select-item px-2 py-1.5 rounded-md flex items-center justify-between gap-2 text-xs cursor-pointer transition-colors"
              >
                <div className="min-w-0 flex-1">
                  <ArkSelect.ItemText className="block truncate">{item.label}</ArkSelect.ItemText>
                  {item.description ? (
                    <span className="block text-[11px] truncate" style={{ color: "var(--text-muted)" }}>
                      {item.description}
                    </span>
                  ) : null}
                </div>
                <ArkSelect.ItemIndicator
                  className="shrink-0 inline-flex items-center"
                  style={{ color: "var(--accent)" }}
                >
                  <Check size={13} />
                </ArkSelect.ItemIndicator>
              </ArkSelect.Item>
            ))}
          </ArkSelect.Content>
        </ArkSelect.Positioner>
      </Portal>
    </ArkSelect.Root>
  );
}
