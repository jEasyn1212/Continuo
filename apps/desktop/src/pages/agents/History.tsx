import { useState } from "react";
import {
  call,
  Effects,
  ErrorNotice,
  Listed,
  oneLine,
  patient,
  useConnection,
  useLoad,
} from "../../common";
import { useConfigName } from "../../data";
import { FileList } from "../../common/FileTree";
import { Bones, Button, Empty, PathText, Reused, timeText } from "../../design";
import type { Change } from "../../common/machine/change";
import { ReceiptId } from "../../common/machine/parts";
import type {
  Receipt,
  RolledBack,
  RollbackPreview,
} from "../../common/machine/types";
import { to } from "../../shell/route";
import { Can } from "../../common/sync/change";
import { useReceipts, type Overview, type Profile } from "./model";

interface Props {
  view: Overview;
  profile: Profile;
  change: Change;
}
// 不同配置常有同名的技能文件，向上显示到第一个不同的目录。
function shortPath(path: string, files: string[]) {
  const parts = path.split("/");
  let name = parts.pop()!;
  while (
    parts.length &&
    files.some(
      (other) =>
        other !== path && (other === name || other.endsWith("/" + name)),
    )
  )
    name = parts.pop() + "/" + name;
  return name;
}
const kinds = { round: "同步后写的", apply: "本机写入", takeover: "交接" };
export function History({ profile: r, view: v, change }: Props) {
  const { data, error, loading, reload } = useReceipts(r.id);
  const [open, show] = useState<string | null>(null);
  const title = useConfigName();
  const { can } = useConnection();
  if (!v.machine.data && v.reading) return <Bones rows={5} />;
  if (v.stuck || !v.machine.data)
    return (
      <Empty
        title={v.stuck ? "先收好上次没做完的事" : "还没读到本机状态"}
        actions={
          v.stuck ? (
            <a className="link" href={to("todo")}>
              去处理
            </a>
          ) : null
        }
      />
    );
  return (
    <div className="agent-history">
      <Can method="local.receipts" />
      <Can method="local.rollback_preview" />
      {loading && !data && <Bones rows={6} />}
      {!!error && (
        <Reused>
          <ErrorNotice error={error} retry={reload} />
        </Reused>
      )}
      {data && !error && !data.receipts.length && (
        <Empty title="没有能退回的写入" />
      )}
      <ul className="rows">
        {data?.receipts.map((rec) => {
          const other = rec.targets.filter((t) => t !== r.id);
          const files = rec.files
            .filter((f) => f.change !== "unchanged")
            .map((f) => oneLine(f.path));
          const description =
            files
              .slice(0, 2)
              .map((p) => shortPath(p, files))
              .join("、") +
            (files.length > 2 ? ` 等 ${files.length} 个文件` : "");
          const back = () => show(null);
          return (
            <li className="past" key={rec.id}>
              <div className="line">
                <span className="num mid agent-date">
                  {rec.at ? timeText(rec.at) : "时间未知"}
                </span>
                <div className="grow">
                  <p className="clip" title={files.join("\n")}>
                    <span className="mono">{description}</span>
                    <span className="sub">
                      {description && "，"}
                      {kinds[rec.kind]}
                      {rec.latest && "（最近一次）"}
                    </span>
                  </p>
                  {!!other.length && (
                    <p className="small mid">
                      {rec.targets.includes(r.id) ? "同时写了" : "写的是"}{" "}
                      {other.map(title).join("、")}
                    </p>
                  )}
                </div>
                {rec.unavailable ? (
                  <span className="mid">{oneLine(rec.unavailable)}</span>
                ) : rec.kind === "takeover" ? (
                  <a href={to("settings", "handover")} className="link late">
                    去看交接
                  </a>
                ) : (
                  can("local.rollback_preview") === "ready" && (
                    <Button
                      kind="txt"
                      disabled={change.busy || !!error || loading}
                      className="late"
                      aria-expanded={open === rec.id}
                      onClick={() => show(open === rec.id ? null : rec.id)}
                    >
                      {open === rec.id ? "收起" : "退回到这之前…"}
                    </Button>
                  )
                )}
              </div>
              {open === rec.id &&
                !error &&
                !rec.unavailable &&
                rec.kind !== "takeover" && (
                  <Rollback
                    rec={rec}
                    change={change}
                    when={v.when}
                    back={back}
                  />
                )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
function Rollback({
  rec,
  change,
  when,
  back,
}: {
  rec: Receipt;
  change: Change;
  when: string;
  back: () => void;
}) {
  const title = useConfigName();
  const receipt = rec.id;
  const { data, error, loading, reload } = useLoad(
    JSON.stringify([receipt, when]),
    () =>
      patient(() =>
        call<RollbackPreview>("local.rollback_preview", { receipt }),
      ),
  );
  return (
    <section className="agent-before block" aria-label="退回预览">
      {loading && <Bones rows={3} />}
      {!!error && (
        <Reused>
          <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
        </Reused>
      )}
      {data && (
        <>
          <h2>退回以后，文件会这样变</h2>
          <Reused>
            <FileList files={data.files} />
            {!!data.effects.length && <Effects effects={data.effects} />}
            <Listed
              title="退回以后还要你自己做"
              items={data.manual_steps ?? []}
            />
          </Reused>
          {data.kept?.map((k) => (
            <p key={k.path}>
              <PathText path={k.path} /> 留着不动，
              {k.targets.map(title).join("、")} 还在用。
            </p>
          ))}
          <p className="mid">
            退回这次写入
            {data.targets?.length
              ? `，涉及 ${data.targets.map(title).join("、")}`
              : ""}
            。库里的内容不变。
          </p>
          <Can method="local.rollback">
            <div className="line">
              <Button disabled={change.busy} onClick={back}>
                不退了
              </Button>
              <Button
                kind="pri"
                disabled={change.busy || !!error || loading}
                onClick={() =>
                  change.run<RolledBack>(
                    "local.rollback",
                    { receipt, plan: data.binding },
                    (done) => {
                      back();
                      return (
                        <>
                          <p>
                            已退回，写回了 {done.writes}{" "}
                            个文件。重开对话后生效。
                          </p>
                          <Listed
                            title="还要你自己做"
                            items={done.manual_steps ?? []}
                          />
                          <ReceiptId id={done.receipt} />
                        </>
                      );
                    },
                  )
                }
              >
                退回这次写入
              </Button>
            </div>
          </Can>
        </>
      )}
    </section>
  );
}
