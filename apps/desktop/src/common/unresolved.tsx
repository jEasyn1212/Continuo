import { describeError } from "./errors";
import { ServiceError } from "../api";
import { oneLine } from "./visible";

/** A landing whose files cannot be worked out now (`unresolved` of the previews). */
export interface Unresolved {
  target: string;
  title: string | null;
  code: string;
  message: string;
  details?: { variable?: string; status?: { missing?: string[] } } | null;
  /** `layout.preview_vars`: it can be written now and could not be afterwards. */
  stops?: boolean;
}

/** Those landings, each with the reason. */
export function UnresolvedList({ items = [] }: { items?: Unresolved[] }) {
  if (!items.length) return null;
  return (
    <ul className="bullets warn-text" aria-label="暂时算不出影响的落点">
      {items.map((u) => {
        const lacks = u.details?.variable ?? u.details?.status?.missing?.[0];
        return (
          <li key={u.target}>
            {oneLine(u.title ?? u.target)}
            {u.stops ? "会停下，已有的文件先留着：" : "现在写不了："}
            {lacks
              ? `缺变量「${oneLine(lacks)}」`
              : describeError(new ServiceError(u.code, u.message)).title}
          </li>
        );
      })}
    </ul>
  );
}
