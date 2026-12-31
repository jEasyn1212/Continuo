import { useId, useState, type ReactNode } from "react";
import type { Effect, FileSummary } from "./changes";
import { effectName } from "./effects";
import { PathText } from "./PathText";
import { oneLine, place, visible } from "./visible";

const labels = {
  program: "会运行的东西",
  destination: "网址和密钥",
  files: "会换掉或删掉的文件",
  text: "普通文字",
  other: "其他",
};
type Group = keyof typeof labels;

// 只按服务给的种类归类。没有效果的整份写入计划才是普通文字，不能从扩展名反推。
function category(kind: string): Group {
  switch (kind) {
    case "dynamic_command":
    case "external_reference":
    case "tool_permission":
    case "executable_bit":
    case "executable_content":
      return "program";
    case "mcp_connection":
    case "secret_destination":
    case "remote_change":
      return "destination";
    case "deletion":
    case "layout_change":
    case "visibility_expansion":
    case "repository_revert":
    case "takeover":
      return "files";
    default:
      return "other";
  }
}

// 只改说明里的说法，文件名、条目名和引号里的文字保持原样。
export function effectWords(detail: string) {
  return visible(detail).replace(
    /「[^」]*」|`[^`]*`|(?:~?\/|https?:\/\/)[^\s，。；）]+|私有仓地址|私有仓(?!库)|凭据去向|布局|落点|接管|知识库(?!文件夹)|应用成功/g,
    (word) => {
      switch (word) {
        case "落点":
          return "配置";
        case "接管":
          return effectName("takeover");
        case "凭据去向":
          return effectName("secret_destination");
        case "布局":
          return effectName("layout_change");
        case "私有仓地址":
          return effectName("remote_change");
        case "私有仓":
          return "私有仓库";
        case "知识库":
          return "库";
        case "应用成功":
          return "写入成功";
        default:
          return word;
      }
    },
  );
}

function Section({
  group,
  count,
  children,
}: {
  group: Group;
  count: number;
  children: ReactNode;
}) {
  const id = useId();
  const [open, setOpen] = useState(group !== "text");
  return (
    <section className="impact-group">
      <button
        className="impact-heading"
        type="button"
        aria-controls={id}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {labels[group]} <span>{count} 项</span>
      </button>
      <div id={id} hidden={!open}>
        {children}
      </div>
    </section>
  );
}

/** 一个文件列一次，后端给它的每一项说明都保留，包括看起来相同的两条。 */
function Items({ rows, group }: { rows: Effect[]; group: Group }) {
  const places = new Map<string, Effect[]>();
  for (const row of rows) {
    const id = row.path ? "file:" + row.path : "entry:" + (row.entry ?? "");
    if (!places.has(id)) places.set(id, []);
    places.get(id)!.push(row);
  }
  return (
    <ul className="impact-list" aria-label="需要留意的影响">
      {[...places].map(([id, items]) => {
        const { path } = items[0];
        const short = path ? place(path) : "";
        const repeated =
          !!path &&
          items.every(
            (item) =>
              item.detail.includes(path) ||
              (short !== "" && item.detail.includes(short)),
          );
        return (
          <li key={id} className="impact-line">
            {path && !repeated && (
              <small className="impact-place">
                <PathText path={path} />
              </small>
            )}
            {items.map(({ entry, kind, detail }, i) => (
              <p key={i} data-effect={kind} title={visible(detail)}>
                {entry &&
                  entry !== items[i - 1]?.entry &&
                  !detail.includes("「" + entry + "」") && (
                    <>
                      <strong>{oneLine(entry)}</strong> ·{" "}
                    </>
                  )}
                {kind === "dynamic_command" && "会运行的命令 · "}
                {group === "other" ? (
                  <>
                    未知影响 · <code>{oneLine(kind)}</code> · {visible(detail)}
                  </>
                ) : (
                  effectWords(detail)
                )}
              </p>
            ))}
          </li>
        );
      })}
    </ul>
  );
}

/** 预览和本机确认共用。 */
export function Effects({
  effects,
  files,
}: {
  effects: Effect[];
  files?: FileSummary[];
}) {
  if (!effects.length) {
    const changed = files?.filter((f) => f.change !== "unchanged");
    if (!changed?.length)
      return <p className="muted">只改文字，没有需要特别留意的影响。</p>;
    return (
      <div className="impact-groups">
        <Section group="text" count={changed.length}>
          {changed.map((f, i) => (
            <p className="impact-line" key={i}>
              <PathText path={f.path} />
              {f.locator && <> · {oneLine(f.locator)}</>}
            </p>
          ))}
        </Section>
      </div>
    );
  }
  const groups = new Map<Group, Effect[]>();
  for (const effect of effects) {
    const key = category(effect.kind);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key)!.push(effect);
  }
  return (
    <div className="impact-groups">
      {(Object.keys(labels) as Group[]).map((group) => {
        const rows = groups.get(group);
        if (!rows) return null;
        return (
          <Section group={group} count={rows.length} key={group}>
            <Items group={group} rows={rows} />
          </Section>
        );
      })}
    </div>
  );
}
