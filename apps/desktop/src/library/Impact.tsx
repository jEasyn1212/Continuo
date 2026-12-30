import {
  AgentLogo,
  CHANGES,
  DiffView,
  Effects,
  ErrorNotice,
  Fold,
  oneLine,
  PathText,
  Said,
  UnresolvedList,
  useItemName,
  visible,
} from "../common";
import { refused } from "./connection";
import type { Impact } from "./reading";
import type { Budget, FileChange, Preview, Reached } from "./types";
import { CLASSES, item, reasonTexts, USES } from "./words";

export const landingName = (row: { title: string | null; target: string }) =>
  oneLine(row.title ?? row.target);

/** Landings the edit itself reaches; the others only have something older waiting. */
export const reached = (preview: Preview) =>
  preview.targets.filter((t) => t.items.length);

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

/** The impact in one sentence, for the bar that stays on screen while editing. */
export function impactLine(preview: Preview): string {
  const unknown = preview.unresolved?.length;
  if (!unknown) return known(preview);
  return reached(preview).length
    ? `${known(preview)}，另有 ${unknown} 个落点暂时算不出`
    : `有 ${unknown} 个落点暂时算不出影响`;
}
function known(preview: Preview): string {
  const landings = reached(preview).length;
  if (!landings) return "这台电脑上没有落点会受影响";
  const places = new Set(
    spots(preview).map((s) => JSON.stringify([s.path, s.locator])),
  ).size;
  return places
    ? `影响 ${places} 处，涉及 ${landings} 个落点`
    : `涉及 ${landings} 个落点，原生文件不用改`;
}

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
        <PathText path={file.path} />
        {readers.length > 0 && <small>读它的落点：{readers.join("、")}</small>}
      </span>
    </>
  );
  return (
    <li>
      <Fold title={title} open={open}>
        {file.executable !== undefined && (
          <p>{file.executable ? "以后可以直接运行。" : "以后不能直接运行。"}</p>
        )}
        {file.diff && !key ? (
          <DiffView diff={visible(file.diff)} />
        ) : file.executable !== undefined && !file.unavailable ? null : (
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
  const why = reasonTexts(row.reasons);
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
  const itemName = useItemName();
  const rows = reached(preview);
  const files = spots(preview);
  const also = preview.targets.flatMap((t) =>
    (t.also ?? []).map((a) => ({
      name: itemName(a.item).name,
      landing: landingName(t),
    })),
  );
  return (
    <div className="library-impact">
      <p>
        <strong>{impactLine(preview)}</strong>
      </p>
      <UnresolvedList items={preview.unresolved} />
      {preview.assurance && (
        <p className="warn-text">
          {preview.assurance === "owner"
            ? "这一步要在本机确认，并由 macOS 验证是你本人。"
            : "这一步要在本机确认。"}
        </p>
      )}
      {preview.effects.length > 0 && <Effects effects={preview.effects} />}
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
          <ul className="files" aria-label="会改的原生文件">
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
          <ul className="files" aria-label="知识库里改的文件">
            {preview.changes.map((file) => (
              <File key={file.path} file={file} open />
            ))}
          </ul>
        </Fold>
      )}
      {also.length > 0 && (
        <Fold title={`还有 ${also.length} 项以前的内容没写进去，会一起处理`}>
          <ul className="bullets">
            {also.map((a, index) => (
              <li key={index}>
                {a.landing}：{a.name}
              </li>
            ))}
          </ul>
        </Fold>
      )}
    </div>
  );
}

/** What an encryption changes on this machine once it is synced, after a decision of its own. */
export function SealedFiles({ preview }: { preview: Preview }) {
  return (
    <section>
      <p>这些落点的文件要换成只有你的账户能读的副本：</p>
      <ul className="rows" aria-label="文件要换的落点">
        {reached(preview).map((row) => (
          <Landing key={row.target} row={row} />
        ))}
      </ul>
      <ul className="files" aria-label="要换的文件">
        {spots(preview).map((file, index) => (
          <File key={index} file={file} />
        ))}
      </ul>
    </section>
  );
}

/** The panel's body while the answer follows what is typed. */
export function LiveImpact({ impact }: { impact: Impact }) {
  const no = refused(impact.error);
  if (no)
    return (
      <div className="notice error" role="alert">
        <strong>有一处填得不对，还不能保存</strong>
        <p>
          <Said text={no.why} />
        </p>
        <p className="muted">改好以后会自动重新算影响。</p>
      </div>
    );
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
