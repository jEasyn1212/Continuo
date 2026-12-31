import { Empty } from "../design";
import { useRoute, to } from "./route";
import { useLibrary } from "../data";

/** 旧「知识库」记着上次打开的是哪一条；先写好，过去就正好打开它。 */
function remember(entry: string) {
  try {
    localStorage.setItem("continuo.library.open", entry);
  } catch {
    /* App storage may be unavailable. */
  }
}

/** 还没做的页面先放这个：说清楚去哪儿做，功能不断档。页面做好以后就用不到它了。 */
export function Later({
  title,
  old,
  kind,
}: {
  title: string;
  /** 旧界面里对应的地方，`to("old", …)` 后面的那几段。 */
  old: string[];
  /** 这一页放的是库里的哪一类：地址里带着条目时，过去直接打开它。 */
  kind?: "skill" | "mcp";
}) {
  const { path } = useRoute();
  const { entries } = useLibrary();
  const entry =
    kind && entries.find((e) => e.kind === kind && e.id === path[0]);
  return (
    <Empty
      title={entry ? entry.title : title}
      actions={
        <a
          className="btn pri"
          href={to("old", ...old)}
          onClick={() => entry && remember(`${entry.kind}/${entry.id}`)}
        >
          在旧界面里打开
        </a>
      }
    >
      这一页的新样子还没做好。要用的功能都在旧界面里，和原来一样。
    </Empty>
  );
}
