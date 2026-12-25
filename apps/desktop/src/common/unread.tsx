/** An entry whose head nobody can read waits by itself: since when, and with which text. */
import { Fold } from "./Fold";
import { PathText } from "./PathText";

export interface Version {
  commit: string;
  /** Seconds; absent where the history does not have it any more. */
  at?: number;
  /** Stored with something else than Continuo. */
  outside?: boolean;
}
export interface Unread {
  kind?: "skill" | "note";
  id: string;
  /** The entry, the line and what is wrong there. */
  why: string;
  /** The version nobody can read. */
  broken?: Version | null;
  /** The one this computer goes on with; `null` where it never had one. */
  kept?: Version | null;
}

const day = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString("zh-CN", {
    dateStyle: "medium",
    timeStyle: "short",
  });

/** Which text the agent has meanwhile. */
function meanwhile({ kind, kept }: Omit<Unread, "why">): string {
  if (kept === undefined) return "";
  if (kept)
    return kept.at
      ? `这台电脑上还在用 ${day(kept.at)} 的旧版。`
      : "这台电脑上还在用原来的旧版。";
  return kind === "note"
    ? "这台电脑上还没有用过它能读的版本，所以 agent 里先没有这一篇。"
    : "";
}

/** The day comes first. Commits do not say which computer, and are only for who looks for them. */
export function Versions(entry: Omit<Unread, "why">) {
  const { kind, id, broken, kept } = entry;
  const text = meanwhile(entry);
  return (
    <>
      {broken?.at && (
        <p>
          读不了的这一版是 {day(broken.at)} 存进知识库的，
          {broken.outside
            ? "没有经过 Continuo，是在网页上或者直接用 Git 改的"
            : "是用 Continuo 存的"}
          。记录里没有写是哪台电脑。
        </p>
      )}
      {text && <p>{text}</p>}
      {(broken || kept) && (
        <Fold title="详细">
          <ul className="bullets">
            {kind === "note" && (
              <li>
                文件 <PathText path={`notes/${id}.md`} />
              </li>
            )}
            {broken && (
              <li>
                读不了的这一版：提交 <code>{broken.commit}</code>
              </li>
            )}
            {kept && (
              <li>
                在用的旧版：提交 <code>{kept.commit}</code>
              </li>
            )}
          </ul>
        </Fold>
      )}
    </>
  );
}
