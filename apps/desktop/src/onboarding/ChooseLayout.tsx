import { useState } from "react";
import {
  call,
  Empty,
  ErrorNotice,
  useAgents,
  useLocalAction,
  useShell,
  useTitleIn,
} from "../common";
import { Ended, Needs, Recheck } from "./steps";
import { useChange, useFresh } from "../pages/start/turns";
import type { LayoutChange } from "../pages/start/types";

/** Which layout this machine follows: look at what it brings, then choose it. */
export function ChooseLayout() {
  const { layouts, layoutsError, loading, reload } = useAgents();
  const { sync } = useShell();
  const run = useLocalAction();
  const title = useTitleIn();
  const change = useChange();
  const [chosen, setChosen] = useState<string | null>(null);
  const id =
    chosen ??
    (layouts.length === 1 && !layouts[0].problem ? layouts[0].id : null);
  const preview = useFresh(id && sync ? `${id}@${sync.head}` : null, () =>
    call<LayoutChange>("layout.preview_switch", { layout: id }),
  );
  const picked = layouts.find((l) => l.id === id);
  const name = picked?.title ?? id;

  async function select(plan: string) {
    await change.go(() => run("layout.select", { layout: id, plan }));
  }
  if (layoutsError) return <ErrorNotice error={layoutsError} retry={reload} />;
  if (!layouts.length)
    return loading ? (
      <p role="status">正在读取布局…</p>
    ) : (
      <Empty title="这个知识库里还没有布局">
        <p>布局说明哪些内容装进哪个 agent。先导入一次内容，就会自动生成。</p>
      </Empty>
    );
  return (
    <Needs methods={["layout.preview_switch", "layout.select"]}>
      <p className="muted">
        布局说明哪些内容装进哪个 agent。这一步只记下本机的选择，不写 agent
        的文件。
      </p>
      <fieldset className="ob-choices">
        <legend className="ob-hidden">布局</legend>
        {layouts.map((layout) => (
          <label key={layout.id} className="ob-check">
            <input
              type="radio"
              name="layout"
              checked={layout.id === id}
              disabled={!!layout.problem || change.busy}
              onChange={() => setChosen(layout.id)}
            />
            <span>
              <strong>{layout.title ?? layout.id}</strong>
              <small>
                {layout.problem
                  ? "这个布局有问题，先不能用"
                  : `装进 ${layout.targets.map((t) => title(t.id, layout)).join("、") || "（空）"}`}
                {layout.needs.length > 0 &&
                  ` · 要先在本机设置 ${layout.needs.join("、")}`}
              </small>
              {layout.description && <small>{layout.description}</small>}
            </span>
          </label>
        ))}
      </fieldset>
      {preview.error ? (
        <ErrorNotice error={preview.error} retry={preview.reload} />
      ) : (
        preview.data && (
          <p>
            选「{name}」以后，本机会管理{" "}
            {preview.data.added.map((t) => title(t.id, picked)).join("、") ||
              "0 个 agent"}
            。
          </p>
        )
      )}
      <Ended change={change} now="还没有选好布局，agent 的文件没有动。" />
      <div className="actions">
        <Recheck />
        <button
          type="button"
          className="primary"
          disabled={!preview.data || preview.loading || change.busy}
          onClick={() => preview.data && void select(preview.data.digest)}
        >
          用这个布局
        </button>
      </div>
    </Needs>
  );
}
