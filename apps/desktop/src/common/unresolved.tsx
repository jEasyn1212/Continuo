import { AWAY, describeError } from "./errors";
import { ServiceError } from "../api";
import { useTitle } from "./agents";
import { oneLine } from "./visible";

/** A landing whose files cannot be worked out now (`unresolved` of the previews). */
export interface Unresolved {
  target: string;
  title: string | null;
  code: string;
  message: string;
  details?: {
    variable?: string;
    status?: { missing?: string[] };
    missing_directory?: string;
  } | null;
  /** `layout.preview_vars`: it can be written now and could not be afterwards. */
  stops?: boolean;
}

/** Those landings, each with the reason. */
export function UnresolvedList({ items = [] }: { items?: Unresolved[] }) {
  const title = useTitle();
  if (!items.length) return null;
  return (
    <ul className="bullets warn-text" aria-label="暂时算不出影响的配置">
      {items.map((u) => {
        const lacks = u.details?.variable ?? u.details?.status?.missing?.[0];
        return (
          <li key={u.target}>
            {title(u.target)}
            {u.stops ? "会停下，已有的文件先留着：" : "现在写不了："}
            {lacks
              ? `还没填「${oneLine(lacks)}」`
              : u.details?.missing_directory
                ? `文件夹 ${oneLine(u.details.missing_directory)} 现在不在。${AWAY}`
                : u.code === "not_found"
                  ? "那个位置没有这个 agent 的配置文件夹。先在那里打开一次这个 agent，或者换个位置"
                  : describeError(new ServiceError(u.code, u.message)).title}
          </li>
        );
      })}
    </ul>
  );
}
