/*
 * 每个操作答什么由用例写死的夹具，没写死的由 `Fake` 答。「同步」「待处理」「设置」这几页里
 * 大多是服务说了什么、页面该怎么说，写死回答比在 `Fake` 里一处处改清楚。
 *
 *     const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
 *     vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
 *     beforeEach(() => begin(invoke));
 */
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import type { Mock } from "vitest";
import { App } from "../shell/App";
import { Fake, type Answer } from "../shell/fake.testing";
import type { Held, Status } from "../common/sync/model";

export type Params = Record<string, unknown>;
/** 服务拒绝了。 */
export class No {
  constructor(
    readonly code: string,
    readonly details: Params = {},
    readonly message?: string,
  ) {}
}
/** 要在本机确认；`after` 是人点头以后的回答。 */
export class Ask {
  constructor(readonly after: unknown = {}) {}
}

export const world = {
  /** 一个操作的回答：数据、`No`、`Ask`，或者按参数算出来的其中一种。 */
  answers: {} as Record<string, unknown>,
  /** App 自己上一次去看的结果。 */
  last: null as { at: number; error: object | null } | null,
  fake: new Fake(),
};
export const made = (method: string) =>
  world.fake.calls(method).filter((c) => c.command === "api_call");
export const confirmed = (method: string) =>
  world.fake.calls(method).filter((c) => c.command === "api_confirm");

const no = ({ code, details, message }: No): Answer => ({
  ok: false,
  error: { code, details, message: message ?? "words of the service" },
});

export function begin(invoke: Mock) {
  localStorage.clear();
  const { answers } = Object.assign(world, {
    answers: {},
    last: null,
    fake: new Fake(),
  });
  const { fake } = world;
  invoke.mockReset();
  invoke.mockImplementation(
    async (command: string, args: { method: string; params: Params }) => {
      if (command === "last_check") return world.last;
      const { method, params } = args ?? {};
      let answer = method && answers[method];
      if (typeof answer === "function") answer = await answer(params, command);
      if (!method || answer === undefined) return fake.invoke(command, args);
      fake.sent.push({ command, method, params });
      if (answer instanceof Ask)
        answer =
          command === "api_confirm"
            ? answer.after
            : new No("needs_local_confirmation", {
                method,
                binding: "36769d7f" + "0".repeat(56),
                code: "3676-9D7F",
                assurance: "owner",
                summary: ["what core computed"],
                effects: [],
              });
      return {
        api_version: "2",
        // 每次都是新的一份，和真的一样：重读了，页面才知道。
        ...(answer instanceof No
          ? no(answer)
          : { ok: true, data: structuredClone(answer) }),
      };
    },
  );
}

/** 打开一页，等该读的都读到。 */
export async function open(at: string) {
  history.replaceState(null, "", `/#/${at}`);
  render(<App />);
  await settle();
}
/** 等到没有新的读取为止。慢的几样要等快的都答完、再过 40 毫秒才问（data/order.ts）。 */
export async function settle() {
  let asked;
  do {
    asked = world.fake.sent.length;
    await act(async () => new Promise((done) => setTimeout(done, 50)));
  } while (asked !== world.fake.sent.length);
}
type Where = Pick<ReturnType<typeof within>, "getByRole">;
export async function click(name: string | RegExp, where: Where = screen) {
  await act(async () => {
    fireEvent.click(where.getByRole("button", { name }));
  });
  await settle();
}
/** 右边这一页的文字；侧栏不算。 */
export const page = () => document.querySelector("main")!.textContent!;
export async function type(label: string, value: string) {
  await act(async () => {
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  });
}
/** 「⋯」里的一项；`at` 是第几个「⋯」，默认最后一个。 */
export async function menu(item: string | RegExp, at = -1) {
  await click(
    /^更多$/,
    within(
      screen.getAllByRole("button", { name: "更多" }).at(at)!.parentElement!,
    ),
  );
  await act(async () => {
    fireEvent.click(screen.getByRole("menuitem", { name: item }));
  });
  await settle();
}

const HEAD = "a".repeat(40);
export const STATUS: Status = {
  ...{ head: HEAD, checkout: HEAD, applied: HEAD, remote: HEAD },
  unpushed: 0,
  oldest: null,
  fetched_at: 1_797_000_000,
  external_changes: 0,
  held: [],
  pins: [],
  conflicts: [],
  notices: [],
  summary: null,
  paused: null,
  failure: null,
};
export const status = (more: Partial<Status>) => ({ ...STATUS, ...more });
export const HELD: Held = {
  item: "claude-work:skill:git-flow",
  key: { target: "claude-work", slot: "skill", id: "git-flow" },
  class: "confirm",
  reasons: [{ reason: "effect", kind: "executable_content" }],
  base: "b".repeat(64),
  candidate: "c".repeat(64),
  commits: ["d".repeat(40)],
  since: 1_797_000_000,
  effects: [
    { kind: "executable_content", detail: "scripts/run.sh", path: "run.sh" },
  ],
};
/** `sync.held` 的回答。 */
export const lists = (more: object) => ({
  held: [],
  pins: [],
  records: [],
  summary: null,
  notices: [],
  ...more,
});
export const REPORT = {
  remote: "git@github.com:someone/library.git",
  pushed: true,
  apply: { applied: [], held: [], disclosure: null },
};
