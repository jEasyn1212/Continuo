import { useState } from "react";
import {
  call,
  ErrorNotice,
  Fold,
  MarkdownView,
  oneLine,
  Panel,
  ServiceError,
  useConnection,
  visible,
} from "../common";
import { editable as formFits } from "./ConnectionForm";
import { Editor, useText } from "./Editor";
import { Manage } from "./Manage";
import { useKept } from "./reading";
import { CopyText } from "./Reads";
import type { Composition, Entry, Kind, Row } from "./types";
import type { Done } from "./acting";
import { Source } from "./Source";
import { Uses } from "./Uses";
import { KINDS, split } from "./words";

export function useEditable() {
  const { can } = useConnection();
  return can("library.preview") === "ready" && can("library.write") === "ready";
}

/** One entry: its text, where it is used, and what else can be done with it. */
export function EntryView({
  row,
  entries,
  sets,
  composition,
  when,
  reread,
  onRead,
  onDone,
}: {
  row: Row & { kind: Kind };
  entries: Row[];
  sets: Row[];
  composition: Composition | undefined;
  when: string;
  reread: () => void;
  onRead: (target: string) => void;
  onDone: (done: Done, id: string | null) => void;
}) {
  const { kind, id } = row;
  const editable = useEditable();
  const read = useKept<Entry>(`${kind}/${id}`, when, () =>
    call<Entry>("library.read", { kind, id }),
  );
  const draft = useText(read.data);
  const gone =
    read.error instanceof ServiceError && read.error.code === "not_found";
  const entry = read.data;
  const text = typeof entry?.content === "string";
  const writable =
    editable && text && !row.vendor && (kind !== "mcp" || formFits(entry));
  const content = entry?.content ?? "";
  const manual = row.sets.some((s) => s.use === "manual");
  if (gone && !draft.dirty)
    return (
      <Panel title={oneLine(row.title)}>
        <p role="status">
          这一条已经不在库里了，可能在别处被删除或改名。从列表里选别的条目继续看。
        </p>
      </Panel>
    );
  return (
    <>
      <Panel
        title={oneLine(row.title)}
        aside={
          <span className="library-row-end">
            {manual && text && (
              <CopyText text={split(content).body} label="复制正文" />
            )}
            {row.encrypted && <span className="tag">整份加密</span>}
            {row.vendor && <span className="tag">第三方快照</span>}
            <span className="tag">{KINDS[kind].name}</span>
          </span>
        }
      >
        <p className="muted">
          编号 {id}
          {row.description && ` · ${oneLine(row.description)}`}
        </p>
        {row.unreadable && (
          <p className="warn-text">
            {row.unreadable}。改好之前先不写进 agent，agent 里现有的那份不动。
            {row.vendor
              ? "第三方技能要和来源一致，这里不能改，等来源改好再更新。"
              : ""}
          </p>
        )}
        {read.error !== undefined && !gone && (
          <ErrorNotice error={read.error} retry={read.reload} />
        )}
        {!entry ? (
          read.loading && <p role="status">正在读取…</p>
        ) : row.encrypted ? (
          <p>
            这一条整份加密了，这里不显示标题和正文，也不能修改。能看到的只有编号和它用在哪。
          </p>
        ) : entry.content === null ? (
          <p>
            {entry.unavailable === "too_large"
              ? "内容太长，这里不显示。"
              : "这不是文字内容，这里不显示。"}
          </p>
        ) : writable ? (
          draft.base && (
            <Editor
              entry={entry}
              draft={draft}
              when={when}
              gone={gone}
              reread={reread}
            />
          )
        ) : kind === "mcp" ? (
          <Connection entry={entry} fits={!editable} />
        ) : (
          <>
            <p className="muted">
              {row.vendor
                ? "这是别人写的技能，库里存的是核对过的快照，所以只能看，不能改。要换新版本，用下面的「来源和更新」。"
                : "网页没有开启保存和本机配置权限，这里只能看。重启 Continuo Web 并加上 --allow-writes --allow-admin 就能改。"}
            </p>
            <MarkdownView text={visible(content)} />
          </>
        )}
      </Panel>
      {!gone && entry?.files && entry.files.length > 1 && (
        <Files id={id} files={entry.files} when={when} />
      )}
      {!gone && entry?.pins && (
        <Source id={id} title={row.title} pins={entry.pins} reread={reread} />
      )}
      {!gone && (
        <Uses
          row={row}
          sets={sets}
          composition={composition}
          when={when}
          locked={draft.dirty}
          editable={editable}
          reread={reread}
          onRead={onRead}
        />
      )}
      {!gone && editable && (
        <Manage
          row={row}
          entries={entries}
          sets={sets}
          when={when}
          locked={draft.dirty}
          reread={reread}
          onDone={onDone}
        />
      )}
    </>
  );
}

/** A connection the page may not change, or that the form does not fit. Secrets are only ever references in it. */
function Connection({ entry, fits }: { entry: Entry; fits: boolean }) {
  const { transport, url, command, args } = (entry.fields ?? {}) as {
    transport?: string;
    url?: string;
    command?: string;
    args?: string[];
  };
  const facts: [string, string | undefined][] = [
    ["连接方式", transport === "stdio" ? "在本机启动程序" : transport],
    ["地址", url],
    ["启动命令", command && [command, ...(args ?? [])].join(" ")],
  ];
  return (
    <>
      <dl className="facts">
        {facts.map(
          ([name, value]) =>
            value && (
              <div key={name}>
                <dt>{name}</dt>
                <dd>
                  <code>{oneLine(value)}</code>
                </dd>
              </div>
            ),
        )}
      </dl>
      <Fold title="完整设置">
        <pre tabIndex={0}>{visible(entry.content ?? "")}</pre>
      </Fold>
      <p className="muted">
        {fits
          ? "网页没有开启保存和本机配置权限，这里只能看。重启 Continuo Web 并加上 --allow-writes --allow-admin 就能改。"
          : "这个文件的写法比较特别，从表单保存会丢掉一部分，所以这里只能看。要改的话，请直接编辑知识库文件夹里的这个文件。"}
      </p>
    </>
  );
}

function Files({
  id,
  files,
  when,
}: {
  id: string;
  files: NonNullable<Entry["files"]>;
  when: string;
}) {
  const [path, setPath] = useState<string | null>(null);
  const read = useKept<Entry>(path && `file ${id}/${path}`, when, () =>
    call<Entry>("library.read", { kind: "skill", id, path }),
  );
  return (
    <Panel title="技能里的文件">
      <ul className="rows">
        {files.map((file) => (
          <li key={file.path}>
            <code>{oneLine(file.path)}</code>
            <span className="library-row-end">
              {file.executable && <span className="tag warn">可执行</span>}
              <button
                type="button"
                aria-expanded={path === file.path}
                aria-label={`${path === file.path ? "收起" : "看"} ${file.path}`}
                onClick={() => setPath(path === file.path ? null : file.path)}
              >
                {path === file.path ? "收起" : "看内容"}
              </button>
            </span>
            {path === file.path && (
              <div className="library-wide">
                {read.error !== undefined ? (
                  <ErrorNotice error={read.error} retry={read.reload} />
                ) : !read.data ? (
                  <p role="status">正在读取…</p>
                ) : read.data.content === null ? (
                  <p className="muted">这不是文字，或者太长，这里不显示。</p>
                ) : (
                  <pre className="library-source" tabIndex={0}>
                    {visible(read.data.content)}
                  </pre>
                )}
              </div>
            )}
          </li>
        ))}
      </ul>
      <p className="muted">这里只能改技能说明（SKILL.md），其他文件只能看。</p>
    </Panel>
  );
}
