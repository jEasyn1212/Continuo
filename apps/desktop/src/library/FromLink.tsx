import { useEffect, useRef, useState } from "react";
import {
  call,
  ErrorNotice,
  Fold,
  oneLine,
  Panel,
  patient,
  ServiceError,
  useAgents,
  useConnection,
  useDraft,
} from "../common";
import { type Done } from "./acting";
import { useActing } from "../common/entry/acting";
import { AgentChoice } from "./AgentChoice";
import { Proposal } from "./Proposal";
import type { Offer, Row, Seen, Written } from "../common/entry/types";
import { validId } from "../common/entry/words";

const SHOWN = 300;
const nameOf = (offer: Offer) => oneLine(offer.name || offer.id);
const list = (texts: string[]) => texts.map(oneLine).join("、");
const amount = (bytes: number) =>
  bytes < 1000
    ? `${bytes} 字节`
    : bytes < 1_000_000
      ? `${Math.round(bytes / 1000)} KB`
      : `${(bytes / 1_000_000).toFixed(1)} MB`;

interface Props {
  entries: Row[];
  sets: Row[];
  when: string;
  reread: () => void;
  /** Show a skill the library has. */
  onOpen: (id: string) => void;
  onCancel: () => void;
  onDone: (done: Done, id: string) => void;
}

/**
 * Somebody else's skills, from the address of their repository: fetched into isolation and
 * looked at first, stored only after the person chose and confirmed them.
 */
export function FromLink({
  entries,
  sets,
  when,
  reread,
  onOpen,
  onCancel,
  onDone,
}: Props) {
  const { can } = useConnection();
  const [link, setLink] = useState("");
  const [seen, setSeen] = useState<Seen | null>(null);
  const [error, setError] = useState<unknown>();
  const [asking, setAsking] = useState(false);
  const running = useRef<AbortController | null>(null);
  useEffect(() => () => running.current?.abort(), []);

  const look = async () => {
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
  };

  const lookable = can("vendor.preview_add");
  if (lookable !== "ready")
    return (
      <Panel title="从链接添加技能">
        <p className="muted">
          {lookable === "off"
            ? "看链接里的技能要联网和读本机配置，这个网页没有开启。请到 App 里添加，或者重启 Continuo Web 并加上 --allow-admin --allow-network。"
            : "从链接添加的功能尚未提供。"}
        </p>
        <div className="actions">
          <button type="button" onClick={onCancel}>
            知道了
          </button>
        </div>
      </Panel>
    );
  return (
    <Panel title="从链接添加技能">
      <form
        className="library-look"
        onSubmit={(e) => {
          e.preventDefault();
          if (link.trim() && !asking) void look();
        }}
      >
        <label className="library-field">
          <span>链接</span>
          <input
            value={link}
            disabled={asking}
            autoFocus
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            placeholder="例如 https://github.com/作者/仓库"
            onChange={(e) => {
              setLink(e.target.value);
              setError(undefined);
            }}
          />
        </label>
        {asking ? (
          <button type="button" onClick={() => running.current?.abort()}>
            停下
          </button>
        ) : (
          <button
            type="submit"
            className={seen ? undefined : "primary"}
            disabled={!link.trim()}
          >
            看一看
          </button>
        )}
      </form>
      <p className="muted">
        在浏览器里打开作者的页面，把地址整个贴过来。整个仓库、某个技能的文件夹、里面的
        SKILL.md 都可以。先拉到隔离的地方给你看，不会存，也不会运行里面的东西。
      </p>
      {asking && (
        <p role="status">正在从来源拉取，慢的时候要几分钟，可以随时停下。</p>
      )}
      {error !== undefined && (
        <ErrorNotice error={error} retry={() => void look()} />
      )}
      {seen ? (
        <Found
          key={`${seen.source.repo} ${seen.source.commit} ${seen.source.folder}`}
          seen={seen}
          entries={entries}
          sets={sets}
          when={when}
          reread={reread}
          onOpen={onOpen}
          onCancel={onCancel}
          onDone={onDone}
        />
      ) : (
        !asking && (
          <div className="actions">
            <button type="button" onClick={onCancel}>
              不加了
            </button>
          </div>
        )
      )}
    </Panel>
  );
}

/** What the address led to, which of it to take, and where it goes. */
function Found({
  seen: { source, skills, more },
  entries,
  sets,
  when,
  reread,
  onOpen,
  onCancel,
  onDone,
}: Props & { seen: Seen }) {
  const { agents } = useAgents();
  const acting = useActing(reread);
  const free = (offer: Offer) => !offer.problem && !offer.stored_as;
  // The only one is what the address was about.
  const [first] = useState<Record<string, string>>(() =>
    skills.length === 1 && free(skills[0])
      ? { [skills[0].path]: skills[0].id }
      : {},
  );
  const [ids, setIds] = useState(first);
  const [set, setSet] = useState("");
  useDraft(!!set || ids !== first, "从链接添加");
  const [all, setAll] = useState(true);
  const [picked, setPicked] = useState<string[]>([]);

  const chosen = skills.filter((offer) => offer.path in ids);
  const wrong = (offer: Offer) => {
    const id = ids[offer.path];
    if (!validId(id))
      return "只能用小写字母、数字和短横线，字母开头，最多 64 个字。";
    if (entries.some((e) => e.kind === "skill" && e.id === id))
      return "知识库里已经有叫这个的技能，换一个。";
    if (offer.taken === "deleted" && id === offer.id)
      return "知识库里删除过叫这个的技能，不能再用，换一个。";
    if (chosen.some((other) => other !== offer && ids[other.path] === id))
      return "选中的技能里有两个叫这个，换一个。";
    return "";
  };
  const only = agents.filter((agent) => picked.includes(agent));
  const limited = !!set && !all;
  const complete =
    chosen.length > 0 && !chosen.some(wrong) && !(limited && !only.length);
  const add = {
    link: source.repo,
    branch: source.branch ?? "",
    commit: source.commit,
    skills: chosen.map((offer) => ({
      path: offer.path,
      id: ids[offer.path],
    })),
    ...(set && { set }),
    ...(limited && { only }),
  };
  const setTitle = oneLine(sets.find((s) => s.id === set)?.title ?? set);
  const names = chosen.map((offer) => `「${ids[offer.path]}」`).join("");
  const pick = (offer: Offer, on: boolean) => {
    const { [offer.path]: _, ...rest } = ids;
    setIds(on ? { ...rest, [offer.path]: offer.id } : rest);
  };
  const stored = (offer: Offer) =>
    offer.stored_as && (
      <>
        <span>
          已经在知识库里了，叫「{oneLine(offer.stored_as)}
          」。要换成新版本，打开它点「看有没有新版本」。
        </span>
        <button type="button" onClick={() => onOpen(offer.stored_as!)}>
          打开它
        </button>
      </>
    );

  return (
    <Proposal
      method="vendor.preview_add"
      edit={complete ? add : null}
      when={when}
      delay={400}
      acting={acting}
      confirm={chosen.length > 1 ? `添加这 ${chosen.length} 个技能` : "添加"}
      onCancel={onCancel}
      onConfirm={async (preview) => {
        const outcome = await acting.run<Written>("vendor.add", {
          ...add,
          plan: preview.plan,
        });
        if (outcome.status === "done")
          onDone(
            {
              what: set
                ? `${names}存进了知识库，也放进了「${setTitle}」`
                : `${names}存进了知识库，还没有 agent 在用。要用的时候，在下面「用在哪」里放进组合`,
              written: outcome.data,
              preview,
            },
            ids[chosen[0].path],
          );
      }}
    >
      <dl className="facts" aria-label="来源">
        <div>
          <dt>谁写的</dt>
          <dd>
            <strong>{oneLine(source.name)}</strong>（{oneLine(source.host)}）
          </dd>
        </div>
        <div>
          <dt>哪一版</dt>
          <dd>
            {source.tag && `标签 ${oneLine(source.tag)}，`}
            {source.date && `${oneLine(source.date)} 提交的 `}
            <code>{oneLine(source.commit)}</code>
          </dd>
        </div>
        <div>
          <dt>以后看新版本</dt>
          <dd>
            {source.branch
              ? `跟「${oneLine(source.branch)}」分支`
              : "跟来源的默认分支"}
          </dd>
        </div>
      </dl>
      <p>加进来以后，agent 会照它写的去做。只添加你信得过的人写的。</p>
      {skills.length > 1 && (
        <>
          <h3>
            里面有 {skills.length + more} 个技能，要哪几个
            {more > 0 && `（只列出前 ${skills.length} 个）`}
          </h3>
          <ul className="rows library-offers" aria-label="里面的技能">
            {skills.map((offer) => (
              <li key={offer.path}>
                <label>
                  <input
                    type="checkbox"
                    checked={offer.path in ids}
                    disabled={!free(offer) || acting.busy}
                    onChange={(e) => pick(offer, e.target.checked)}
                  />
                  <span>
                    <strong>{nameOf(offer)}</strong>
                    <small>
                      {offer.description
                        ? oneLine(offer.description)
                        : "作者没有写它是做什么的"}
                    </small>
                  </span>
                </label>
                {offer.programs > 0 && (
                  <span className="tag warn">有 {offer.programs} 个程序</span>
                )}
                {offer.problem && (
                  <p className="warn-text library-wide">
                    不能添加：{oneLine(offer.problem)}
                  </p>
                )}
                {offer.stored_as && (
                  <div className="library-wide library-row-end">
                    {stored(offer)}
                  </div>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
      {skills.length === 1 && !free(skills[0]) && (
        <div className="notice" role="status">
          <strong>{nameOf(skills[0])}</strong>
          {skills[0].problem ? (
            <p>不能添加：{oneLine(skills[0].problem)}</p>
          ) : (
            stored(skills[0])
          )}
        </div>
      )}
      {chosen.map((offer) => (
        <Inside
          key={offer.path}
          offer={offer}
          id={ids[offer.path]}
          wrong={wrong(offer)}
          disabled={acting.busy}
          onId={(id) => setIds({ ...ids, [offer.path]: id })}
        />
      ))}
      {chosen.length > 0 && (
        <>
          <label className="library-field">
            <span>放进哪个组合</span>
            <select
              value={set}
              disabled={acting.busy}
              onChange={(e) => setSet(e.target.value)}
            >
              <option value="">先不放，以后再说</option>
              {sets.map((s) => (
                <option key={s.id} value={s.id}>
                  {oneLine(s.title)}
                </option>
              ))}
            </select>
          </label>
          {set && (
            <AgentChoice
              legend={`「${setTitle}」把${chosen.length > 1 ? "它们" : "它"}给谁用`}
              agents={agents}
              all={all}
              picked={picked}
              disabled={acting.busy}
              none="至少选一个。哪个 agent 都不想给，就选「先不放，以后再说」。"
              onAll={setAll}
              onPicked={setPicked}
            />
          )}
        </>
      )}
      {!chosen.length && skills.length > 1 && (
        <p className="muted">勾上要的技能，这里会显示里面有什么、会影响谁。</p>
      )}
    </Proposal>
  );
}

const NEEDS: Record<string, string> = {
  software: "软件",
  environment: "环境",
  tools: "agent 的工具",
  file: "软件清单在这个文件里",
};
const KINDS: Partial<Record<Offer["files"][number]["kind"], string>> = {
  program: "程序",
  binary: "不是文字",
  link: "链接",
};

/** One chosen skill: what it teaches, whether anything in it runs, and everything it brings. */
function Inside({
  offer,
  id,
  wrong,
  disabled,
  onId,
}: {
  offer: Offer;
  id: string;
  wrong: string;
  disabled: boolean;
  onId: (id: string) => void;
}) {
  const of = (kind: string) =>
    offer.files.filter((f) => f.kind === kind).map((f) => f.path);
  const programs = of("program");
  const binaries = of("binary");
  return (
    <section className="library-offered" aria-label={nameOf(offer)}>
      <h3>{nameOf(offer)}</h3>
      <dl className="facts">
        <div>
          <dt>会让 agent 多会什么</dt>
          <dd>
            {offer.description
              ? oneLine(offer.description)
              : "作者没有写。看下面的内容再决定。"}
          </dd>
        </div>
        <div>
          <dt>有没有能执行的程序</dt>
          <dd className={programs.length ? "warn-text" : undefined}>
            {programs.length
              ? `有 ${programs.length} 个，agent 用这个技能时可能会运行：${list(programs.slice(0, 5))}${programs.length > 5 ? " 等" : ""}`
              : "没有程序文件"}
          </dd>
        </div>
        {binaries.length > 0 && (
          <div>
            <dt>看不出内容的文件</dt>
            <dd className="warn-text">
              {binaries.length} 个不是文字：{list(binaries.slice(0, 5))}
              {binaries.length > 5 && " 等"}
            </dd>
          </div>
        )}
        {offer.needs.length > 0 && (
          <div>
            <dt>作者写着需要</dt>
            <dd>
              <ul className="bullets">
                {offer.needs.map((need, index) => (
                  <li key={index}>
                    {NEEDS[need.what] ?? "其他"}：{oneLine(need.text)}
                  </li>
                ))}
              </ul>
              <small className="muted">
                Continuo 不会替你装，用之前要自己准备好。
              </small>
            </dd>
          </div>
        )}
        <div>
          <dt>许可</dt>
          <dd>
            {offer.license === "UNKNOWN"
              ? "来源没有写明，能不能用要问作者"
              : oneLine(offer.license)}
          </dd>
        </div>
      </dl>
      {offer.pointers.length > 0 && (
        <p className="warn-text">
          有 {offer.pointers.length} 个大文件存在别处（Git
          LFS），拉不到内容，存进来的只是占位：
          {list(offer.pointers)}
        </p>
      )}
      <Fold title={`${offer.files.length} 个文件，共 ${amount(offer.size)}`}>
        <ul className="bullets" aria-label={`${nameOf(offer)}的文件`}>
          {offer.files.slice(0, SHOWN).map((file) => (
            <li key={file.path}>
              <code>{oneLine(file.path)}</code>{" "}
              <small className="muted">
                {KINDS[file.kind] && `${KINDS[file.kind]}，`}
                {amount(file.size)}
              </small>
            </li>
          ))}
          {offer.files.length > SHOWN && (
            <li>还有 {offer.files.length - SHOWN} 个</li>
          )}
        </ul>
        {offer.left_out.length > 0 && (
          <p className="muted">
            作者自己的 git 设置不会存，不影响使用：{list(offer.left_out)}
          </p>
        )}
      </Fold>
      <label className="library-field">
        <span>在知识库里叫什么（英文，用作文件夹名）</span>
        <input
          value={id}
          disabled={disabled}
          spellCheck={false}
          autoCapitalize="off"
          aria-invalid={!!wrong}
          onChange={(e) => onId(e.target.value.trim())}
        />
      </label>
      {wrong && <p className="warn-text">{wrong}</p>}
    </section>
  );
}
