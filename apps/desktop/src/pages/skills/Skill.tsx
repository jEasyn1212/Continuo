import { useEffect, useMemo, useState } from "react";
import { ErrorNotice, oneLine, ServiceError, visible } from "../../common";
import { useEntry, type Item } from "../../data";
import {
  Back,
  Bones,
  Button,
  Empty,
  Head,
  Icon,
  More,
  Prose,
  Reused,
  Strip,
  TextButton,
  type MenuItem,
} from "../../design";
import { useText } from "../../common/entry/text";
import type { Entry, Pin } from "../../common/entry/types";
import { join, split } from "../../common/entry/words";
import { to, useGo, useGoAfter } from "../../shell/route";
import {
  Choose,
  EditorBar,
  emptied,
  Encrypt,
  READ_ONLY,
  Remove,
  Rename,
  Settings,
  useEditing,
  useView,
  valueIn,
  ViewSwitch,
  Who,
  withValue,
  type After,
} from "../entry";
import {
  HEAD,
  isMarkdown,
  isScript,
  NewFile,
  pathsOf,
  RemoveFile,
  RenameFile,
  Tree,
  type Leaf,
} from "./files";
import { Source } from "./Source";
import { hasNew, lookOf, repoName, short, useUpdates } from "./updates";

type Box = "file" | "name" | "lock" | "remove" | "source";
/** 正在加、还没存的文件。 */
interface Fresh {
  path: string;
  run: boolean;
}

/** 一个技能：名字、给谁用、来自哪里，左边是文件，右边是打开的那个。 */
export function Skill({
  row,
  path,
  update,
  editable,
  first,
  writing,
  onRenamed,
  onEncrypted,
  onRemoved,
}: {
  row: Item;
  /** 打开的是哪个文件；空的是说明。 */
  path: string;
  /** 「看看新版本」的地址。 */
  update: string;
  editable: boolean;
  /** 打开时先说的：刚新建、刚添加、刚改名。 */
  first: After | null;
  writing?: boolean;
  onRenamed: (after: After, id: string) => void;
  onEncrypted: (after: After) => void;
  onRemoved: (what: string) => void;
}) {
  const { id } = row;
  const at = path || HEAD;
  const go = useGo();
  const goAfter = useGoAfter();
  const read = useEntry("skill", id);
  const entry = read.data;
  const newer = hasNew(lookOf(useUpdates(), row));
  const [box, setBox] = useState<Box | null>(null);
  const [dirty, setDirty] = useState(false);
  const [raw, setRaw] = useState(false);
  const [fresh, setFresh] = useState<Fresh | null>(null);
  /** 在哪个文件上刚做完什么；换一个文件就不再说。 */
  const [told, setTold] = useState(first && { at: HEAD, after: first });
  useEffect(() => {
    setTold((t) => (t?.at === at ? t : null));
    setFresh((f) => (f?.path === at ? f : null));
  }, [at]);
  const say = (after: After) => setTold({ at, after });

  const mine = editable && !row.vendor;
  const wait = dirty ? "（先保存）" : "…";
  const hrefOf = (file: string) =>
    to("skills", id, ...(file === HEAD ? [] : file.split("/")));
  /** 换到另一个文件，顶掉现在这个地址：它已经不在了，或者只是还没存。 */
  const swap = (file: string) => void goAfter(hrefOf(file), { replace: true });
  const paths = useMemo(() => entry && pathsOf(entry), [entry]);
  const files: Leaf[] = [...(paths ?? [])].map(([path, { executable }]) => ({
    path,
    run: executable || isScript(path),
  }));
  if (fresh && !files.some((f) => f.path === fresh.path))
    files.push({ ...fresh, mark: "还没存" });
  // 别处删掉了，写到一半的还在。
  else if (dirty && !files.some((f) => f.path === at))
    files.push({ path: at, mark: "不在了" });
  const programs = files.filter((f) => f.run).length;
  const shown = fresh?.path === at ? fresh : null;

  const items: MenuItem[] = [
    mine && {
      text: `加一个文件${wait}`,
      disabled: dirty || !entry,
      onSelect: () => setBox("file"),
    },
    mine && {
      text: raw && at === HEAD ? "收起开头的设置" : "改开头的设置",
      disabled: dirty && at !== HEAD,
      onSelect: () => {
        setRaw(!(raw && at === HEAD));
        void go(hrefOf(HEAD));
      },
    },
    row.vendor && {
      text: "来源和更新…",
      disabled: !entry?.pins,
      onSelect: () => setBox("source"),
    },
    editable && {
      text: `改英文名${wait}`,
      disabled: dirty,
      onSelect: () => setBox("name"),
    },
    // 别人写的要和来源一致，加密了就没法再更新。
    mine && {
      text: `加密${wait}`,
      disabled: dirty,
      onSelect: () => setBox("lock"),
    },
    editable && "-",
    editable && {
      text: `删掉${wait}`,
      disabled: dirty,
      onSelect: () => setBox("remove"),
    },
  ];
  const close = () => setBox(null);
  return (
    <div className="page">
      <Head
        back={<Back href={to("skills")}>技能</Back>}
        name={oneLine(row.title)}
        end={
          <>
            {newer && editable && (
              <Button kind="pri" onClick={() => void go(update)}>
                看看新版本
              </Button>
            )}
            <More items={items} />
          </>
        }
      >
        <Who row={row} locked={dirty} editable={editable} onSaved={say} />
        {entry?.pins && (
          <Origin pins={entry.pins} onLook={() => setBox("source")} />
        )}
      </Head>
      {row.unreadable && (
        <Strip>
          <p>
            <span className="mark">{oneLine(row.unreadable)}。</span>
            改好以前先不写进 agent，agent 里现有的那份不动。
            {row.vendor
              ? "别人写的在这里不能改，等作者改好再更新。"
              : "在「⋯」里点「改开头的设置」就能改。"}
          </p>
        </Strip>
      )}
      <div className="with-tree">
        <Tree label="这个技能的文件" files={files} at={at} href={hrefOf}>
          {mine && entry && (
            <button
              type="button"
              className="row link"
              disabled={dirty}
              onClick={() => setBox("file")}
            >
              <Icon name="plus" />
              加一个文件
            </button>
          )}
        </Tree>
        <section
          className="pane"
          aria-label={at === HEAD ? "说明" : oneLine(at)}
        >
          <Content
            key={at}
            row={row}
            entry={entry}
            stored={paths?.get(at)}
            headError={read.error}
            headAgain={read.reload}
            at={at}
            fresh={shown}
            can={mine}
            raw={raw && at === HEAD}
            told={told?.at === at ? told.after : null}
            writing={writing}
            idle={
              !entry
                ? ""
                : !editable
                  ? READ_ONLY
                  : row.vendor
                    ? `别人写的，这里只能看${programs ? `，里面有 ${programs} 个脚本` : ""}`
                    : `${files.length} 个文件${programs ? `，${programs} 个脚本` : ""}`
            }
            onDirty={setDirty}
            onAdded={() => setFresh(null)}
            onStopped={() => {
              setFresh(null);
              swap(HEAD);
            }}
            onMoved={(next, after) => {
              setTold({ at: next, after });
              swap(next);
            }}
          />
        </section>
      </div>
      {box === "file" && entry && (
        <NewFile
          entry={entry}
          onClose={close}
          onDone={(file) => {
            close();
            setFresh(file);
            void goAfter(hrefOf(file.path));
          }}
        />
      )}
      {box === "source" && entry?.pins && (
        <Source
          row={row}
          pins={entry.pins}
          onClose={close}
          onFound={() => void go(update)}
        />
      )}
      {box === "name" && (
        <Rename row={row} onClose={close} onDone={onRenamed} />
      )}
      {box === "lock" && (
        <Encrypt
          row={row}
          onClose={close}
          onDone={(after) => {
            close();
            onEncrypted(after);
          }}
        />
      )}
      {box === "remove" && (
        <Remove
          row={row}
          onClose={close}
          onDone={(after) => onRemoved(after.what)}
        />
      )}
    </div>
  );
}

/** 谁写的、哪一版、什么许可。 */
function Origin({ pins, onLook }: { pins: Pin[]; onLook: () => void }) {
  const [{ repo, commit, license }] = pins;
  return (
    <p className="mid">
      <TextButton onClick={onLook}>{oneLine(repoName(repo))}</TextButton>{" "}
      写的，版本 <span className="mono">{oneLine(short(commit))}</span>，
      {license === "UNKNOWN" ? (
        <span className="mark">没写许可，能不能用要问作者</span>
      ) : (
        `${oneLine(license)} 许可`
      )}
      {pins.length > 1 && `。存了 ${pins.length} 份，给不同的 agent`}
    </p>
  );
}

/** 打开的那个文件：看、写、保存，和文件自己的「⋯」。 */
function Content({
  row,
  entry,
  stored,
  headError,
  headAgain,
  at,
  fresh,
  can: mine,
  raw,
  told,
  writing,
  idle,
  onDirty,
  onAdded,
  onStopped,
  onMoved,
}: {
  row: Item;
  /** 说明，里面也有文件清单。 */
  entry: Entry | undefined;
  /** 这个文件在清单里的那一行。 */
  stored: NonNullable<Entry["files"]>[number] | undefined;
  headError: unknown;
  headAgain: () => void;
  at: string;
  fresh: Fresh | null;
  can: boolean;
  raw: boolean;
  told: After | null;
  writing?: boolean;
  idle: string;
  onDirty: (dirty: boolean) => void;
  /** 新加的存好了。 */
  onAdded: () => void;
  onStopped: () => void;
  /** 改了名或者删掉了，接着看哪个。 */
  onMoved: (path: string, after: After) => void;
}) {
  const { id } = row;
  const main = at === HEAD;
  // 别人写的要先有清单，才知道它放在哪个文件夹里。
  const early = row.vendor && !entry;
  const own = useEntry(
    "skill",
    main || fresh || early ? null : id,
    stored?.path ?? at,
  );
  const read =
    main || early ? { data: entry, error: headError, reload: headAgain } : own;
  const blank = useMemo(() => entry && { ...entry, content: "" }, [entry]);
  const draft = useText(fresh ? blank : read.data);
  const gone =
    read.error instanceof ServiceError && read.error.code === "not_found";
  const isText = typeof draft.base?.content === "string";
  const can = mine && isText;
  const readable = isMarkdown(at);
  const [view, setView] = useView(can && readable && !fresh, writing);
  const text = draft.base ? draft.text : "";
  const { meta, body } = main ? split(text) : { meta: "", body: text };
  const about = valueIn(meta, "description");
  const title = oneLine(row.title);
  const run = !!stored?.executable;

  const editing = useEditing({
    draft,
    dirty: draft.dirty || !!fresh,
    edit: {
      ...{ kind: "skill", id, content: draft.text },
      ...(!main && { path: at }),
      ...(fresh?.run && { executable: true }),
    },
    before: fresh
      ? undefined
      : { ...(!main && { path: at }), content: draft.base?.content ?? "" },
    gone,
    label: main ? `「${title}」` : `「${title}」的 ${oneLine(at)}`,
    problem: !text
      ? "还是空的，写点什么再存"
      : main && emptied(meta, "description")
        ? "写上什么时候用它"
        : "",
    first: told,
    what: fresh ? "加好了，记得在说明里写上什么时候用它" : undefined,
    onSaved: () => fresh && onAdded(),
    onDrop: () => fresh && onStopped(),
  });
  const { busy, dirty, torn, say, saving } = editing;
  // 名字下面改了给谁用、改了文件名，也在这一条上说。
  useEffect(() => {
    if (told) say(told);
  }, [told, say]);
  useEffect(() => {
    onDirty(dirty);
    return () => onDirty(false);
  }, [dirty, onDirty]);
  const [box, setBox] = useState<"name" | "remove" | null>(null);

  if (gone && !dirty)
    return (
      <Empty title="没有这个文件">
        可能在别处删掉或改名了。在左边选一个接着看。
      </Empty>
    );
  const write = can && !torn && (!readable || !!fresh || view === "write");
  const edit = (next: string) =>
    draft.edit(main ? join(text, meta, next) : next);

  /** 能不能直接运行也是一次保存：内容不变，照样确认，照样能撤销。 */
  async function turn() {
    if (!draft.base) return;
    const same = { path: at, content: draft.text };
    const expected = draft.base.version;
    const ran = await saving.save([
      async () => ({
        write: {
          ...{ kind: "skill", id, expected },
          ...same,
          executable: !run,
        },
        before: { ...same, executable: run },
      }),
    ]);
    if (ran.status !== "done") return;
    draft.saved(ran.saved[0].written.version);
    say({ what: run ? "改成只能看了" : "改成能运行了", ...ran });
  }
  const wait = dirty ? "（先保存）" : "…";
  const settled = mine && !fresh && !gone && !!entry;
  return (
    <>
      {main ? (
        <Strip>
          <span className="sub fixed">什么时候用</span>
          {write && about !== null ? (
            <input
              className="in"
              aria-label="什么时候用"
              value={about}
              disabled={busy}
              onChange={(event) =>
                draft.edit(
                  join(
                    text,
                    withValue(meta, "description", event.target.value),
                    body,
                  ),
                )
              }
            />
          ) : (
            <span className="grow">
              {oneLine(about || row.description || "") || (isText && "没有写")}
            </span>
          )}
          {can && !torn && <ViewSwitch view={view} onChange={setView} />}
        </Strip>
      ) : (
        <Strip>
          <span className="mono grow clip" title={at}>
            {oneLine(at)}
          </span>
          {(fresh?.run ?? run) && (
            <span className="mid fixed">agent 能直接运行</span>
          )}
          {can && readable && !fresh && !torn && (
            <ViewSwitch view={view} onChange={setView} />
          )}
          {settled && (
            <More
              label="这个文件"
              items={[
                can && {
                  text: `${run ? "改成只能看" : "改成能运行"}${dirty ? wait : ""}`,
                  disabled: dirty || busy,
                  onSelect: () => void turn(),
                },
                can && {
                  text: `改名${wait}`,
                  disabled: dirty || busy,
                  onSelect: () => setBox("name"),
                },
                can && "-",
                {
                  text: `删掉这个文件${wait}`,
                  disabled: dirty || busy,
                  onSelect: () => setBox("remove"),
                },
              ]}
            />
          )}
        </Strip>
      )}
      {read.error !== undefined && !gone && (
        <Strip>
          <Reused>
            <ErrorNotice error={read.error} retry={read.reload} />
          </Reused>
        </Strip>
      )}
      {torn ? (
        <Choose draft={draft} code={!readable} />
      ) : (
        <>
          {write && raw && (
            <Settings
              meta={meta}
              note="每行一项。name 是名字，description 说明什么时候用，别的照 agent 自己的写法，加了会多确认一次。"
              disabled={busy}
              onChange={(next) => draft.edit(join(text, next, body))}
            />
          )}
          <div className="body scroll">
            {isText ? (
              write ? (
                <textarea
                  className={readable ? "write" : "write code"}
                  aria-label={main ? "说明的正文" : `${oneLine(at)} 的内容`}
                  autoFocus={!!fresh}
                  value={body}
                  disabled={busy}
                  spellCheck={false}
                  onChange={(event) => edit(event.target.value)}
                />
              ) : (
                <div className="doc">
                  {!body.trim() ? (
                    <p className="sub">还是空的。</p>
                  ) : readable ? (
                    <Prose text={visible(body)} />
                  ) : (
                    <pre className="src" tabIndex={0}>
                      {visible(body)}
                    </pre>
                  )}
                </div>
              )
            ) : read.data ? (
              <p className="doc mid">
                {read.data.unavailable === "too_large"
                  ? "这个文件太大，这里不显示。"
                  : "这不是文字文件，这里不显示。"}
                {mine &&
                  "也不能改，只能删掉。要换内容，直接换掉库文件夹里的这个文件。"}
              </p>
            ) : (
              read.error === undefined && (
                <div className="doc">
                  <Bones rows={6} cols />
                </div>
              )
            )}
          </div>
        </>
      )}
      <EditorBar
        editing={editing}
        code={!readable}
        idle={
          idle &&
          idle + (can && readable && view === "read" ? "，按 ⌘E 开始写" : "")
        }
        {...(fresh && { saveLabel: "加上", dropLabel: "不加了" })}
      />
      {box === "name" && entry && (
        <RenameFile
          entry={entry}
          path={at}
          content={draft.text}
          onClose={() => setBox(null)}
          onDone={onMoved}
        />
      )}
      {box === "remove" && entry && (
        <RemoveFile
          entry={entry}
          path={at}
          onClose={() => setBox(null)}
          onDone={(after) => onMoved(HEAD, after)}
        />
      )}
    </>
  );
}
