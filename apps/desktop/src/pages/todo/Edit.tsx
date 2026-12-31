import { useState } from "react";
import {
  call,
  Effects,
  ErrorNotice,
  Files,
  patient,
  useConnection,
  useLoad,
  useNames,
  visible,
} from "../../common";
import { useConfigName } from "../../data";
import { Bones, Button, Choice, Diff, PathText, Reused } from "../../design";
import { keyOf } from "../../common/machine/parts";
import { ACTIONS, ReclaimReceipt } from "../../common/machine/LocalEdit";
import type {
  ReclaimAction,
  Reclaimed,
  ReclaimPreview,
} from "../../common/machine/types";
import { Can } from "../../common/sync/change";
import { Actions, Body, type Item, useDesk } from "./desk";

export function Edit({ item }: { item: Item<"edited"> }) {
  const { local, when, busy } = useDesk();
  const title = useConfigName(),
    name = useNames();
  const { can } = useConnection();
  const {
    actions,
    region: { target, path, locator },
    candidates = [],
    other_targets = [],
    desired,
  } = item.region;
  const [chosen, choose] = useState<ReclaimAction | null>(null);
  const address = { target, path, ...(locator && { locator }) };
  const enabled = can("local.reclaim_preview") === "ready";
  const seen = useLoad(enabled ? when : null, () =>
    patient(() =>
      call<Pick<ReclaimPreview, "edit">>("local.reclaim_preview", address),
    ),
  );
  const preview = useLoad(enabled && chosen ? chosen + when : null, () =>
    patient(() =>
      call<ReclaimPreview>("local.reclaim_preview", {
        ...address,
        action: chosen,
      }),
    ),
  );
  const { data } = preview;
  const waiting = actions.length === 1 && actions[0] === "restore";
  const option = (a: ReclaimAction) => {
    if (a === "restore" && waiting)
      return {
        ...ACTIONS.restore,
        name: "恢复成上次同意的样子",
        done: "已恢复成上次同意的样子。再同步一次，接着处理新版",
      };
    if (a === "restore" && desired === null)
      return {
        name: "从本机移除",
        about: "库里已没有这一处，先备份再移除。",
        go: "从本机移除",
        done: "已备份，再从本机移除",
      };
    if (a === "reclaim")
      return {
        ...ACTIONS.reclaim,
        name: "收进库里",
        go: "收进库里",
        about: "用这里的改动更新库里那份，其他用它的配置也会跟着变。",
      };
    return ACTIONS[a];
  };
  const { edit } = seen.data ?? {};
  return (
    <>
      <Body>
        <section className="block">
          <h2>本机改了什么</h2>
          <p>
            {keyOf(locator)}
            <PathText path={path} />
          </p>
          {candidates.length > 0 && (
            <p className="mid">
              {candidates.map((c) => name(c.kind, c.id)).join("、")}
            </p>
          )}
          <Can method="local.reclaim_preview" />
          {seen.loading && <Bones rows={2} />}
          {!!seen.error && (
            <Reused>
              <ErrorNotice error={seen.error} retry={seen.reload} />
            </Reused>
          )}
          {edit &&
            (edit.diff === null ? (
              <p>上次写的内容没留着，现在比不了。</p>
            ) : (
              <>
                <Diff diff={visible(edit.diff)} code />
                {edit.truncated && <p>文件较长，只列出一部分。</p>}
              </>
            ))}
        </section>
        {waiting ? (
          <p>
            库里还有一版在等决定，或你选过不要。只能恢复到上次同意的样子，要留的字先抄出来。恢复后同步一次。之前选过不要的，可以在同步记录里重新决定。
          </p>
        ) : !actions.length ? (
          <p>
            {other_targets.length
              ? `还有 ${other_targets.map(title).join("、")} 在用，请在那份配置里处理。`
              : "现在不能直接改。先看文件和上面的提示，处理后再刷新。"}
          </p>
        ) : (
          !actions.includes("reclaim") && (
            <p>
              {candidates.length > 1
                ? `这里由 ${candidates.length} 条拼成，认不出你改的是哪条。`
                : "这处改动没法直接收进库里。"}
              要留的字请先抄进对应的那一条。
            </p>
          )
        )}
        {enabled && actions.length > 0 && (
          <section className="block">
            <h2>怎么处理</h2>
            {actions.map((a) => (
              <Choice
                key={a}
                name="action"
                checked={a === chosen}
                disabled={busy}
                title={option(a).name}
                onChange={() => choose(a)}
              >
                {option(a).about}
              </Choice>
            ))}
          </section>
        )}
        {preview.loading && <Bones rows={2} label="正在预览" />}
        {!!preview.error && (
          <Reused>
            <ErrorNotice
              error={preview.error}
              retry={preview.reload}
              retryLabel="重新预览"
            />
          </Reused>
        )}
        {data && (
          <Reused>
            {data.source.length > 0 && (
              <>
                <h2>库里的改动</h2>
                <Files files={data.source} />
              </>
            )}
            <h2>本机的改动</h2>
            <Files files={data.native} empty="本机文件不动。" />
            {data.other_targets.length > 0 && (
              <p>也会影响 {data.other_targets.map(title).join("、")}。</p>
            )}
            <Effects effects={data.effects} />
          </Reused>
        )}
      </Body>
      {enabled && actions.length > 0 && (
        <Actions method="local.reclaim" note="只处理这一处">
          <Button
            kind="pri"
            disabled={
              busy ||
              !data ||
              !chosen ||
              preview.loading ||
              !!preview.error ||
              !!seen.error ||
              seen.loading
            }
            onClick={() =>
              chosen &&
              data &&
              local.run<Reclaimed>(
                "local.reclaim",
                { ...address, action: chosen, plan: data.binding },
                (done) => (
                  <ReclaimReceipt done={done} what={option(chosen).done} />
                ),
              )
            }
          >
            {chosen ? option(chosen).go : "先选怎么处理"}
          </Button>
        </Actions>
      )}
    </>
  );
}
