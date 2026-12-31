import { useId } from "react";
import {
  oneLine,
  place,
  Said,
  useNames,
  type Programs,
  type ReleaseRow,
} from "../../common";
import { Choice, RouteLine, TextButton } from "../../design";

type Program = NonNullable<ReleaseRow["program"]>;
export function PickProgram({
  row,
  programs,
  locked,
  config,
}: {
  row: ReleaseRow;
  programs: Programs;
  locked: boolean;
  config: string;
}) {
  const id = useId();
  const name = useNames();
  const program = row.program!;
  const command = oneLine(program.command);
  const { selected, candidates } = program;
  const options = [
    ...new Set([...(selected ? [selected] : []), ...candidates]),
  ];
  const edit = programs.edit(row);
  const manual = !!edit?.own || !options.length;
  const chosen = programs.pathOf(row);
  const others = programs.along(row).map((n) => name("mcp", n));
  return (
    <section className="block todo-program">
      <h2>{command} 用哪个</h2>
      <div role="radiogroup" aria-label={`${config} 的密钥交给哪个 ${command}`}>
        {options.map((path) => (
          <Choice
            key={path}
            title={<span className="mono">{oneLine(path)}</span>}
            name={id}
            checked={!manual && path === chosen}
            disabled={locked}
            onChange={() => programs.choose(row, { path, own: false })}
          />
        ))}
        <Choice
          name={id}
          checked={manual}
          disabled={locked}
          title={
            options.length
              ? "都不是，自己填路径"
              : "这台电脑上没找到，自己填路径"
          }
          onChange={() => programs.choose(row, { own: true, path: "" })}
        />
        {manual && (
          <div className="todo-custom">
            <input
              className="in mono"
              autoComplete="off"
              spellCheck={false}
              aria-label={`${command} 的完整路径`}
              disabled={locked}
              value={edit?.path ?? ""}
              placeholder={`/完整/路径/${command}`}
              onChange={(e) =>
                programs.choose(row, { path: e.target.value, own: true })
              }
            />
            {!!edit?.path.trim() && !chosen && <p>要写完整路径，以 / 开头。</p>}
          </div>
        )}
      </div>
      <p className="small sub">
        {config} · {[name("mcp", row.entry), ...others].join("、")}
        {others.length ? " 一起用这个程序。" : " 用这个程序。"}
        {selected && (
          <>
            换过以后，原来的允许会失效，要重新允许。{" "}
            <TextButton
              disabled={locked}
              onClick={() => programs.choose(row, null)}
            >
              不换了
            </TextButton>
          </>
        )}
      </p>
    </section>
  );
}

export const downloads = (row: ReleaseRow) =>
  !!row.program?.warnings.some((w) => w.includes("下载并运行"));
// 只把服务确认为会下载代码、又能辨认出包名的命令压成短路线。其他命令原样列参数。
function packageIndex({ command, args }: Program) {
  const tool = command.split("/").at(-1);
  const at =
    (tool === "pnpm" && args[0] === "dlx") ||
    (["pipx", "docker"].includes(tool ?? "") && args[0] === "run")
      ? 1
      : 0;
  const index = args.findIndex(
    (s, i) => i >= at && !["-y", "--yes"].includes(s),
  );
  return index >= 0 &&
    args[index].length > 0 &&
    !args[index].startsWith("-") &&
    !/^https?:\/\//.test(args[index])
    ? index
    : -1;
}
const direct =
  /^放在环境变量 ([a-zA-Z_][a-zA-Z0-9_]*)；密钥写进 ([^\n]+)，这个文件只有你的账户能读$/;
export function directWrite(row: ReleaseRow) {
  return row.writes?.length === 1 ? row.writes[0].match(direct) : null;
}

export function KeyRoute({
  row,
  programs,
  secret,
  compact,
}: {
  row: ReleaseRow;
  programs: Programs;
  secret: string;
  compact: boolean;
}) {
  const write = compact && directWrite(row);
  const { program } = row;
  const file = write
    ? place(write[2])
    : row.writes?.length
      ? row.writes.map((w, i) => (
          <span key={i}>
            <Said text={w} />
          </span>
        ))
      : "写入位置待核对";
  const key = write
    ? secret === "收进来的密钥"
      ? write[1]
      : `${secret}（${write[1]}）`
    : secret;
  const recipient = programs.pathOf(row) ?? program?.command ?? row.to;
  const stops = [key, file, recipient ? place(recipient) : "接收方待核对"];
  if (!program) return <RouteLine stops={stops} />;
  const external = downloads(row);
  const index = external ? packageIndex(program) : -1;
  return (
    <RouteLine
      stops={[
        ...stops,
        ...(external && index < 0
          ? [<span className="mark">外部代码</span>]
          : []),
        ...program.args.flatMap((arg, i) => {
          const text = oneLine(arg);
          if (i === index) return [<span className="mark">{text}</span>];
          // 启动参数和网址与包名分开，完整参数及顺序见下方原文。
          if (
            compact &&
            i < index &&
            ["-y", "--yes", "run", "dlx"].includes(arg)
          )
            return [];
          return [<span>{text || "（空参数）"}</span>];
        }),
      ]}
    />
  );
}
