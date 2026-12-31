import { diffLines } from "../common/DiffView";

/**
 * 改动：去掉的在前，加上的在后，行首有 − 和 +，不只靠颜色。`diff` 是本机服务给的（已经筛过密钥），
 * 或者 `compareLines` 的结果拼成的。`code`：等宽字，给脚本和配置；提示词不用。
 */
export function Diff({ diff, code }: { diff: string; code?: boolean }) {
  return (
    <pre
      className={code ? "diff apart code" : "diff apart"}
      aria-label="改动"
      tabIndex={0}
    >
      {diffLines(diff).map(({ kind, line }, index) => (
        <span key={index} className={`diff-${kind}`}>
          <span className="diff-sign">
            {kind === "added" ? "+" : kind === "removed" ? "−" : " "}
          </span>
          {kind === "place" ? "⋯" : line.slice(1) || " "}
        </span>
      ))}
    </pre>
  );
}
