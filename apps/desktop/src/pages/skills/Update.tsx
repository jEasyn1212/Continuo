import { useState } from "react";
import { oneLine, useConnection, visible } from "../../common";
import { useEntry, type Item } from "../../data";
import {
  Back,
  Bones,
  Button,
  Diff,
  Empty,
  Head,
  Strip,
  TextButton,
} from "../../design";
import type { FileChange, Written } from "../../common/entry/types";
import { to, useGo } from "../../shell/route";
import {
  ImpactOf,
  READ_ONLY,
  reachText,
  Trouble,
  useSaving,
  type After,
} from "../entry";
import { isMarkdown, isScript, Tree, type Leaf } from "./files";
import { Following, Unreachable } from "./Source";
import {
  branchText,
  forget,
  look,
  lookOf,
  recorded,
  repoName,
  short,
  useUpdates,
} from "./updates";

/** 库里记来源的文件，跟着版本变，不是作者写的。 */
const LOCK = "lock.toml";
const HIDDEN = {
  encrypted: "内容加密了，不显示改了什么。",
  binary: "不是文字文件，看不出改了什么。",
  too_large: "文件太大，不显示改了什么。",
};
/** 「改了 3 行」。一行换成另一行算一行。 */
function amount({ change, diff = "" }: FileChange): string {
  if (change === "create") return "新的";
  if (change === "remove") return "删掉";
  const of = (sign: string) =>
    diff.split("\n").filter((line) => line.startsWith(sign)).length;
  const lines = Math.max(of("+"), of("-"));
  return lines ? `改了 ${lines} 行` : "改了";
}

/** 新版本改了什么，看过再更新。 */
export function Update({
  row,
  editable,
  onDone,
}: {
  row: Item;
  editable: boolean;
  onDone: (after: After) => void;
}) {
  const { id } = row;
  const go = useGo();
  const { can } = useConnection();
  const entry = useEntry("skill", id).data;
  const found = lookOf(useUpdates(), row);
  const saving = useSaving(row.version);
  const [asking, setAsking] = useState(false);
  const [at, setAt] = useState<string | null>(null);
  const [more, setMore] = useState(false);
  /** 看过以后又变了，没有更新。 */
  const [stale, setStale] = useState(false);
  const { busy } = saving;
  const follows = recorded(entry?.pins ?? []);
  const update = found?.update;
  const back = () => void go(to("skills", id));

  async function ask() {
    setAsking(true);
    await look(row, found?.branch);
    setAsking(false);
  }
  const crumb = <Back href={to("skills", id)}>{oneLine(row.title)}</Back>;
  if (!update || update.unchanged)
    return (
      <div className="page">
        <Head back={crumb} name="看看新版本" />
        {asking ? (
          <div className="body">
            <Bones cols rows={4} label="正在从作者那里拉取" />
            <p className="sub">
              慢的时候要几分钟。现在用的版本没有动，照常能用。
            </p>
          </div>
        ) : found?.error !== undefined ? (
          <div className="body">
            <Unreachable look={found} follows={follows}>
              <div className="line">
                <Button onClick={() => void ask()}>再看一次</Button>
              </div>
            </Unreachable>
          </div>
        ) : (
          <Empty
            title={update ? "已经是最新一版" : "还没去看过"}
            actions={
              update || can("vendor.preview_update") !== "ready" ? (
                <Button onClick={back}>回到 {oneLine(row.title)}</Button>
              ) : (
                <Button kind="pri" onClick={() => void ask()}>
                  现在去看
                </Button>
              )
            }
          >
            {update
              ? "作者那边没有新东西。"
              : stale
                ? "刚才没有更新：作者那边或者库里又变了，要重新看一遍再定。"
                : "要联网，只拉到隔离的地方比较，不改你现在用的。"}
          </Empty>
        )}
      </div>
    );

  const { source, changes } = update;
  const same = source.commit === source.from_commit;
  const branch = found.branch;
  const moved = !!entry && branch !== undefined && branch !== follows;
  // 只有一份时，文件夹名里不用再写是哪一份。
  const lead = changes.every(({ path }) =>
    [`vendor/${id}/default/`, `vendor/${id}/${LOCK}`].some((p) =>
      path.startsWith(p),
    ),
  )
    ? `vendor/${id}/default/`
    : `vendor/${id}/`;
  const nameOf = ({ path }: FileChange) =>
    path.startsWith(lead)
      ? path.slice(lead.length)
      : path.replace(`vendor/${id}/`, "");
  const files = changes.filter((file) => nameOf(file) !== LOCK);
  const runs = (file: FileChange) =>
    file.change !== "remove" &&
    (isScript(nameOf(file)) ||
      (file.executable ??
        !!entry?.files?.find((f) => file.path === `vendor/${id}/${f.path}`)
          ?.executable));
  const leaves: Leaf[] = files.map((file) => ({
    path: nameOf(file),
    run: runs(file),
    mark: amount(file),
  }));
  // 先看脚本：它会真的运行。
  const shown =
    files.find((file) => nameOf(file) === at) ??
    files.find(runs) ??
    files.find((file) => isMarkdown(file.path)) ??
    files[0];
  const { binaries } = source;

  async function store() {
    const outcome = await saving.act<Written>("vendor.update", {
      ...{ id, commit: source.commit, plan: update!.plan },
      ...(branch !== undefined && { branch }),
    });
    // 看过的和要存的已经不是一回事，得重新看。
    if (outcome.status === "stale") {
      setStale(true);
      forget(id);
    }
    if (outcome.status !== "done") return;
    forget(id);
    onDone({
      what: same
        ? `以后跟作者的${oneLine(branchText(branch ?? ""))}`
        : `换成 ${short(source.commit)} 了`,
      saved: [{ written: outcome.data, preview: update }],
    });
  }
  return (
    <div className="page">
      <Head
        back={crumb}
        name={same ? "版本没有变" : `新版本改了 ${files.length} 个文件`}
      >
        <p className="mid">
          {oneLine(repoName(source.repo))}
          {!same && (
            <>
              ，从 <span className="mono">{short(source.from_commit)}</span>{" "}
              换到 <span className="mono">{short(source.commit)}</span>
            </>
          )}
        </p>
      </Head>
      {(moved || binaries.length > 0) && (
        <Strip>
          <div className="block">
            {moved && <Following branch={branch} follows={follows} />}
            {binaries.length > 0 && (
              <p>
                <span className="mark">
                  有 {binaries.length} 个文件不是文字，这里看不出内容：
                </span>
                <span className="mono">{binaries.map(oneLine).join("、")}</span>
              </p>
            )}
          </div>
        </Strip>
      )}
      <div className="with-tree">
        <Tree
          label="改了的文件"
          files={leaves}
          at={shown ? nameOf(shown) : ""}
          onPick={setAt}
        />
        <section
          className="pane"
          aria-label={shown ? oneLine(nameOf(shown)) : "改动"}
        >
          {shown && (
            <Strip>
              <span className="mono grow clip">{oneLine(nameOf(shown))}</span>
              {shown.executable === false && (
                <span className="mid fixed">以后不能直接运行</span>
              )}
              {runs(shown) && (
                <span className="mark fixed">这是脚本，agent 会运行它</span>
              )}
            </Strip>
          )}
          <div className="body scroll pad">
            {!shown ? (
              <p className="sub">文件都没有变。</p>
            ) : shown.diff ? (
              <Diff diff={visible(shown.diff)} code={!isMarkdown(shown.path)} />
            ) : (
              <p className="sub">
                {shown.unavailable
                  ? HIDDEN[shown.unavailable]
                  : "内容没变，只变了能不能直接运行。"}
              </p>
            )}
            {shown?.truncated && <p className="sub">太长，后面的没有显示。</p>}
          </div>
        </section>
      </div>
      {(more || saving.trouble) && (
        <div className="drawer scroll">
          <Trouble saving={saving} />
          {more && <ImpactOf preview={update} library={false} code />}
        </div>
      )}
      <div className="foot-bar">
        <div className="msg on" role="status">
          <span className="line">
            <span className="clip">
              {busy
                ? "正在更新…"
                : !editable
                  ? READ_ONLY
                  : `${reachText(update).replace("保存", "更新")}${update.assurance === "owner" ? "，更新时要按指纹" : ""}`}
            </span>
            <TextButton aria-expanded={more} onClick={() => setMore(!more)}>
              {more ? "收起" : "看是哪几份"}
            </TextButton>
          </span>
        </div>
        <Button kind="txt" disabled={busy} onClick={back}>
          先不更新
        </Button>
        {editable && (
          <Button
            kind="pri"
            icon={update.assurance === "owner" ? "finger" : undefined}
            disabled={busy}
            onClick={() => void store()}
          >
            {busy ? "正在更新…" : same ? "以后跟这个分支" : "更新"}
          </Button>
        )}
      </div>
    </div>
  );
}
