import { useEffect, useState } from "react";
import {
  Damaged,
  KeptPackages,
  oneLine,
  Said,
  useAgents,
  useItemName,
  visible,
} from "../../common";
import { useConfigName, useDevices, useMachine, type Todo } from "../../data";
import {
  Button,
  Fold,
  PathText,
  Reused,
  timeText,
  useToast,
} from "../../design";
import { WritePlan } from "../../common/machine/WritePlan";
import { LocalEdit } from "../../common/machine/LocalEdit";
import type { Alert } from "../../common/machine/types";
import { unfinished } from "../../common/machine/states";
import { to } from "../../shell/route";
import { duration } from "../../common/sync/model";
import { Actions, Body, Retry, useDesk } from "./desk";
import { Interrupted, Paths, Revert } from "./Recovery";

export function Other({
  item: t,
}: {
  item: Exclude<Todo, { kind: "conflict" | "keys" | "change" | "edited" }>;
}) {
  const { change, busy, when, local, refresh, retry } = useDesk();
  const config = useConfigName(),
    name = useItemName();
  const { data: list } = useDevices();
  const { data: machine } = useMachine();
  const { layout } = useAgents();
  const toast = useToast();
  const takeover = machine?.takeover;
  const batch =
    takeover?.revert_incomplete?.batch_id ?? takeover?.active?.batch_id;
  const handover = (
    <a className="link" href={to("settings", "handover")}>
      去交接和还原
    </a>
  );
  switch (t.kind) {
    case "join": {
      const d = t.device;
      const outside = list?.this_device?.member === false || !list?.recipients;
      return (
        <>
          <Body>
            <section className="block">
              <h2>和新电脑屏幕上的码对一下</h2>
              <p className="match">{visible(d.pairing_code)}</p>
              {d.fingerprint && (
                <p className="mono">{oneLine(d.fingerprint)}</p>
              )}
            </section>
            <p>
              同意以后，{oneLine(d.device)}{" "}
              同步一次就能打开你的全部密钥。本机的连接要重新允许用密钥。
            </p>
            {outside && <p>请在已加入的电脑上核对。</p>}
          </Body>
          {!outside && (
            <Actions method="device.approve">
              <Button
                kind="txt"
                disabled={busy}
                onClick={() => toast("先放着，它还打不开密钥")}
              >
                先放着
              </Button>
              <Button
                kind="pri"
                icon="finger"
                disabled={busy || !d.pairing_code}
                onClick={() =>
                  change.change(
                    () => change.run("device.approve", { device: d.device }),
                    `${oneLine(d.device)} 加进来了，等它同步后才能打开密钥。`,
                  )
                }
              >
                码一样，同意
              </Button>
            </Actions>
          )}
        </>
      );
    }
    case "roster": {
      const old = list?.recipients;
      const known = old && JSON.stringify(old) !== JSON.stringify(t.review);
      const removed =
        old?.devices.filter(
          (d) => !t.review.devices.some((n) => n.id === d.id),
        ) ?? [];
      return (
        <>
          <Body>
            <p>请在可信的电脑上逐台对照指纹，确认框里还会列出这份名单。</p>
            {!known && <p>没有之前的名单可比，每台都要核对。</p>}
            <section className="block">
              {t.review.devices.map((d) => {
                const previous = old?.devices.find((p) => p.id === d.id);
                return (
                  <section className="todo-stack" key={d.id}>
                    <h2>
                      {oneLine(d.id)}{" "}
                      <span className="mark">
                        {known &&
                          (!previous
                            ? "新加入"
                            : previous.public_key !== d.public_key
                              ? "换了钥匙"
                              : "")}
                      </span>
                    </h2>
                    <Fingerprint key={d.public_key} value={d.public_key} />
                    {d.approved_by && (
                      <p>由 {oneLine(d.approved_by)} 同意加入</p>
                    )}
                  </section>
                );
              })}
              {removed.map((d) => (
                <p key={d.id}>已移除 {oneLine(d.id)}</p>
              ))}
              {known && old.recovery !== t.review.recovery && (
                <p className="mark">
                  {!t.review.recovery
                    ? "已移除恢复钥匙"
                    : old.recovery
                      ? "恢复钥匙变了"
                      : "新增恢复钥匙"}
                </p>
              )}
            </section>
          </Body>
          <Actions method="device.confirm_recipient">
            <Button
              kind="pri"
              icon="finger"
              disabled={busy}
              onClick={() =>
                change.change(
                  () =>
                    change.run("device.confirm_recipient", {
                      generation: t.review.generation,
                    }),
                  "名单核对好了，下次同步接着发布。",
                )
              }
            >
              核对过了
            </Button>
          </Actions>
        </>
      );
    }
    case "offline": {
      const groups = new Map<string, string[]>();
      for (const id of t.summary.entries) {
        const info = name(id),
          key =
            info.slot === "MCP"
              ? "MCP 连接"
              : info.slot === "技能"
                ? "技能"
                : info.slot
                  ? "提示词"
                  : "其他";
        groups.set(key, [...(groups.get(key) ?? []), id]);
      }
      return (
        <>
          <Body>
            <p>
              离线 {duration(t.summary.offline)}，{timeText(t.summary.at)}{" "}
              收到。下次同步才会逐条判断，普通文字自动写，其他改动还会问你。
            </p>
            <section className="block">
              {[...groups].map(([kind, ids]) => (
                <Fold key={kind} title={`${kind} · ${ids.length}`}>
                  {ids.map((id) => {
                    const part = name(id);
                    return (
                      <p key={id}>
                        {part.name}{" "}
                        {part.target && (
                          <span className="mid">{config(part.target)}</span>
                        )}
                      </p>
                    );
                  })}
                </Fold>
              ))}
            </section>
          </Body>
          <Actions method="sync.acknowledge">
            <Button
              kind="pri"
              disabled={busy}
              onClick={() =>
                change.change(
                  () => change.run("sync.acknowledge", { kind: "summary" }),
                  "记下了，下次同步会逐项判断这些改动。",
                )
              }
            >
              看过了
            </Button>
          </Actions>
        </>
      );
    }
    case "outside":
      return (
        <Body>
          <Paths title="改过的文件" paths={t.paths} />
          {(t.paths?.length ?? 0) < t.count && <p>没读到完整的文件清单。</p>}
          <p>
            这些改动不会一起备份。想保留的先复制到库里对应的一条，不要的用原来的编辑器改回去。
          </p>
        </Body>
      );
    case "old_tool":
      return (
        <>
          <Body>
            {byFile(t.alerts).map((a) => (
              <section className="todo-stack" key={a.path}>
                <h2>{a.targets.map(config).join("、")}</h2>
                <PathText path={a.path} />
                <p>认出了 {a.markers.map(oneLine).join("、")}</p>
                {(a.stops.length
                  ? a.stops
                  : ["先停掉原来写这个文件的工具，再检查文件。"]
                ).map((stop) => (
                  <p key={stop}>
                    <Said text={stop} />
                  </p>
                ))}
              </section>
            ))}
            <p>
              停掉旧工具，删掉它写回的那一段，再同步一次。也可以整批还原到交接前。
            </p>
            {handover}
          </Body>
          <Actions method="sync.run">
            <Button kind="pri" disabled={busy} onClick={retry}>
              停好了，再看一次
            </Button>
          </Actions>
        </>
      );
    case "links":
      return (
        <>
          <Body>
            {t.links.map((l) => (
              <section className="todo-stack" key={l.path}>
                <PathText path={l.path} />
                <Said text={l.reason} />
                <Said text={l.next} />
              </section>
            ))}
          </Body>
          <Retry />
        </>
      );
    case "lost":
      return (
        <Body>
          <p>分不清哪些配置已经还原。同步照常，agent 文件都先不动。</p>
          <p>
            从备份放回状态目录里的 <code>takeover/state.json</code>
            ，也可以重新交接。
          </p>
          {handover}
        </Body>
      );
    case "damaged":
      return (
        <Body>
          <Reused>
            {t.damaged.file && <PathText path={t.damaged.file} />}
            <Damaged damaged={t.damaged} />
          </Reused>
          <Button onClick={refresh}>处理好了，再读一次</Button>
        </Body>
      );
    case "cut":
      return <Interrupted />;
    case "revert":
      return (
        <Body>
          <div className="todo-stack">
            <p>
              交接双方都已暂停自动写入。
              <Said text={t.revert.reason} />
            </p>
            <Fold title="核对上次没还原完的文件">
              {t.revert.paths.map((path) => (
                <p key={path}>
                  <PathText path={path} />
                </p>
              ))}
            </Fold>
          </div>
          <Revert key={t.revert.batch_id} batch={t.revert.batch_id} />
        </Body>
      );
    case "copies": {
      const summary = t.copies.map((c) => (
        <section className="todo-stack" key={c.link}>
          <PathText path={c.link} />
          <PathText path={c.copy} />
          <Paths title="改过的文件" paths={c.files} />
        </section>
      ));
      return (
        <Body>
          <p>
            这些链接指向交接还原时留下的副本。改动只在本机，想同步请把改动收进库里对应的一条。
          </p>
          {batch ? <Fold title="核对改过的全部副本">{summary}</Fold> : summary}
          {batch ? (
            <Revert key={batch} batch={batch} copies={t.copies} />
          ) : (
            <p>
              这批已经还原完了，改过的副本留在原处。要用原来的，请从备份恢复。
            </p>
          )}
        </Body>
      );
    }
    case "apart":
      return (
        <>
          <Body>
            {t.places.map((p, i) => (
              <section className="todo-stack" key={i}>
                <h2>{config(p.target)}</h2>
                <PathText path={p.path} />
                <p>
                  {p.why === "layout"
                    ? "请把共用文件的配置改成用同样的内容，或停用其中一份。"
                    : p.why === "kept"
                      ? "之前选过保持不变。到同步记录里重新决定。"
                      : p.why === "waiting"
                        ? "还有改动在等你决定。"
                        : "还没跟上库里的内容，先同步一次。"}
                </p>
                {p.items.map((id) => {
                  const [, slot, ...rest] = id.split(":");
                  const page =
                    slot === "skill"
                      ? "skills"
                      : slot === "mcp"
                        ? "connections"
                        : "prompts";
                  return (
                    <a
                      key={id}
                      className="link"
                      href={
                        p.why === "waiting"
                          ? to("todo", id)
                          : p.why === "kept"
                            ? to("sync")
                            : to(page, rest.join(":"))
                      }
                    >
                      {name(id).name} ·{" "}
                      {p.why === "waiting"
                        ? "去处理"
                        : p.why === "kept"
                          ? "去同步记录"
                          : "改给谁用"}
                    </a>
                  );
                })}
                {!p.items.length && (
                  <a className="link" href={to("settings", "plan")}>
                    查看这台电脑用什么
                  </a>
                )}
              </section>
            ))}
          </Body>
          <Retry />
        </>
      );
    case "left": {
      const { target, rows } = t,
        blocked = unfinished(machine);
      const current = layout?.targets.some((c) => c.id === target);
      const regions = rows.flatMap((row) => row.regions);
      const edits = regions.filter(
        (r) => r.status !== "blocked" && r.actions.length > 0,
      );
      return (
        <Body>
          <Paths
            title="还留着的文件"
            paths={[...new Set(regions.map((r) => r.region.path))]}
          />
          {[...new Set(rows.flatMap((row) => row.manual_steps))].map((m) => (
            <p key={m}>
              <Said text={m} />
            </p>
          ))}
          <Reused>
            <KeptPackages
              items={rows.flatMap((row) => row.kept_packages ?? [])}
            />
          </Reused>
          {rows.map(
            ({ home, error }) =>
              error && (
                <p key={home}>
                  <Said text={error.message} />
                </p>
              ),
          )}
          {regions.some((r) => r.status === "blocked") && (
            <a href={to("agents", "removed")} className="link">
              查看认不出来的文件
            </a>
          )}
          {current && <p>写入新位置时，会一起拿掉旧位置里能移除的内容。</p>}
          {!blocked &&
            edits.map((region, i) => (
              <Reused key={when + i}>
                <LocalEdit
                  region={region}
                  left="left"
                  round={0}
                  change={{ ...local, busy }}
                />
              </Reused>
            ))}
          {blocked ? (
            <p>{blocked}</p>
          ) : (
            <Reused>
              <WritePlan
                key={when}
                round={0}
                target={target}
                removing={!current}
                settled={false}
                change={{ ...local, busy }}
              />
            </Reused>
          )}
          <Button kind="txt" onClick={() => toast("先放着，旧文件夹没有改动")}>
            先放着
          </Button>
        </Body>
      );
    }
  }
}

/** 一个文件一段：旧工具的记号成对出现，同一处也会报好几次。 */
function byFile(alerts: Alert[]) {
  const files = new Map<
    string,
    Record<"targets" | "markers" | "stops", Set<string>>
  >();
  for (const { path, targets, marker, stop } of alerts) {
    const file = files.get(path) ?? {
      targets: new Set(),
      markers: new Set(),
      stops: new Set(),
    };
    files.set(path, file);
    for (const target of targets) file.targets.add(target);
    file.markers.add(
      /^<!--\s*(.+?)(?::(?:start|end))?\s*-->$/.exec(marker)?.[1] ?? marker,
    );
    if (stop) file.stops.add(stop);
  }
  return [...files].map(([path, { targets, markers, stops }]) => ({
    path,
    targets: [...targets],
    markers: [...markers],
    stops: [...stops],
  }));
}

// 和本机确认框一致，取公钥 SHA-256 的前 128 位。名单变化时不沿用上一台的指纹。
function Fingerprint({ value }: { value: string }) {
  const [text, setText] = useState<string>();
  useEffect(() => {
    let current = true;
    async function show() {
      try {
        const bytes = await crypto.subtle.digest(
          "SHA-256",
          new TextEncoder().encode(value),
        );
        const digits = Array.from(new Uint8Array(bytes, 0, 16), (b) =>
          b.toString(16).padStart(2, "0"),
        ).join("");
        if (current) setText(digits.toUpperCase().match(/.{4}/g)?.join("-"));
      } catch {
        if (current) setText("");
      }
    }
    void show();
    return () => {
      current = false;
    };
  }, [value]);
  return (
    <p className="mono">
      {text === undefined
        ? "正在读取指纹…"
        : text || `这里看不到指纹，在确认框里核对。公钥 ${oneLine(value)}`}
    </p>
  );
}
