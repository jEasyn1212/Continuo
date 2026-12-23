import type { ReactNode } from "react";
import { DiffView } from "./DiffView";
import { useNames } from "./agents";
import { effectName } from "./effects";
import { Fold } from "./Fold";
import { PathText } from "./PathText";
import { oneLine, visible } from "./visible";

export interface Effect {
  kind: string;
  path?: string;
  entry?: string;
  detail: string;
}
export interface FileSummary {
  path: string;
  locator?: string;
  change: "create" | "modify" | "remove" | "unchanged";
  /** Screened for credentials; a structured file only names its keys. */
  diff?: string;
  /** The difference was cut, or is too long to show at all. */
  truncated?: boolean;
}
/** What an agent cannot take exactly as the library has it. */
export interface Degradation {
  item: string;
  support: "native" | "simulated" | "skipped" | "blocked";
  reason: string;
}

export const CHANGES: Record<FileSummary["change"], string> = {
  create: "新建",
  modify: "修改",
  remove: "删除",
  unchanged: "不变",
};

/** Files a preview or a receipt names, each with its difference. A structured file has several
 * entries, one per managed key. */
export function Files({
  files,
  empty = "没有文件要改。",
}: {
  files: (Partial<FileSummary> & {
    path: string;
    /** What it takes the place of. */
    note?: string;
  })[];
  empty?: string;
}) {
  const changed = files.filter((f) => f.change !== "unchanged");
  if (!changed.length) return <p className="muted">{empty}</p>;
  return (
    <ul className="files">
      {changed.map((file, index) => {
        const tag = file.change && (
          <span className={file.change === "remove" ? "tag warn" : "tag"}>
            {CHANGES[file.change] ?? file.change}
          </span>
        );
        return (
          <li key={index}>
            {file.diff ? (
              <Fold
                title={
                  <>
                    {tag}
                    <PathText path={file.path} />
                  </>
                }
                open={changed.length <= 3}
              >
                <DiffView diff={visible(file.diff)} />
              </Fold>
            ) : (
              <p className="file">
                {tag}
                <PathText path={file.path} />
              </p>
            )}
            {file.truncated && <small>差异太长，没有全部显示。</small>}
            {file.note && <small>会替换掉：{file.note}</small>}
          </li>
        );
      })}
    </ul>
  );
}

export function Effects({ effects }: { effects: Effect[] }) {
  const nameOf = useNames();
  if (!effects.length)
    return <p className="muted">只改文字，没有需要特别留意的影响。</p>;
  return (
    <ul className="confirm-effects" aria-label="需要留意的影响">
      {effects.map((effect, index) => (
        <li key={index}>
          <span className="tag warn">{effectName(effect.kind)}</span>
          <span>
            {oneLine(effect.detail)}
            {(effect.path || effect.entry) && (
              <PathText path={effect.path ?? nameOf(null, effect.entry!)} />
            )}
          </span>
        </li>
      ))}
    </ul>
  );
}

const SUPPORT = {
  simulated: "换一种方式做到",
  skipped: "不会写",
  blocked: "做不到",
};
export function Degradations({ items }: { items: Degradation[] }) {
  const shown = items.filter((d) => d.support !== "native");
  if (!shown.length) return null;
  return (
    <Fold title={`${shown.length} 处和知识库里不完全一样`}>
      <ul className="confirm-effects">
        {shown.map((d, index) => (
          <li key={index}>
            <span className={d.support === "simulated" ? "tag" : "tag warn"}>
              {SUPPORT[d.support as keyof typeof SUPPORT]}
            </span>
            <span>
              {oneLine(d.item)}
              <small>{oneLine(d.reason)}</small>
            </span>
          </li>
        ))}
      </ul>
    </Fold>
  );
}

/** A short list under its own heading; nothing when it is empty. */
export function Listed({ title, items }: { title: string; items: string[] }) {
  if (!items.length) return null;
  return (
    <section aria-label={title}>
      <h4>{title}</h4>
      <Bullets
        items={items.map((text) => (
          <Said text={text} />
        ))}
      />
    </section>
  );
}
export const Bullets = ({ items }: { items: ReactNode[] }) => (
  <ul className="bullets">
    {items.map((item, index) => (
      <li key={index}>{item}</li>
    ))}
  </ul>
);

/** Core writes `说法: english detail`; the first part is for people, the rest is folded away. */
export function Said({ text }: { text: string }) {
  const [, head, rest] =
    /^([^:]*[\u4e00-\u9fff][^:]*): (.+)$/s.exec(oneLine(text)) ?? [];
  if (!head) return <>{oneLine(text)}</>;
  return (
    <>
      {head}
      <Fold title="详细">{rest}</Fold>
    </>
  );
}
