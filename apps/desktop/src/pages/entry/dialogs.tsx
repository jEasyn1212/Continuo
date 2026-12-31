import { useState } from "react";
import {
  PathText,
  ServiceError,
  oneLine,
  useConnection,
  useNames,
} from "../../common";
import { useConfigName, useLibrary, useRefresh, type Item } from "../../data";
import { Button, Facts, Field, Fold, Modal, Reused } from "../../design";
import { useImpact, type Impact } from "../../common/entry/reading";
import { StillPlain } from "../../common/entry/StillPlain";
import type { Encrypted, Written } from "../../common/entry/types";
import { to, useGo } from "../../shell/route";
import { ImpactOf, ImpactState, Unworked, reachOf } from "./Impact";
import { useSaving, type After } from "./saving";
import { Trouble } from "./Trouble";
import { idProblem, KIND } from "./words";

/*
 * 改英文名、删掉、加密：点下去以前先说清楚会动到哪，再走和原来一样的确认。确认弹窗出来时，这里的
 * 弹窗由样式藏起来（design/overlay.css），不叠两层；取消了再回来，填的还在。
 */
interface Props {
  row: Item;
  onClose: () => void;
}

/** 会改哪些文件，折起来；算不出、正在算时说一句。 */
const Reaching = ({ impact }: { impact: Impact }) => (
  <>
    <ImpactState impact={impact} />
    {impact.fresh && impact.data && (
      <Fold title="看会改哪些文件">
        <ImpactOf preview={impact.data} />
      </Fold>
    )}
  </>
);

export function Rename({
  row,
  onClose,
  onDone,
}: Props & { onDone: (after: After, id: string) => void }) {
  const { kind, id, version } = row;
  const { entries } = useLibrary();
  const { when } = useRefresh();
  const [value, setValue] = useState(id);
  const saving = useSaving([row, entries.length]);
  const { busy } = saving;
  const wrong =
    value === id
      ? ""
      : idProblem(value, (v) =>
          entries.some((e) => e.kind === kind && e.id === v),
        );
  const impact = useImpact(
    value && value !== id && !wrong
      ? { action: "rename_id", kind, id, new_id: value, expected: version }
      : null,
    when,
    400,
  );
  const preview = impact.fresh ? impact.data : undefined;
  return (
    <Modal
      title="改英文名"
      onCancel={() => busy || onClose()}
      actions={
        <>
          <Button disabled={busy} onClick={onClose}>
            取消
          </Button>
          <Button
            kind="pri"
            disabled={!preview || busy}
            onClick={async () => {
              const outcome = await saving.act<Written>("library.rename_id", {
                ...{ kind, id, new_id: value, expected: version },
                plan: preview!.plan,
              });
              if (outcome.status === "done")
                onDone(
                  {
                    what: `英文名改成了 ${value}`,
                    saved: [{ written: outcome.data, preview }],
                  },
                  value,
                );
            }}
          >
            {busy ? "正在改名…" : "改名"}
          </Button>
        </>
      }
    >
      <p>
        英文名就是文件名，用到它的地方会一起改。
        {kind === "note" && "只想改标题的话，直接在「写」里改。"}
      </p>
      <Field
        label="新的英文名"
        wrong={wrong}
        note={`改完以后，${id} 这个名字不能再用`}
      >
        <input
          className="in mono"
          data-autofocus
          aria-label="新的英文名"
          aria-invalid={!!wrong}
          value={value}
          disabled={busy}
          spellCheck={false}
          autoCapitalize="off"
          onChange={(event) => setValue(event.target.value.trim())}
        />
      </Field>
      {value && value !== id && !wrong && <Reaching impact={impact} />}
      <Trouble saving={saving} />
    </Modal>
  );
}

export function Remove({
  row,
  onClose,
  onDone,
}: Props & { onDone: (after: After) => void }) {
  const { kind, id, version, layouts, required_by = [] } = row;
  const { sets } = useLibrary();
  const { when } = useRefresh();
  const nameOf = useNames();
  const saving = useSaving(row);
  const { busy } = saving;
  const impact = useImpact(
    required_by.length
      ? null
      : { action: "delete", kind, id, expected: version },
    when,
  );
  const preview = impact.fresh ? impact.data : undefined;
  const title = oneLine(row.title);
  const { writes, asks, waits, unknown } = preview
    ? reachOf(preview)
    : { writes: [], asks: [], waits: [], unknown: 0 };
  const count = writes.length + asks.length + waits.length;
  return (
    <Modal
      title={`删掉「${title}」？`}
      onCancel={() => busy || onClose()}
      actions={
        <>
          <Button data-autofocus disabled={busy} onClick={onClose}>
            取消
          </Button>
          <Button
            kind="pri"
            disabled={!preview || busy}
            onClick={async () => {
              const outcome = await saving.act<Written>("library.delete", {
                ...{ kind, id, expected: version },
                plan: preview!.plan,
              });
              if (outcome.status === "done")
                onDone({
                  what: `「${title}」删掉了`,
                  saved: [{ written: outcome.data, preview }],
                });
            }}
          >
            {busy ? "正在删…" : "删掉"}
          </Button>
        </>
      }
    >
      {required_by.length > 0 ? (
        <p>
          技能 {required_by.map((s) => nameOf("skill", s)).join("、")}{" "}
          还要用它，先去掉那边写的依赖，才能删。
        </p>
      ) : (
        <>
          <p>
            {!row.sets.length
              ? "没有给 agent 用。"
              : preview &&
                (count
                  ? `这台电脑上 ${count} 份配置不再读到它${asks.length ? `，其中 ${asks.length} 份先等你决定` : ""}。`
                  : unknown
                    ? `有 ${unknown} 份配置现在算不出。`
                    : "这台电脑上没有配置在读它。")}
          </p>
          <Facts
            items={[
              layouts.length > 0 && [
                "别的电脑",
                `用${layouts.map((l) => `「${nameOf("layout", l)}」`).join("、")}的，同步以后也不会再有它`,
              ],
              !!row.sets.length && [
                "一起拿掉",
                `${row.sets.map((s) => `「${oneLine(sets.find((x) => x.id === s.id)?.title ?? s.id)}」`).join("、")}里的它`,
              ],
              ["英文名", `${id} 不能再用`],
              ["旧内容", "还在 Git 历史里，这里没有恢复的地方"],
              !!row.sets.length && [
                "只是暂时不用",
                `不用删，在${KIND[kind]}名字下面改成谁都不给就行`,
              ],
            ]}
          />
          <Reaching impact={impact} />
        </>
      )}
      <Trouble saving={saving} />
    </Modal>
  );
}

export function Encrypt({
  row,
  onClose,
  onDone,
}: Props & { onDone: (after: After) => void }) {
  const { kind, id, version, layouts } = row;
  const { can } = useConnection();
  const go = useGo();
  const { when } = useRefresh();
  const nameOf = useNames();
  const configName = useConfigName();
  const saving = useSaving(row);
  const { busy } = saving;
  const may = can("library.encrypt");
  const impact = useImpact(
    may === "not_provided"
      ? null
      : { action: "encrypt", kind, id, expected: version },
    when,
  );
  const preview = impact.fresh ? impact.data : undefined;
  const { error } = impact;
  // 这台电脑现在还不能替任何人加密的原因。
  const outside =
    error instanceof ServiceError && error.code === "blocked"
      ? error.details.reason
      : undefined;
  const readers = preview?.readers ?? [];
  const changed = preview ? reachOf(preview).rows.length : 0;
  const closing = preview?.tightens?.filter((f) => !f.why) ?? [];
  const open = preview?.tightens?.filter((f) => f.why) ?? [];
  const title = oneLine(row.title);
  return (
    <Modal
      title={`加密「${title}」`}
      onCancel={() => busy || onClose()}
      actions={
        <>
          <Button data-autofocus disabled={busy} onClick={onClose}>
            取消
          </Button>
          {may === "ready" && !outside && (
            <Button
              kind="pri"
              disabled={!preview || busy}
              onClick={async () => {
                const outcome = await saving.act<Encrypted | null>(
                  "library.encrypt",
                  { kind, id },
                );
                if (outcome.status === "done")
                  onDone({
                    what: `「${title}」加密好了，推到仓库了`,
                    saved: [],
                    encrypted: outcome.data ?? {},
                  });
              }}
            >
              {busy ? "正在加密…" : "加密"}
            </Button>
          )}
        </>
      }
    >
      <p>
        加密以后，私有仓库里的这条{KIND[kind]}只有你批准过的电脑能打开。
        {readers.length > 0 &&
          `这台电脑上 ${readers.length} 份配置照样读得到：${readers.map(configName).join("、")}。`}
        {preview &&
          !readers.length &&
          !preview.unresolved?.length &&
          "这台电脑上没有配置在读它。"}
      </p>
      {outside ? (
        <div className="line">
          <p className="mark grow">
            {outside === "recipient_confirmation"
              ? "能解开密钥的电脑名单还没在这里核对过，现在加密不了。先同步一次，核对名单。"
              : "这台电脑还不在名单里，现在加密不了。先在设置里建好恢复口令，或者申请加入。"}
          </p>
          <Button
            onClick={() =>
              void go(
                outside === "recipient_confirmation"
                  ? to("sync")
                  : to("settings", "computers"),
              )
            }
          >
            去看看
          </Button>
        </div>
      ) : (
        may !== "not_provided" && <ImpactState impact={impact} />
      )}
      <Facts
        items={[
          ["改不回来", "加密后不能在这里看、改、删，也不能改英文名"],
          ["别的电脑", "先在名单里，才能继续收到它的更新"],
          ["别丢口令", "电脑和恢复口令都丢了，它就再也打不开"],
          ["推送", "加密后马上推到私有仓库，所以要连得上"],
          layouts.length > 0 && [
            "用到它的",
            layouts.map((l) => nameOf("layout", l)).join("、"),
          ],
        ]}
      />
      {preview && (
        <>
          {changed > 0 ? (
            <Fold
              title={`${changed} 份配置的文件要换成只有你能读的，会先等你决定`}
            >
              <ImpactOf preview={preview} library={false} />
            </Fold>
          ) : (
            readers.length > 0 && (
              <p className="sub">
                写给 agent 的内容不变。
                {!preview.tightens &&
                  "那些文件要是别的账户也能读，在 Agent 里再写一次，就会改成只有你的账户能读。"}
              </p>
            )
          )}
          {closing.length > 0 && (
            <div>
              <p>
                这些文件现在别的账户也能读，加密成功以后会一起改成只有你能读：
              </p>
              <ul className="bullets" aria-label="会改成只有你能读的文件">
                {closing.map(({ path }) => (
                  <li key={path}>
                    <PathText path={path} />
                  </li>
                ))}
              </ul>
            </div>
          )}
          {open.length > 0 && (
            <div>
              <p className="mark">这些文件收不紧，加密以后别的账户还是能读：</p>
              <ul className="bullets" aria-label="收不紧的文件">
                {open.map(({ path, why = "" }) => (
                  <li key={path}>
                    <PathText path={path} />{" "}
                    <span className="sub">{oneLine(why)}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {!changed && <Unworked items={preview.unresolved} />}
          {preview.notice && (
            <Fold title="加密以后，哪里还有明文">
              <Reused>
                <StillPlain text={preview.notice} />
              </Reused>
            </Fold>
          )}
        </>
      )}
      {may !== "ready" && (
        <p className="sub">
          {may === "off"
            ? "这个网页没开需要的权限。到 App 里做，或者重启 Continuo Web 并加上 --allow-writes --allow-admin --allow-network。"
            : "这个版本还不能加密。"}
        </p>
      )}
      <Trouble saving={saving} />
    </Modal>
  );
}
