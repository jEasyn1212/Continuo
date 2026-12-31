import type { CSSProperties, ReactNode } from "react";
import { AgentMark } from "./marks";
import { Segmented } from "./controls";

/**
 * 「给谁用」的格子：一行一家，一列一种用途，一格是一份配置，没有这份配置的画一根短横。
 * 只管画和点；哪一格带上哪一格由外面的 `onToggle` 决定。点行名、列名就是一整排。
 */
export function Cells({
  rows,
  cols,
  value,
  onToggle,
  onPreset,
  presets,
  note,
  disabled,
}: {
  rows: { agent: string; name: string; cells: (string | null)[] }[];
  cols: string[];
  value: ReadonlySet<string>;
  onToggle: (ids: string[]) => void;
  /** 选了一个快选：就是这几格，别的都不给。 */
  onPreset?: (ids: string[]) => void;
  /** 上面的快选：全部、只工作、只个人、都不给。 */
  presets?: { id: string; text: string; cells: string[] }[];
  note?: ReactNode;
  disabled?: boolean;
}) {
  const real = (ids: (string | null)[]) => ids.filter((id) => id !== null);
  const same = (ids: string[]) =>
    ids.length === value.size && ids.every((id) => value.has(id));
  return (
    <div className="block">
      {presets && (
        <Segmented
          label="快速选"
          value={presets.find((p) => same(p.cells))?.id ?? null}
          options={presets}
          disabled={disabled}
          onChange={(id) => onPreset?.(presets.find((p) => p.id === id)!.cells)}
        />
      )}
      <div
        className="cells"
        role="group"
        aria-label="给哪几份配置"
        style={{ "--n": cols.length } as CSSProperties}
      >
        <span className="a h" />
        {cols.map((col, index) => (
          <button
            key={col}
            type="button"
            className="h"
            disabled={disabled}
            onClick={() => onToggle(real(rows.map((r) => r.cells[index])))}
          >
            {col}
          </button>
        ))}
        {rows.map(({ agent, name, cells }) => [
          <button
            key={name}
            type="button"
            className="a"
            disabled={disabled}
            onClick={() => onToggle(real(cells))}
          >
            <AgentMark agent={agent} />
            <span className="clip">{name}</span>
          </button>,
          ...cells.map((id, index) => (
            <span key={`${name}-${index}`}>
              {id === null ? (
                <span className="na" title={`${name} 没有这份配置`} />
              ) : (
                <input
                  type="checkbox"
                  className="box"
                  checked={value.has(id)}
                  disabled={disabled}
                  aria-label={`${name} ${cols[index]}`}
                  onChange={() => onToggle([id])}
                />
              )}
            </span>
          )),
        ])}
      </div>
      {note && <p className="sub small">{note}</p>}
    </div>
  );
}
