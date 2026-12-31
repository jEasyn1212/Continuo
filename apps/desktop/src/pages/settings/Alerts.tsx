import { oneLine, PathText, useConnection, useTitle } from "../../common";
import type { TakeoverStatus } from "../../common/machine/types";

/** What an old tool left: the start and end marker of one block are one thing. */
const traceOf = (marker: string) =>
  /^<!--\s*(.+?)(?::(?:start|end))?\s*-->$/.exec(marker)?.[1] ?? marker;

/** An old tool wrote into a file Continuo took over: shown before everything else. */
export function Alerts({ takeover }: { takeover: Partial<TakeoverStatus> }) {
  const { can } = useConnection();
  const title = useTitle();
  // One row per file, however often and by however many markers it was noticed.
  const files = new Map<string, Set<string>>();
  const tools = new Map<string, string>();
  for (const { path, marker, tool, stop } of takeover.alerts ?? []) {
    files.set(path, (files.get(path) ?? new Set()).add(traceOf(marker)));
    if (tool && stop) tools.set(tool, stop);
  }
  if (!files.size) return null;
  const paused = takeover.paused_targets ?? [];
  return (
    <section className="notice error" role="alert" aria-label="旧工具写回">
      <strong>旧工具又写了 Continuo 管的文件</strong>
      {paused.length > 0 && (
        <p>
          为了不和它来回覆盖，这些配置先不自动写：
          {paused.map(title).join("、")}。别的配置照常。
        </p>
      )}
      <ul className="files">
        {[...files].map(([path, traces]) => (
          <li key={path}>
            <PathText path={path} />
            <small>又出现了 {[...traces].map(oneLine).join("、")}</small>
          </li>
        ))}
      </ul>
      {tools.size > 0 && (
        <ul className="bullets">
          {[...tools].map(([tool, stop]) => (
            <li key={tool}>
              写它的是 {tool}：{stop}。
            </li>
          ))}
        </ul>
      )}
      <p>
        先停掉写它的旧工具，再从文件里删掉它写的那一段，然后同步一次，就会继续自动写。
        {can("local.takeover_revert_preview") === "ready" &&
          "也可以在下面全部还原到交接之前。"}
      </p>
    </section>
  );
}
