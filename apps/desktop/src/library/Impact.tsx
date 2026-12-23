import { createContext, useContext, type ReactNode } from "react";
import { AgentLogo, agentName, DiffView, ErrorNotice } from "../common";
import type { Impact } from "./reading";
import type { Budget, Effect, FileChange, Preview, Reached } from "./types";
import { oneLine, place, visible } from "./visible";
import { CLASSES, EFFECTS, item, reasonText, USES } from "./words";

export function Fold({
  title,
  open,
  children,
}: {
  title: ReactNode;
  open?: boolean;
  children: ReactNode;
}) {
  return (
    <details className="library-fold" open={open}>
      <summary>{title}</summary>
      <div>{children}</div>
    </details>
  );
}

export const landingName = (row: { title: string | null; target: string }) =>
  oneLine(row.title ?? row.target);

/** Landings the edit itself reaches; the others only have something older waiting. */
export const reached = (preview: Preview) =>
  preview.targets.filter((t) => t.items.length);

/** Names of the landings as the service gives them, by ID; empty where it may not be asked. */
export const Titles = createContext<ReadonlyMap<string, string>>(new Map());
export function useTitle() {
  const titles = useContext(Titles);
  return (target: string) => oneLine(titles.get(target) ?? target);
}
/** Logo and name of one landing. */
export function LandingLabel({
  agent,
  target,
}: {
  agent: string;
  target: string;
}) {
  const title = useContext(Titles).get(target);
  return (
    <span className="agent-label">
      <AgentLogo agent={agent} />
      <span>
        <strong>{title ? oneLine(title) : agentName(agent)}</strong>
        {!title && target !== agent && <small>{oneLine(target)}</small>}
      </span>
    </span>
  );
}

interface Spot extends FileChange {
  readers: string[];
}
/**
 * Places in native files, each once: several landings may read the same file, and one save
 * writes it once.
 */
export function spots(preview: Preview): Spot[] {
  const found = new Map<string, Spot>();
  for (const row of reached(preview))
    for (const file of row.files) {
      if (file.change === "unchanged") continue;
      const key = JSON.stringify([file.path, file.locator, file.diff]);
      const spot = found.get(key);
      if (spot) spot.readers.push(landingName(row));
      else found.set(key, { ...file, readers: [landingName(row)] });
    }
  return [...found.values()];
}

/** Landings whose content cannot be worked out now. A preview leaves them out without a word. */
export const Unknown = createContext(0);

/** The impact in one sentence, for the bar that stays on screen while editing. */
export function useImpactLine(): (preview: Preview) => string {
  const unknown = useContext(Unknown);
  return (preview) =>
    impactLine(preview) + (unknown ? `，另有 ${unknown} 个落点算不出来` : "");
}
function impactLine(preview: Preview): string {
  const landings = reached(preview).length;
  if (!landings) return "这台电脑上没有落点会受影响";
  const places = new Set(
    spots(preview).map((s) => JSON.stringify([s.path, s.locator])),
  ).size;
  return places
    ? `影响 ${places} 处，涉及 ${landings} 个落点`
    : `涉及 ${landings} 个落点，原生文件不用改`;
}

const CHANGES: Record<FileChange["change"], string> = {
  create: "新建",
  modify: "修改",
  remove: "删除",
  unchanged: "不变",
};
const HIDDEN = {
  encrypted: "内容已加密，不显示差异。",
  binary: "不是文字文件，不显示差异。",
  too_large: "文件太大，不显示差异。",
};

function File({ file, open }: { file: Spot | FileChange; open?: boolean }) {
  // One managed key of a structured file: the service says that it changed, not how.
  const key = file.diff?.startsWith("~ ");
  const readers = "readers" in file ? file.readers : [];
  const title = (
    <>
      <span className={file.change === "remove" ? "tag warn" : "tag"}>
        {CHANGES[file.change]}
      </span>
      <span>
        <code>{place(file.path)}</code>
        {readers.length > 0 && <small>读它的落点：{readers.join("、")}</small>}
      </span>
    </>
  );
  return (
    <li>
      <Fold title={title} open={open}>
        {file.diff && !key ? (
          <DiffView diff={visible(file.diff)} />
        ) : (
          <p className="muted">
            {file.unavailable
              ? HIDDEN[file.unavailable]
              : key
                ? `改的是里面的「${oneLine(file.locator ?? "").replace(/^\//, "")}」这一项。服务没有给出逐行差异，正文的变化见「知识库里改的文件」。`
                : "没有可以显示的差异。"}
          </p>
        )}
        {file.truncated && <p className="muted">差异太长，后面的没有显示。</p>}
      </Fold>
    </li>
  );
}

function Effects({ effects }: { effects: Effect[] }) {
  if (!effects.length) return null;
  return (
    <ul className="confirm-effects" aria-label="需要留意的影响">
      {effects.map((effect, index) => (
        <li key={index}>
          <span className="tag warn">{EFFECTS[effect.kind] ?? "其他影响"}</span>
          <span>
            {oneLine(effect.detail)}
            {effect.path && <code>{place(effect.path)}</code>}
          </span>
        </li>
      ))}
    </ul>
  );
}

function amount(name: string, before: number | undefined, after?: number) {
  if (after === undefined) return `${name} ${before ?? 0} 字`;
  return before === undefined || before === after
    ? `${name} ${after} 字`
    : `${name} ${before} → ${after} 字`;
}
export const budgetText = (before: Budget | null, after: Budget | null) =>
  `${amount("常驻", before?.resident_chars, after?.resident_chars)} · ${amount("索引", before?.index_chars, after?.index_chars)}`;

function Landing({ row }: { row: Reached }) {
  const uses = [...new Set(row.items.map((i) => item(i).use))]
    .filter((use) => use !== "always")
    .map((use) => `${USES[use] ?? use} · `);
  const why = [...new Set(row.reasons.map(reasonText))];
  return (
    <li>
      <span className="agent-label">
        {row.agent && <AgentLogo agent={row.agent} />}
        <span>
          <strong>{landingName(row)}</strong>
          <small>
            {uses}
            {budgetText(row.budget.before, row.budget.after)}
          </small>
        </span>
      </span>
      <span className="library-fate">
        <span className={row.class === "auto" ? "tag" : "tag warn"}>
          {row.error ? "算不出会怎么写" : CLASSES[row.class]}
        </span>
        {why.length > 0 && <small>{why.join("；")}</small>}
        {!!row.waiting?.length && (
          <small>它在这里早就停在旧版本，这次改动不会让它生效</small>
        )}
      </span>
      {row.error && (
        <details className="library-wide">
          <summary>排查信息</summary>
          <pre>{oneLine(`${row.error.message} (${row.error.code})`)}</pre>
        </details>
      )}
    </li>
  );
}

/** Everything a preview says: landings with their budget, native files, library files. */
export function ImpactView({ preview }: { preview: Preview }) {
  const rows = reached(preview);
  const files = spots(preview);
  const line = useImpactLine();
  const also = preview.targets.flatMap((t) =>
    (t.also ?? []).map((a) => ({ ...item(a.item), landing: landingName(t) })),
  );
  return (
    <div className="library-impact">
      <p>
        <strong>{line(preview)}</strong>
      </p>
      {preview.assurance && (
        <p className="warn-text">
          {preview.assurance === "owner"
            ? "这一步要在本机确认，并由 macOS 验证是你本人。"
            : "这一步要在本机确认。"}
        </p>
      )}
      <Effects effects={preview.effects} />
      {rows.length > 0 && (
        <ul className="rows" aria-label="受影响的落点">
          {rows.map((row) => (
            <Landing key={row.target} row={row} />
          ))}
        </ul>
      )}
      {files.length > 0 ? (
        <section>
          <h3>会改的原生文件</h3>
          <ul className="library-files" aria-label="会改的原生文件">
            {files.map((file, index) => (
              <File key={index} file={file} open={index === 0} />
            ))}
          </ul>
        </section>
      ) : (
        rows.length > 0 &&
        !rows.some((r) => r.error) && (
          <p className="muted">
            原生文件里写的是这份内容的位置，agent 用到时直接读，所以文件不用改。
          </p>
        )
      )}
      {preview.changes.length > 0 && (
        <Fold title={`知识库里改的文件（${preview.changes.length}）`}>
          <ul className="library-files" aria-label="知识库里改的文件">
            {preview.changes.map((file) => (
              <File key={file.path} file={file} open />
            ))}
          </ul>
        </Fold>
      )}
      {also.length > 0 && (
        <Fold title={`还有 ${also.length} 项以前的内容没写进去，会一起处理`}>
          <ul className="library-plain">
            {also.map((a, index) => (
              <li key={index}>
                {a.landing}：{a.id}
              </li>
            ))}
          </ul>
        </Fold>
      )}
    </div>
  );
}

/** The panel's body while the answer follows what is typed. */
export function LiveImpact({ impact }: { impact: Impact }) {
  if (impact.error)
    return <ErrorNotice error={impact.error} retry={impact.again} />;
  return (
    <div aria-busy={!impact.fresh}>
      {!impact.fresh && (
        <p role="status" className="muted">
          {impact.data ? "内容又变了，正在重新算影响…" : "正在算影响…"}
        </p>
      )}
      {impact.data && (
        <div className={impact.fresh ? undefined : "library-stale"}>
          <ImpactView preview={impact.data} />
        </div>
      )}
    </div>
  );
}
