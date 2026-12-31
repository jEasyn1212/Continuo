import {
  agentText,
  rightNow,
  AgentStops,
  besideStep,
  call,
  Degradations,
  Effects,
  ErrorNotice,
  KeptPackages,
  Listed,
  patient,
  Said,
  ServiceError,
  StandsStill,
  StillOld,
  ToDecide,
  UnresolvedList,
  useConnection,
  useNames,
  useLoad,
  Versions,
  VariableForm,
  type Variable,
  type Beside,
  type CodeChange,
} from "../../common";
import { effectWords } from "../../common/EffectGroups";
import { FileList, filesIn } from "../../common/FileTree";
import { Bones, Button, Fold, Empty, PathText, Reused } from "../../design";
import type { Change } from "../../common/machine/change";
import { NextStep, ReceiptId, type Round } from "../../common/machine/parts";
import type { Applied, Plan } from "../../common/machine/types";
import { to } from "../../shell/route";
import { Can } from "../../common/sync/change";
import type { Overview, Profile } from "./model";

interface Props {
  view: Overview;
  profile: Profile;
  change: Change;
}
export function Waiting({
  profile: r,
  view: v,
  write,
  change,
}: Props & { write: boolean }) {
  const name = useNames();
  const tasks = r.due.flatMap((t) =>
    t.kind === "keys"
      ? t.rows
          .filter((k) => k.target === r.id || k.row?.with.includes(r.id))
          .map((k) => ({
            id: t.id,
            title: `${name("mcp", k.entry)} ${k.group === "unsure" ? "能不能用密钥还说不准" : "要用密钥"}`,
            from:
              k.group === "unsure"
                ? "先同步一次才知道。"
                : "在本机单独允许，没勾的不会写。",
          }))
      : [
          {
            id: t.id,
            title: t.title,
            from:
              t.kind === "change"
                ? t.rows.every((h) => h.base === null)
                  ? "同意后才会写进来。"
                  : "决定前先用上次同意的版本。"
                : t.kind === "edited"
                  ? "文件先不动，等你决定要不要收进来。"
                  : t.from,
          },
        ],
  );
  const status = r.landing.status;
  const blocked = r.unavailable?.error;
  if (v.reading && !v.machine.data) return <Bones rows={4} />;
  if (r.same && !write && !r.row?.newer)
    return <Empty title="都写进去了">和 Continuo 里的一样。</Empty>;
  const needSet =
    status.state === "pending" ||
    status.state === "blocked" ||
    status.state === "disabled";
  const orphan = r.pending.filter(
    (id) =>
      v.sync?.held.includes(id) &&
      !r.due.length &&
      !r.tied.length &&
      !r.version.length &&
      !r.stopped,
  );
  return (
    <div className="stack agent-content">
      {r.fresh ? (
        <p>还没写进去过，所以改动不会自动更新到它。写一次以后就跟着走。</p>
      ) : r.back ? (
        <p>已还原到交接前，重新写入后才会自动更新。</p>
      ) : (
        !r.same &&
        r.state.about &&
        r.state.text !== "一致" &&
        (!r.due.length || r.barred) &&
        !needSet && <p>{r.state.about}</p>
      )}
      {needSet && (
        <section className="block">
          <h2>{r.text}</h2>
          {status.state === "blocked" && <Said text={status.reason} />}
          {status.state === "pending" && !v.stuck && (
            <Folders missing={status.missing} view={v} change={change} />
          )}
          <a className="link" href={to("settings", "plan")}>
            去设置这台电脑用什么
          </a>
        </section>
      )}
      {!!r.due.length && (
        <ul className="rows">
          {tasks.map((t, i) => (
            <li key={t.id + i}>
              <span className="grow">
                <strong>{t.title}</strong>
                <br />
                <span className="mid">{t.from}</span>
              </span>
              <a className="link" href={to("todo", t.id)}>
                去处理
              </a>
            </li>
          ))}
        </ul>
      )}
      {v.stuck && !r.due.length && (
        <a className="link" href={to("todo")}>
          上次还没做完，先去处理
        </a>
      )}
      {r.row?.newer && (
        <p className="mid">
          <Said text={r.row.newer.what} />
        </p>
      )}
      {r.stopped && (
        <Reused>
          <AgentStops items={[r.stopped]} byHand={r.fresh || r.back} />
        </Reused>
      )}
      {blocked && (
        <Reused>
          {blocked.code === "not_found" && (
            <UnresolvedList
              items={[
                {
                  target: r.id,
                  title: r.config.name,
                  code: blocked.code,
                  message: blocked.message,
                  details: blocked.details,
                },
              ]}
            />
          )}
          <ErrorNotice
            error={
              new ServiceError(
                blocked.code,
                blocked.message,
                blocked.details ?? {},
              )
            }
            retry={v.refresh}
          />
        </Reused>
      )}
      {r.unavailable && r.repair && (
        <p>本机记录损坏。重新写入可以重建这份记录。</p>
      )}
      {!r.stopped && r.version.length > 0 && (
        <section className="block">
          {[
            ...new Set(
              r.version.map((h) =>
                agentText(h, rightNow(h.item, v.held.data?.stopped)),
              ),
            ),
          ].map((text) => (
            <p className="mid" key={text}>
              {text}
            </p>
          ))}
          <a className="link" href={to("sync")}>
            去同步
          </a>
        </section>
      )}
      {!!r.tied.length && (
        <Reused>
          <p>和别的配置用同一份代码，一处停着，其他也先用旧的。</p>
          <StandsStill rows={r.tied} stopped={v.held.data?.stopped} />
          <a className="link" href={to("sync")}>
            去同步
          </a>
        </Reused>
      )}
      {!!orphan.length && (
        <p>
          还有 {orphan.length} 项没写进去，原因没读全。
          <Button onClick={v.refresh}>再读一次</Button>
        </p>
      )}
      {!!r.declined.length && (
        <Reused>
          <StillOld changes={r.declined} />
        </Reused>
      )}
      {r.own.map((p) => (
        <section key={p.path + p.locator} className="block">
          <h2>这一处由 agent 自己管</h2>
          <PathText path={p.path} />
          <p>
            <Said text={p.why} />
          </p>
          <p>
            <Said text={p.next} />
          </p>
          {p.state === "declined" && (
            <a className="link" href={to("sync")}>
              去同步记录重新决定
            </a>
          )}
        </section>
      ))}
      {!r.unavailable &&
        r.broken.map((e) => (
          <Reused key={e.id}>
            <Said text={e.why} />
            <Versions {...e} />
          </Reused>
        ))}
      {!!r.row?.kept_packages?.length && (
        <Reused>
          <KeptPackages items={r.row.kept_packages} />
        </Reused>
      )}
      {!!r.row?.manual_steps?.length && (
        <Reused>
          <Listed title="需要你手动改" items={r.row.manual_steps} />
        </Reused>
      )}
      {!!r.exposed.length && (
        <section className="block">
          <h2>其他账户也能读这些文件</h2>
          {r.exposed.map((p) => (
            <PathText path={p} key={p} />
          ))}
          <p>里面有加密条目的内容，再写一次就会收紧到只有你的账户能读。</p>
        </section>
      )}
      {(r.back || r.row?.abandoned) && !v.stuck && (
        <a className="link" href={to("settings", "handover")}>
          重新交接
        </a>
      )}
      {r.writable && <Write view={v} profile={r} change={change} />}
      {!v.machine.data && !v.stuck && <Can method="local.status" />}
    </div>
  );
}

function Write({ profile: r, view: v, change }: Props) {
  const { can } = useConnection(),
    target = r.id;
  const {
    data: p,
    loading,
    error,
    reload,
  } = useLoad(
    can("local.plan") === "ready" ? JSON.stringify([target, v.when]) : null,
    () => patient(() => call<Plan>("local.plan", { target })),
  );
  if (loading) return <Bones rows={4} label="正在预览" />;
  if (error) {
    const details =
      error instanceof ServiceError && error.code === "blocked"
        ? error.details
        : {};
    const beside = details.beside as Beside[] | undefined;
    const step = beside?.length ? besideStep(beside) : null;
    return (
      <Reused>
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
        {beside?.length ? (
          <a
            className="link"
            href={
              step === "records" || step === "overview"
                ? to("sync")
                : to("todo")
            }
          >
            {step === "records" || step === "overview"
              ? "去同步"
              : "去处理共用文件的差异"}
          </a>
        ) : (
          Array.isArray(details.items) && (
            <ToDecide
              items={details.items}
              changes={details.code_changes as CodeChange[] | undefined}
            />
          )
        )}
      </Reused>
    );
  }
  if (!p) return <Can method="local.plan" />;
  const changedFiles = p.files.filter((f) => f.change !== "unchanged");
  const count = filesIn(changedFiles);
  const changes = count > 0;
  const steps = p.manual_steps
    .filter((s) => !p.kept_packages?.some((k) => s.includes(k.path)))
    .map((s) =>
      /接管前|接管后|接管以后|私有仓地址/.test(s) ? effectWords(s) : s,
    );
  const apply = () =>
    change.run<Applied>("local.apply", { target, plan: p.binding }, (done) => (
      <>
        <strong>
          {done.writes
            ? `写了 ${done.writes} 个文件，已经读回核对过。重开对话后生效。`
            : done.receipt
              ? "已登记由 Continuo 管理，没有改文件。"
              : "本来就一致，没有写任何文件。"}
        </strong>
        {done.recovery != null && <p>写入前先收好了上次中断的写入。</p>}
        {Object.entries(done.backups ?? {}).map(([path, backup]) => (
          <p key={path}>
            <PathText path={path} /> 的完整备份在 <PathText path={backup} />
          </p>
        ))}
        {done.kept?.map((path) => (
          <p key={path}>
            <PathText path={path} /> 被别的程序改过，留着没动。
          </p>
        ))}
        {!!done.writes && <FileList files={done.files} brief />}
        <Listed title="还要你自己做" items={steps} />
        <ReceiptId id={done.receipt} />
      </>
    ));
  return (
    <section className="block" aria-label="写入预览">
      <h2>
        {changes
          ? "会写这些文件"
          : r.settled
            ? "内容已经一样，不用重写"
            : "内容已经一样，只登记由 Continuo 管理"}
      </h2>
      <Reused>
        {changes &&
          (count > 5 && !!p.effects.length ? (
            <Fold title={`核对 ${count} 处改动`}>
              <FileList files={changedFiles} />
            </Fold>
          ) : (
            <FileList files={changedFiles} />
          ))}
        {(!!p.effects.length || changes) && (
          <Effects effects={p.effects} files={p.files} />
        )}
        <Degradations items={p.degradations} />
        <KeptPackages items={p.kept_packages} />
        <Listed title="写入后还要你自己做" items={steps} />
      </Reused>
      {(changes || !r.settled) && (
        <>
          <p className="mid">
            先备份再写入。每次对话开始大约会读 {p.budget.estimated_tokens} 个
            token。
          </p>
          {p.tier === "pause" ? (
            <p className="mark">
              有些影响还判断不了，先改好库里的内容，现在不能写入。
            </p>
          ) : (
            <Can method="local.apply">
              <div>
                <Button
                  kind="pri"
                  icon={p.tier === "confirm" ? "finger" : undefined}
                  disabled={change.busy}
                  onClick={apply}
                >
                  {r.fresh
                    ? "写进去"
                    : r.repair
                      ? "重建记录并写入"
                      : "重新写入"}
                </Button>
              </div>
            </Can>
          )}
        </>
      )}
    </section>
  );
}

function Folders({
  missing,
  view,
  change,
}: Pick<Props, "view" | "change"> & { missing: string[] }) {
  const { can } = useConnection();
  const list = useLoad(can("layout.vars") === "ready" ? view.when : null, () =>
    patient(() => call<{ vars: Variable[] }>("layout.vars")),
  );
  const rows =
    list.data?.vars.filter((row) => missing.includes(row.name)) ?? [];
  const locked =
    can("layout.preview_vars") !== "ready" ||
    can("layout.set_vars") !== "ready";
  if (list.error)
    return (
      <Reused>
        <ErrorNotice error={list.error} retry={list.reload} />
      </Reused>
    );
  if (list.loading && !list.data) return <Bones rows={2} />;
  if (!rows.length) return null;
  return (
    <Reused>
      <p>只在这台电脑上设置。存好以后，再决定要不要写入。</p>
      <VariableForm
        rows={rows}
        stamp={view.when}
        busy={change.busy || view.busy}
        locked={locked}
        onLook={change.clear}
        onSet={(wanted, done) =>
          void change.run<{ apply: Round | null }>(
            "layout.set_vars",
            wanted,
            ({ apply }) => {
              done();
              return (
                <NextStep title="已记下，配置文件还没有动" apply={apply} />
              );
            },
          )
        }
      />
      {locked && <p>在 Continuo App 里设置这台电脑自己的文件夹。</p>}
    </Reused>
  );
}
