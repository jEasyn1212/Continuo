import { useEffect, useRef, useState } from "react";
import {
  call,
  ErrorNotice,
  oneLine,
  patient,
  ServiceError,
  useConnection,
  useDraft,
  useShell,
  visible,
} from "../../common";
import { configsIn, useConfigs, useLibrary, useRefresh } from "../../data";
import {
  Back,
  Bones,
  Button,
  Diff,
  Empty,
  Facts,
  Field,
  Fold,
  Head,
  Reused,
  TextButton,
} from "../../design";
import { useImpact } from "../../common/entry/reading";
import type { Offer, Preview, Seen, Written } from "../../common/entry/types";
import { to, useGo } from "../../shell/route";
import {
  changesOf,
  idProblem,
  ImpactOf,
  ImpactState,
  notGiven,
  placedNew,
  placing,
  READ_ONLY,
  Trouble,
  useSaving,
  WhoFields,
  type After,
  type Placed,
} from "../entry";
import { HEAD } from "./files";
import { short } from "./updates";

/** 清单里最多列这么多个文件。 */
const SHOWN = 300;
const nameOf = (offer: Offer) => oneLine(offer.name || offer.id);
const list = (texts: string[]) => texts.map(oneLine).join("、");
const amount = (bytes: number) =>
  bytes < 1000
    ? `${bytes} 字节`
    : bytes < 1_000_000
      ? `${Math.round(bytes / 1000)} KB`
      : `${(bytes / 1_000_000).toFixed(1)} MB`;

type Done = (id: string, after: After) => void;

/** 从作者的仓库地址添加：先拉到隔离的地方看，选好、确认过才存。 */
export function Add({ editable, onDone }: { editable: boolean; onDone: Done }) {
  const go = useGo();
  const { can } = useConnection();
  const [link, setLink] = useState("");
  const [seen, setSeen] = useState<Seen | null>(null);
  const [error, setError] = useState<unknown>();
  const [asking, setAsking] = useState(false);
  const running = useRef<AbortController | null>(null);
  useEffect(() => () => running.current?.abort(), []);

  async function look() {
    const asked = new AbortController();
    running.current?.abort();
    running.current = asked;
    setAsking(true);
    setSeen(null);
    setError(undefined);
    try {
      const params = { link: link.trim() };
      const found = await patient(() =>
        call<Seen>("vendor.preview_add", params, asked.signal),
      );
      if (running.current === asked) setSeen(found);
    } catch (e) {
      const stopped = e instanceof ServiceError && e.code === "cancelled";
      if (running.current === asked && !stopped) setError(e);
    }
    if (running.current === asked) setAsking(false);
  }
  const lookable = can("vendor.preview_add");
  const back = <Back href={to("skills")}>技能</Back>;
  if (!editable || lookable !== "ready")
    return (
      <div className="page">
        <Head back={back} name="从 GitHub 添加" />
        <Empty title="这里不能添加">
          {!editable
            ? READ_ONLY
            : lookable === "off"
              ? "看地址里的技能要联网和读这台电脑的配置，这个网页没开。到 App 里添加，或者重启 Continuo Web 并加上 --allow-admin --allow-network。"
              : "这个版本还不能从地址添加。"}
        </Empty>
      </div>
    );
  const source = seen?.source;
  return (
    <div className="page">
      <header className="dh open">
        {back}
        <h1 className="name" tabIndex={-1}>
          从 GitHub 添加
        </h1>
        <form
          className="line from-address"
          onSubmit={(event) => {
            event.preventDefault();
            if (link.trim() && !asking) void look();
          }}
        >
          <input
            className="in mono"
            aria-label="GitHub 地址"
            placeholder="https://github.com/作者/仓库"
            value={link}
            disabled={asking}
            autoFocus
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            onChange={(event) => {
              setLink(event.target.value);
              setError(undefined);
            }}
          />
          {asking ? (
            <Button onClick={() => running.current?.abort()}>停下</Button>
          ) : (
            <Button
              type="submit"
              kind={seen ? "sec" : "pri"}
              disabled={!link.trim()}
            >
              看看里面有什么
            </Button>
          )}
        </form>
        <p className="sub small from-address" role="status">
          {asking ? (
            "正在拉取，慢的时候要几分钟，可以随时停下。"
          ) : source ? (
            <>
              {oneLine(source.name)} 写的（{oneLine(source.host)}），
              {source.tag && `标签 ${oneLine(source.tag)}，`}
              {source.date && `${oneLine(source.date)} 提交的 `}
              <span className="mono" title={oneLine(source.commit)}>
                {oneLine(short(source.commit))}
              </span>
              。以后看新版本就跟
              {source.branch
                ? `「${oneLine(source.branch)}」分支`
                : "作者的默认分支"}
              。
            </>
          ) : (
            "整个仓库、一个技能的文件夹、或者里面 SKILL.md 的地址都行。只是先看，不会存，也不会运行里面的东西。"
          )}
        </p>
      </header>
      {seen ? (
        <Found
          key={`${seen.source.repo} ${seen.source.commit} ${seen.source.folder}`}
          seen={seen}
          onDone={onDone}
          onStop={() => void go(to("skills"))}
        />
      ) : (
        <div className="body">
          {asking && <Bones cols rows={4} label="正在拉取" />}
          {error !== undefined && (
            <div className="form-wide">
              <Reused>
                <ErrorNotice error={error} retry={() => void look()} />
              </Reused>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** 里面有哪些，要哪几个，给谁用。 */
function Found({
  seen: { source, skills, more },
  onDone,
  onStop,
}: {
  seen: Seen;
  onDone: Done;
  onStop: () => void;
}) {
  const { sync } = useShell();
  const { entries } = useLibrary();
  const { grid, known } = useConfigs();
  const { when } = useRefresh();
  const saving = useSaving();
  const { busy } = saving;
  const free = (offer: Offer) => !offer.problem && !offer.stored_as;
  // 只有一个时，地址说的就是它。
  const [first] = useState<Record<string, string>>(() =>
    skills.length === 1 && free(skills[0])
      ? { [skills[0].path]: skills[0].id }
      : {},
  );
  /** 勾上的，各自在库里叫什么。 */
  const [ids, setIds] = useState(first);
  const [at, setAt] = useState(skills[0]?.path);
  const [chosen, setChosen] = useState<Placed | null>(null);
  const [look, setLook] = useState(false);
  useDraft(ids !== first || !!chosen, "从 GitHub 添加");

  const placed = chosen ?? placedNew(grid, "skill");
  const picked = skills.filter((offer) => offer.path in ids);
  const taken = (id: string) =>
    entries.some((e) => e.kind === "skill" && e.id === id);
  function wrong(offer: Offer): string {
    const id = ids[offer.path];
    if (!id) return "起一个英文名。";
    if (offer.taken === "deleted" && id === offer.id)
      return "库里删掉过叫这个的，不能再用，换一个。";
    return (
      idProblem(id, taken) ||
      (picked.some((other) => other !== offer && ids[other.path] === id)
        ? "选中的里面有两个叫这个，换一个。"
        : "")
    );
  }
  function wrongFoot(offer: Offer): string {
    const id = ids[offer.path];
    if (!id) return `请给 ${nameOf(offer)} 起一个英文名`;
    if (offer.taken === "deleted" && id === offer.id)
      return `${nameOf(offer)} 以前删掉过，换一个英文名`;
    if (taken(id)) return `${nameOf(offer)} 和你已有的重名`;
    if (picked.some((other) => other !== offer && ids[other.path] === id))
      return `选中的里面有两个都叫 ${id}`;
    return `${nameOf(offer)} 的英文名不对`;
  }
  const unnamed = picked.find(wrong);
  const changes = changesOf(grid, { kind: "skill", sets: [] }, placed);
  // 添加时能一起放进一份组合；还要放进别的，接着一份一份存。
  const [set, ...rest] = changes;
  const params = {
    link: source.repo,
    branch: source.branch ?? "",
    commit: source.commit,
    skills: picked.map(({ path }) => ({ path, id: ids[path] })),
    ...(set && { set: set.set }),
    ...(set?.place?.only && { only: set.place.only }),
  };
  const impact = useImpact(
    picked.length && !unnamed && known && !busy ? params : null,
    when,
    400,
    "vendor.preview_add",
  );
  const preview = impact.fresh ? impact.data : undefined;
  const shown = skills.find((offer) => offer.path === at);
  const programs = picked.reduce((n, offer) => n + offer.programs, 0);
  const count = grid ? configsIn(grid, placed.given).length : 0;

  function pick(offer: Offer) {
    const { [offer.path]: had, ...others } = ids;
    const next =
      had === undefined ? { ...others, [offer.path]: offer.id } : others;
    setIds(next);
    if (had === undefined) {
      setAt(offer.path);
    } else if (at === offer.path) {
      const remaining = skills.find((s) => s.path in next);
      if (remaining) setAt(remaining.path);
    }
  }
  async function add() {
    if (!preview) return;
    const outcome = await saving.act<Written>("vendor.add", {
      ...params,
      plan: preview.plan,
    });
    if (outcome.status !== "done") return;
    const added = params.skills.map(({ id }) => id);
    const after: After = {
      what:
        added.length > 1
          ? `${added.length} 个技能加好了`
          : `${added[0]} 加好了`,
      saved: [{ written: outcome.data, preview }],
      head: sync?.head,
    };
    if (rest.length) {
      const ran = await saving.save(placing("skill", added, rest));
      after.saved.push(...ran.saved);
      if (ran.status !== "done")
        after.left = { ...notGiven(ran), text: "还有几份没给" };
    }
    onDone(added[0], after);
  }
  if (!skills.length)
    return (
      <Empty title="这个地址里没有技能">
        技能是一个有 SKILL.md 的文件夹。换个地址再看。
      </Empty>
    );
  return (
    <>
      <div className="with-tree offers">
        <div className="scroll found">
          <h2 className="group">
            里面有 {skills.length + more} 个技能，要哪几个
            {more > 0 && `（只列出前 ${skills.length} 个）`}
          </h2>
          <ul aria-label="里面的技能">
            {skills.map((offer) => (
              <li
                key={offer.path}
                className="row two"
                aria-current={offer.path === at ? "true" : undefined}
                onClick={() => setAt(offer.path)}
              >
                <input
                  type="checkbox"
                  className="box"
                  aria-label={`要 ${nameOf(offer)}`}
                  disabled={!free(offer) || busy}
                  checked={offer.path in ids}
                  onFocus={() => setAt(offer.path)}
                  onChange={() => pick(offer)}
                />
                <span className="grow">
                  <span className="t">{nameOf(offer)}</span>
                  <br />
                  <span className="mid">
                    {offer.problem
                      ? `不能添加：${oneLine(offer.problem)}`
                      : offer.stored_as
                        ? "你已经有它了"
                        : offer.description
                          ? oneLine(offer.description)
                          : "作者没写它是做什么的"}
                  </span>
                </span>
                <span className="sub small fixed">
                  {offer.programs ? `${offer.programs} 个脚本` : "只有文字"}
                </span>
              </li>
            ))}
          </ul>
        </div>
        <div className="scroll chosen">
          {shown && (
            <Inside
              offer={shown}
              id={ids[shown.path]}
              wrong={shown.path in ids ? wrong(shown) : ""}
              disabled={busy}
              preview={preview}
              onId={(id) => setIds({ ...ids, [shown.path]: id })}
            />
          )}
          {picked.length > 0 && (
            <div className="block">
              <h2>
                {picked.length === 1
                  ? `把「${nameOf(picked[0])}」给谁用`
                  : picked.length === 2
                    ? `把「${nameOf(picked[0])}」「${nameOf(picked[1])}」给谁用`
                    : `已选的 ${picked.length} 个技能给谁用`}
              </h2>
              {picked.length > 2 && (
                <p className="sub small">
                  包含：{picked.map(nameOf).join("、")}
                </p>
              )}
              <WhoFields
                kind="skill"
                value={placed}
                disabled={busy || !known}
                onChange={setChosen}
              />
            </div>
          )}
        </div>
      </div>
      {(look || saving.trouble || impact.error !== undefined) && (
        <div className="drawer scroll">
          <Trouble saving={saving} />
          {impact.error !== undefined && <ImpactState impact={impact} />}
          {look && preview && <ImpactOf preview={preview} />}
        </div>
      )}
      <div className="foot-bar">
        <div className="msg on" role="status">
          <span className="line">
            <span className="clip">
              {busy
                ? "正在添加…"
                : !picked.length
                  ? "先勾上要的技能"
                  : unnamed
                    ? wrongFoot(unnamed)
                    : impact.error !== undefined
                      ? "算不出会改到哪，先加不了"
                      : `${count ? `加好以后给 ${count} 份配置` : "加好以后只存着，不给 agent"}${programs ? `，里面有 ${programs} 个脚本` : ""}。只加你信得过的`}
            </span>
            {preview && (
              <TextButton aria-expanded={look} onClick={() => setLook(!look)}>
                {look ? "收起" : "看会改哪些文件"}
              </TextButton>
            )}
          </span>
        </div>
        <Button kind="txt" disabled={busy} onClick={onStop}>
          不加了
        </Button>
        <Button
          kind="pri"
          icon={preview?.assurance === "owner" ? "finger" : undefined}
          disabled={!preview || busy}
          onClick={() => void add()}
        >
          {busy
            ? "正在添加…"
            : picked.length > 1
              ? `添加 ${picked.length} 个`
              : "添加"}
        </Button>
      </div>
    </>
  );
}

const NEEDS: Record<string, string> = {
  software: "软件",
  environment: "环境",
  tools: "agent 的工具",
  file: "软件清单在这个文件里",
};
const KINDS: Partial<Record<Offer["files"][number]["kind"], string>> = {
  program: "脚本",
  binary: "不是文字",
  link: "链接",
};
/** 一个技能里有什么：会做什么、会不会运行程序、要先装什么、有哪些文件。 */
function Inside({
  offer,
  id,
  wrong,
  disabled,
  preview,
  onId,
}: {
  offer: Offer;
  /** 勾上了才有。 */
  id: string | undefined;
  wrong: string;
  disabled: boolean;
  /** 勾上、算好影响以后，能看到说明全文。 */
  preview: Preview | undefined;
  onId: (id: string) => void;
}) {
  const of = (kind: string) =>
    offer.files.filter((f) => f.kind === kind).map((f) => f.path);
  const some = (paths: string[]) =>
    `${list(paths.slice(0, 5))}${paths.length > 5 ? " 等" : ""}`;
  const programs = of("program");
  const binaries = of("binary");
  const head = preview?.changes.find(
    ({ path }) => path.startsWith(`vendor/${id}/`) && path.endsWith(`/${HEAD}`),
  );
  return (
    <section className="block" aria-label={nameOf(offer)}>
      <h2>{nameOf(offer)}</h2>
      {offer.stored_as ? (
        <p>
          你已经有它了，叫「{oneLine(offer.stored_as)}」。要换新版本，
          <a className="link" href={to("skills", offer.stored_as)}>
            打开它
          </a>
          ，在「来源和更新」里看。
        </p>
      ) : offer.problem ? (
        <p className="mark">不能添加：{oneLine(offer.problem)}</p>
      ) : (
        id === undefined && <p className="sub">还没勾选，勾上左边才会添加。</p>
      )}
      <Facts
        items={[
          [
            "会做什么",
            offer.description
              ? oneLine(offer.description)
              : "作者没写，看看里面的内容再定",
          ],
          [
            "脚本",
            programs.length ? (
              <>
                有 {programs.length} 个，agent 用它时会运行：
                <span className="mono">{some(programs)}</span>
              </>
            ) : (
              "没有"
            ),
          ],
          binaries.length > 0 && [
            "看不出的",
            <>
              {binaries.length} 个文件不是文字：
              <span className="mono">{some(binaries)}</span>
            </>,
          ],
          [
            "要先装",
            offer.needs.length ? (
              <>
                {offer.needs
                  .map(
                    ({ what, text }) =>
                      `${oneLine(text)}（${NEEDS[what] ?? "其他"}）`,
                  )
                  .join("、")}
                ，要你自己装
              </>
            ) : (
              "作者没写要装什么"
            ),
          ],
          [
            "许可",
            offer.license === "UNKNOWN" ? (
              <span className="mark">没写许可，能不能用要问作者</span>
            ) : (
              oneLine(offer.license)
            ),
          ],
          offer.pointers.length > 0 && [
            "拉不到的",
            <span className="mark">
              {offer.pointers.length} 个大文件存在别处（Git
              LFS），存进来的只是占位：{list(offer.pointers)}
            </span>,
          ],
        ]}
      />
      {head?.diff && (
        <Fold title="看说明全文">
          <Diff diff={visible(head.diff)} />
        </Fold>
      )}
      <Fold title={`${offer.files.length} 个文件，共 ${amount(offer.size)}`}>
        <ul className="bullets" aria-label={`${nameOf(offer)} 的文件`}>
          {offer.files.slice(0, SHOWN).map((file) => (
            <li key={file.path}>
              <span className="mono">{oneLine(file.path)}</span>{" "}
              <span className="sub small">
                {KINDS[file.kind] && `${KINDS[file.kind]}，`}
                {amount(file.size)}
              </span>
            </li>
          ))}
          {offer.files.length > SHOWN && (
            <li>还有 {offer.files.length - SHOWN} 个</li>
          )}
        </ul>
        {offer.left_out.length > 0 && (
          <p className="sub">
            作者自己的 git 设置不会存，不影响用：{list(offer.left_out)}
          </p>
        )}
      </Fold>
      {id !== undefined && (
        <Field label="英文名" wrong={wrong} note="在你的库里叫什么">
          <input
            className="in mono"
            aria-label={`${nameOf(offer)} 的英文名`}
            aria-invalid={!!wrong}
            value={id}
            disabled={disabled}
            spellCheck={false}
            autoCapitalize="off"
            onChange={(event) => onId(event.target.value.trim())}
          />
        </Field>
      )}
    </section>
  );
}
