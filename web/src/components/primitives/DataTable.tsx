import { useMemo, type ReactNode } from "react";
import { Checkbox, type CheckboxCheckedState } from "./Checkbox";

export interface DataTableColumn<T> {
  key: string;
  header: string;
  align?: "left" | "right";
  tabularNums?: boolean;
  widthClass?: string;
  render: (row: T) => ReactNode;
}

export interface DataTableSelection<T> {
  selectedKeys: ReadonlySet<string>;
  onChangeSelectedKeys: (nextKeys: Set<string>) => void;
  isRowSelectable?: (row: T) => boolean;
}

export interface DataTableProps<T> {
  rows: readonly T[];
  getRowKey: (row: T) => string;
  columns: readonly DataTableColumn<T>[];
  selection?: DataTableSelection<T>;
  emptyText?: string;
  emptyAction?: ReactNode;
}

export function DataTable<T>({
  rows,
  getRowKey,
  columns,
  selection,
  emptyText = "暂无记录",
  emptyAction,
}: DataTableProps<T>) {
  const selectableVisibleKeys = useMemo(() => {
    if (!selection) {
      return [] as string[];
    }
    return rows
      .filter((r) => (selection.isRowSelectable ? selection.isRowSelectable(r) : true))
      .map((r) => getRowKey(r));
  }, [rows, selection, getRowKey]);

  const headerCheckState = useMemo<CheckboxCheckedState>(() => {
    if (!selection || selectableVisibleKeys.length === 0) {
      return false;
    }
    let selectedVisibleCount = 0;
    for (const k of selectableVisibleKeys) {
      if (selection.selectedKeys.has(k)) {
        selectedVisibleCount += 1;
      }
    }
    if (selectedVisibleCount === 0) {
      return false;
    }
    if (selectedVisibleCount === selectableVisibleKeys.length) {
      return true;
    }
    return "indeterminate";
  }, [selection, selectableVisibleKeys]);

  const handleToggleAllVisible = (nextChecked: boolean) => {
    if (!selection) {
      return;
    }
    const next = new Set(selection.selectedKeys);
    if (nextChecked) {
      for (const k of selectableVisibleKeys) {
        next.add(k);
      }
    } else {
      for (const k of selectableVisibleKeys) {
        next.delete(k);
      }
    }
    selection.onChangeSelectedKeys(next);
  };

  const handleToggleRow = (rowKey: string, nextChecked: boolean) => {
    if (!selection) {
      return;
    }
    const next = new Set(selection.selectedKeys);
    if (nextChecked) {
      next.add(rowKey);
    } else {
      next.delete(rowKey);
    }
    selection.onChangeSelectedKeys(next);
  };

  if (rows.length === 0) {
    return (
      <div
        className="py-10 px-4 text-center space-y-2.5 rounded-lg border border-dashed"
        style={{
          borderColor: "var(--border-subtle)",
          backgroundColor: "color-mix(in srgb, var(--muted) 22%, transparent)",
        }}
      >
        <p className="text-xs m-0" style={{ color: "var(--text-muted)" }}>
          {emptyText}
        </p>
        {emptyAction ? <div className="inline-flex">{emptyAction}</div> : null}
      </div>
    );
  }

  return (
    <div className="w-full overflow-x-auto">
      <table className="w-full border-separate border-spacing-0 text-left text-xs">
        <thead>
          <tr style={{ color: "var(--text-muted)" }}>
            {selection ? (
              <th
                className="w-10 h-9 px-3 text-center font-medium border-b rounded-l-lg"
                style={{
                  backgroundColor: "var(--table-thead-bg)",
                  borderColor: "var(--border-subtle)",
                }}
              >
                <Checkbox
                  checked={headerCheckState}
                  disabled={selectableVisibleKeys.length === 0}
                  ariaLabel="全选可见行"
                  onChange={handleToggleAllVisible}
                />
              </th>
            ) : null}
            {columns.map((col, idx) => {
              const isFirst = !selection && idx === 0;
              const isLast = idx === columns.length - 1;
              return (
                <th
                  key={col.key}
                  className={`h-9 px-3 text-xs font-medium whitespace-nowrap select-none border-b ${
                    col.align === "right" ? "text-right pr-4" : "text-left"
                  } ${isFirst ? "rounded-l-lg" : ""} ${isLast ? "rounded-r-lg" : ""} ${
                    col.widthClass ?? ""
                  }`}
                  style={{
                    backgroundColor: "var(--table-thead-bg)",
                    borderColor: "var(--border-subtle)",
                    color: "var(--text-muted)",
                  }}
                >
                  {col.header}
                </th>
              );
            })}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, rowIdx) => {
            const rowKey = getRowKey(row);
            const rowSelected = selection ? selection.selectedKeys.has(rowKey) : false;
            const rowSelectable =
              selection && selection.isRowSelectable ? selection.isRowSelectable(row) : true;
            const isLastRow = rowIdx === rows.length - 1;
            const cellBorderStyle = isLastRow
              ? undefined
              : { borderBottom: "1px solid var(--border-subtle)" };
            return (
              <tr
                key={rowKey}
                className="rtkk-table-row transition-colors"
                style={{
                  backgroundColor: rowSelected ? "var(--xblue-soft)" : "transparent",
                }}
              >
                {selection ? (
                  <td
                    className="w-10 px-3 py-3 text-center align-middle"
                    style={cellBorderStyle}
                  >
                    <Checkbox
                      checked={rowSelected}
                      disabled={!rowSelectable}
                      ariaLabel={`勾选 ${rowKey}`}
                      onChange={(checked) => handleToggleRow(rowKey, checked)}
                    />
                  </td>
                ) : null}
                {columns.map((col) => (
                  <td
                    key={col.key}
                    className={`px-3 py-3 align-middle ${
                      col.align === "right" ? "text-right pr-4" : "text-left"
                    } ${col.tabularNums ? "tabular-nums" : ""} ${col.widthClass ?? ""}`}
                    style={{ color: "var(--text)", ...cellBorderStyle }}
                  >
                    {col.render(row)}
                  </td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
