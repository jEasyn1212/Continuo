import {
  describeError,
  effectName,
  Effects,
  oneLine,
  PathText,
  Said,
  ServiceError,
  useItemName,
  visible,
  type Unresolved,
} from "../../common";
import { useConfigName } from "../../data";
import { AgentMark, Diff, Fold, Reused, TextButton } from "../../design";
import { refused } from "../../common/entry/connection";
import { reached, spots } from "../../common/entry/impact";
import type { Impact as Asked } from "../../common/entry/reading";
import type { FileChange, Preview, Reached } from "../../common/entry/types";
import { FATE, reasonTexts } from "./words";

/** 算不出会怎么写。文件在外面被改过的不算：那是先等你决定。 */
const lost = (row: Reached) =>
  row.error && row.error.code !== "external_change" ? row.error : undefined;

/** 一次改动会到哪几份配置，各自怎么样。算不出会怎么写的不算在里面。 */
export function reachOf(preview: Preview) {
  const rows = reached(preview);
  const known = rows.filter((row) => !lost(row));
  const of = (...classes: Reached["class"][]) =>
    known.filter((row) => classes.includes(row.class));
  return {
    rows,
    writes: of("auto"),
    asks: of("confirm", "ask"),
    waits: of("pause"),
    unknown: rows.length - known.length + (preview.unresolved?.length ?? 0),
    /** 用到再读的那种：agent 文件里只有它在哪，正文变了文件不用改。 */
    inPlace: known.length > 0 && !spots(preview).length,
  };
}
/** 保存以前的一句话，写在保存条上。 */
export function reachText(preview: Preview): string {
  if (preview.unchanged) return "和存着的一样，不用保存";
  const { writes, asks, waits, unknown, inPlace } = reachOf(preview);
  const parts = [
    writes.length &&
      (inPlace
        ? `${writes.length} 份配置用到时读到新的`
        : `写进 ${writes.length} 份配置`),
    asks.length && `${asks.length} 份先等你决定`,
    waits.length && `${waits.length} 份先不写`,
  ].filter(Boolean);
  const rest = unknown ? `，另有 ${unknown} 份现在算不出` : "";
  return parts.length
    ? `保存后${writes.length && !inPlace ? "会" : " "}${parts.join("，")}${rest}`
    : unknown
      ? `有 ${unknown} 份配置现在算不出会怎么写`
      : "保存后只存着，没有配置要跟着改";
}

const CHANGE = { create: "新建", modify: "改", remove: "删", unchanged: "" };
const HIDDEN = {
  encrypted: "内容加密了，不显示改了什么。",
  binary: "不是文字文件，不显示改了什么。",
  too_large: "文件太大，不显示改了什么。",
};
function File({
  file,
  readers = [],
  code,
}: {
  file: FileChange;
  readers?: string[];
  code?: boolean;
}) {
  // 配置文件里 Continuo 管的一项：本机服务只说改了哪一项。
  const key = file.diff?.startsWith("~ ");
  return (
    <li>
      <Fold
        title={
          <span className="line">
            <span className="sub">{CHANGE[file.change]}</span>
            <PathText path={file.path} />
          </span>
        }
      >
        {readers.length > 0 && (
          <p className="sub small">读它的：{readers.join("、")}</p>
        )}
        {file.executable !== undefined && (
          <p>{file.executable ? "以后可以直接运行。" : "以后不能直接运行。"}</p>
        )}
        {file.diff && !key ? (
          <Diff diff={visible(file.diff)} code={code} />
        ) : file.executable !== undefined && !file.unavailable ? null : (
          <p className="sub">
            {file.unavailable
              ? HIDDEN[file.unavailable]
              : key
                ? `改的是里面的「${oneLine(file.locator ?? "").replace(/^\//, "")}」这一项。`
                : "没有可以显示的改动。"}
          </p>
        )}
        {file.truncated && <p className="sub">太长，后面的没有显示。</p>}
      </Fold>
    </li>
  );
}

function size(name: string, before?: number, after = before) {
  if (!before && !after) return null;
  return before === undefined || before === after
    ? `${name} ${after} 字`
    : `${name} ${before} → ${after} 字`;
}
/** 一开口就要读多少字。 */
export const sizeText = ({ budget: { before, after } }: Reached) =>
  [
    size("每次都读的", before?.resident_chars, after?.resident_chars),
    size("提示行", before?.index_chars, after?.index_chars),
  ]
    .filter(Boolean)
    .join("，");

function Config({ row }: { row: Reached }) {
  const nameOf = useConfigName();
  const why = reasonTexts(row.reasons);
  const error = lost(row);
  return (
    <li className="reached">
      {row.agent && <AgentMark agent={row.agent} />}
      <span>
        {nameOf(row.target)}
        {[
          ...why,
          row.waiting?.length && "它在这里早就停在旧的，这次也不会让它换",
          sizeText(row),
          error &&
            `算不出会怎么写：${oneLine(`${error.message} (${error.code})`)}`,
        ]
          .filter(Boolean)
          .map((text, index) => (
            <span key={index} className="sub small wrap">
              {text}
            </span>
          ))}
      </span>
      <span className={row.class === "auto" && !error ? "sub" : ""}>
        {error ? "算不出" : FATE[row.class]}
      </span>
    </li>
  );
}

/** 现在算不出的那几份，各自为什么。 */
export function Unworked({ items = [] }: { items?: Unresolved[] }) {
  const nameOf = useConfigName();
  if (!items.length) return null;
  return (
    <ul className="bullets" aria-label="现在算不出的配置">
      {items.map(({ target, code, message, details, stops }) => {
        const lacks = details?.variable ?? details?.status?.missing?.[0];
        return (
          <li key={target}>
            {nameOf(target)}
            {stops ? "会停下，已有的文件先留着：" : "现在写不了："}
            {lacks
              ? `还没填「${oneLine(lacks)}」在这台电脑上是哪个文件夹`
              : details?.missing_directory
                ? `文件夹 ${oneLine(details.missing_directory)} 现在不在`
                : code === "not_found"
                  ? "那里没有这个 agent 的配置文件夹，先打开一次这个 agent"
                  : describeError(new ServiceError(code, message)).title}
          </li>
        );
      })}
    </ul>
  );
}

/** 展开看的全部：每份配置怎么样、哪些文件要改、需要留意什么。 */
export function ImpactOf({
  preview,
  code,
  library = true,
}: {
  preview: Preview;
  /** 配置和脚本用等宽字。 */
  code?: boolean;
  /** 也列出库里改的文件。改的行已经在旁边时不用。 */
  library?: boolean;
}) {
  const itemName = useItemName();
  const nameOf = useConfigName();
  const { rows, inPlace } = reachOf(preview);
  const files = spots(preview);
  const also = preview.targets.flatMap((t) =>
    (t.also ?? []).map((a) => `${nameOf(t.target)}：${itemName(a.item).name}`),
  );
  return (
    <div className="block impact">
      <Unworked items={preview.unresolved} />
      {preview.effects.length > 0 && (
        <Reused>
          <Effects effects={preview.effects} />
        </Reused>
      )}
      {rows.length > 0 && (
        <ul aria-label="会到哪几份配置">
          {rows.map((row) => (
            <Config key={row.target} row={row} />
          ))}
        </ul>
      )}
      {files.length > 0 && (
        <ul aria-label="会改的 agent 文件">
          {files.map(({ readers: _, ...file }, index) => (
            <File
              key={index}
              file={file}
              code={code}
              readers={rows
                .filter((row) => row.files.some((f) => f.path === file.path))
                .map((row) => nameOf(row.target))}
            />
          ))}
        </ul>
      )}
      {inPlace && (
        <p className="sub">
          agent 的文件里写的是它放在哪，用到时直接读，所以文件不用改。
        </p>
      )}
      {library && preview.changes.length > 0 && (
        <Fold title={`库里改的文件（${preview.changes.length}）`}>
          <ul aria-label="库里改的文件">
            {preview.changes.map((file) => (
              <File key={file.path} file={file} code={code} />
            ))}
          </ul>
        </Fold>
      )}
      {also.length > 0 && (
        <Fold title={`还有 ${also.length} 处以前没写进去的，会一起处理`}>
          <ul className="bullets">
            {also.map((text, index) => (
              <li key={index}>{text}</li>
            ))}
          </ul>
        </Fold>
      )}
    </div>
  );
}
/** 需要留意的影响，一句话：「会运行程序，会改连接」。 */
export const effectText = (preview: Preview) =>
  [...new Set(preview.effects.map((e) => effectName(e.kind)))].join("、");

/** 本机服务不收的写法，和它说的原因；别的错是空的。 */
export function refusal(error: unknown): string {
  const no = refused(error);
  if (no) return no.why;
  return error instanceof ServiceError && error.details.reason === "skill_file"
    ? `${error.message}。${String(error.details.next)}。`
    : "";
}
/** 边填边算时：填错了、算不出来、正在算。算好了是空的。 */
export function ImpactState({ impact }: { impact: Asked }) {
  const why = refusal(impact.error);
  if (why)
    return (
      <p className="mark" role="alert">
        填得不对：
        <Said text={why} />
      </p>
    );
  if (impact.error !== undefined) {
    const { title, next, detail } = describeError(impact.error);
    return (
      <div role="alert" className="block">
        <p className="mark">{title}。</p>
        <p className="sub">
          {next} <TextButton onClick={impact.again}>再算一次</TextButton>
        </p>
        {detail && (
          <Fold title="排查信息">
            <pre className="src">{detail}</pre>
          </Fold>
        )}
      </div>
    );
  }
  return impact.fresh ? null : (
    <p className="sub" role="status">
      正在算会改到哪…
    </p>
  );
}
