import { useState } from "react";
import { oneLine } from "../../common";
import { useRefresh } from "../../data";
import {
  Button,
  Check,
  Facts,
  Field,
  Fold,
  Icon,
  Modal,
  rowKeys,
} from "../../design";
import { useImpact, type Impact } from "../../common/entry/reading";
import type { Entry, Written } from "../../common/entry/types";
import {
  ImpactOf,
  ImpactState,
  Trouble,
  useSaving,
  type After,
} from "../entry";

/** 技能的说明，每个技能都有。 */
export const HEAD = "SKILL.md";
export const isMarkdown = (path: string) => /\.(md|markdown)$/i.test(path);
/** 和库里认脚本用同一套：放在 scripts/ 里的，或者看后缀。 */
export const isScript = (path: string) =>
  /(^|\/)scripts\//.test(path) ||
  /\.(sh|bash|zsh|fish|py|rb|pl|js|mjs|cjs|ts|mts|ps1|bat|cmd|exe|bin|so|dylib|dll)$/i.test(
    path,
  );
const folderOf = (path: string) => path.slice(0, path.lastIndexOf("/") + 1);

/**
 * 别人写的技能，每份都放在自己的文件夹里（`default/…`）。只有一份时不写出来；存了几份的，
 * 打开的是主要那份的说明，别的照原样列。
 */
export function pathsOf({ id, vendor, path, files = [] }: Entry) {
  const lead = vendor ? path.slice(`vendor/${id}/`.length, -HEAD.length) : "";
  const one = files.every((f) => f.path.startsWith(lead));
  /** 显示的 → 接口认的。 */
  return new Map(
    files.map((f) => [
      one || f.path === lead + HEAD ? f.path.slice(lead.length) : f.path,
      f,
    ]),
  );
}

export interface Leaf {
  path: string;
  /** 脚本，agent 用这个技能时会运行它。 */
  run?: boolean;
  mark?: string;
}
/** 文件树：说明在最上面，再是没放进文件夹的，再是一个个文件夹。 */
export function Tree({
  label,
  files,
  at,
  href,
  onPick,
  children,
}: {
  label: string;
  files: Leaf[];
  at: string;
  /** 每个文件有自己的地址时用；没有就给 `onPick`。 */
  href?: (path: string) => string;
  onPick?: (path: string) => void;
  children?: React.ReactNode;
}) {
  const folders = [...new Set(files.map((f) => folderOf(f.path)))].sort();
  const row = ({ path, run, mark }: Leaf) => {
    const inside = (
      <>
        <Icon name={run ? "run" : "file"} />
        <span className="clip">
          {path === HEAD ? "说明" : oneLine(path.slice(folderOf(path).length))}
        </span>
        {run && <span className="vh">（脚本）</span>}
        {mark && <span className="sub small note">{mark}</span>}
      </>
    );
    const rest = {
      className: "row",
      "data-row": true,
      title: path,
      "aria-current": path === at ? ("true" as const) : undefined,
    };
    return href ? (
      <a key={path} href={href(path)} {...rest}>
        {inside}
      </a>
    ) : (
      <button key={path} type="button" onClick={() => onPick?.(path)} {...rest}>
        {inside}
      </button>
    );
  };
  return (
    <nav
      className="tree scroll"
      aria-label={label}
      data-rows
      onKeyDown={rowKeys}
    >
      {folders.map((folder) => (
        <div key={folder}>
          {folder && <p className="dir">{oneLine(folder.slice(0, -1))}</p>}
          {files
            .filter((f) => folderOf(f.path) === folder)
            .sort(
              (a, b) =>
                Number(b.path === HEAD) - Number(a.path === HEAD) ||
                a.path.localeCompare(b.path),
            )
            .map(row)}
        </div>
      ))}
      {children}
    </nav>
  );
}

const Reaching = ({ impact }: { impact: Impact }) => (
  <>
    <ImpactState impact={impact} />
    {impact.fresh && impact.data && (
      <Fold title="看会改哪些文件">
        <ImpactOf preview={impact.data} code />
      </Fold>
    )}
  </>
);
const nameField = (
  value: string,
  wrong: string,
  note: string,
  disabled: boolean,
  onChange: (path: string) => void,
) => (
  <Field label="文件名" wrong={wrong} note={note}>
    <input
      className="in mono"
      data-autofocus
      aria-label="文件名"
      aria-invalid={!!wrong}
      placeholder="scripts/run.sh"
      value={value}
      disabled={disabled}
      spellCheck={false}
      autoCapitalize="off"
      autoCorrect="off"
      onChange={(event) => onChange(event.target.value.trim().normalize("NFC"))}
    />
  </Field>
);
const TAKEN = "已经有这个文件了，换个名字。";

/** 加一个文件：这里只起名字，内容在后面写，写好一起存，只确认一次。 */
export function NewFile({
  entry,
  onClose,
  onDone,
}: {
  entry: Entry;
  onClose: () => void;
  onDone: (file: { path: string; run: boolean }) => void;
}) {
  const { when } = useRefresh();
  const [path, setPath] = useState("");
  const [run, setRun] = useState(false);
  const taken = !!entry.files?.some((f) => f.path === path);
  // 名字行不行，本机服务说了算（只差大小写的、放到外面去的都不收）。空文件它也不收，拿一个空行去问。
  const impact = useImpact(
    path && !taken
      ? {
          ...{ action: "write", kind: "skill", id: entry.id, path },
          ...{ content: "\n", expected: entry.version },
        }
      : null,
    when,
    300,
  );
  return (
    <Modal
      title="加一个文件"
      onCancel={onClose}
      actions={
        <>
          <Button onClick={onClose}>取消</Button>
          <Button
            kind="pri"
            disabled={!impact.fresh}
            onClick={() => onDone({ path, run })}
          >
            去写内容
          </Button>
        </>
      }
    >
      <div className="form">
        {nameField(
          path,
          taken ? TAKEN : "",
          "要放进文件夹，就连文件夹一起写",
          false,
          setPath,
        )}
        <Field label="">
          <Check checked={run} onChange={() => setRun(!run)}>
            让 agent 能直接运行
            <br />
            <span className="sub small">是脚本才勾，参考资料不用</span>
          </Check>
        </Field>
      </div>
      {path && !taken && <ImpactState impact={impact} />}
      <p className="sub">
        agent 照说明里写的去用它，所以加了以后，要在说明里写上什么时候用。
      </p>
    </Modal>
  );
}

interface FileProps {
  /** 技能现在的样子。 */
  entry: Entry;
  path: string;
  onClose: () => void;
}
export function RenameFile({
  entry,
  path,
  content,
  onClose,
  onDone,
}: FileProps & {
  content: string;
  onDone: (path: string, after: After) => void;
}) {
  const { when } = useRefresh();
  const [value, setValue] = useState(path);
  const saving = useSaving(entry.files);
  const { busy } = saving;
  const taken = value !== path && !!entry.files?.some((f) => f.path === value);
  const write = {
    ...{ kind: "skill", id: entry.id, path: value, from: path, content },
    expected: entry.version,
  };
  const impact = useImpact(
    value && value !== path && !taken && !busy
      ? { action: "write", ...write }
      : null,
    when,
    400,
  );
  return (
    <Modal
      title="给文件改名"
      onCancel={() => busy || onClose()}
      actions={
        <>
          <Button disabled={busy} onClick={onClose}>
            取消
          </Button>
          <Button
            kind="pri"
            disabled={!impact.fresh || busy}
            onClick={async () => {
              const preview = impact.data!;
              const before = { path, from: value, content };
              const ran = await saving.save([
                async () => ({ write, before, preview }),
              ]);
              if (ran.status === "done")
                onDone(value, { what: "名字改好了", ...ran });
            }}
          >
            {busy ? "正在改名…" : "改名"}
          </Button>
        </>
      }
    >
      <div className="form">
        {nameField(
          value,
          taken ? TAKEN : "",
          "说明和连接里提到它的地方要自己改",
          busy,
          setValue,
        )}
      </div>
      {value && value !== path && !taken && !busy && (
        <Reaching impact={impact} />
      )}
      <Trouble saving={saving} />
    </Modal>
  );
}

export function RemoveFile({
  entry,
  path,
  onClose,
  onDone,
}: FileProps & { onDone: (after: After) => void }) {
  const { when } = useRefresh();
  const saving = useSaving(entry.files);
  const { busy } = saving;
  const params = {
    ...{ kind: "skill", id: entry.id, path },
    expected: entry.version,
  };
  const impact = useImpact(busy ? null : { action: "delete", ...params }, when);
  const name = oneLine(path);
  return (
    <Modal
      title={`从「${oneLine(entry.title)}」里删掉 ${name}？`}
      onCancel={() => busy || onClose()}
      actions={
        <>
          <Button data-autofocus disabled={busy} onClick={onClose}>
            取消
          </Button>
          <Button
            kind="pri"
            disabled={!impact.fresh || busy}
            onClick={async () => {
              const preview = impact.data!;
              const outcome = await saving.act<Written>("library.delete", {
                ...params,
                plan: preview.plan,
              });
              if (outcome.status === "done")
                onDone({
                  what: `${name} 删掉了`,
                  saved: [{ written: outcome.data, preview }],
                });
            }}
          >
            {busy ? "正在删…" : "删掉"}
          </Button>
        </>
      }
    >
      <Facts
        items={[
          ["别的内容", "技能里别的文件不动"],
          ["要自己改", "说明和连接里提到它的地方不会跟着改"],
          ["旧内容", "还在 Git 历史里，这里没有恢复的地方"],
        ]}
      />
      {!busy && <Reaching impact={impact} />}
      <Trouble saving={saving} />
    </Modal>
  );
}
