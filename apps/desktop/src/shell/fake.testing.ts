/*
 * 新页面的用例共用的假后端：一个小库、两家 agent 四份配置，记得住写进去的东西。回答的样子照
 * 本机服务（docs/m1-interfaces.md）。只顶替 Tauri 的那一条通道，界面这边的代码全是真的。
 *
 *     const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
 *     vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
 *     beforeEach(() => { fake = new Fake(); invoke.mockImplementation(fake.invoke); });
 */
import { OPERATIONS } from "../operations";
import type { Entry, Kind, Pin, Row, Use } from "../common/entry/types";
import type { SetFields } from "../common/entry/words";

type Params = Record<string, unknown>;
export type Answer = { ok: boolean; data?: unknown; error?: unknown };
export const ok = (data: unknown): Answer => ({ ok: true, data });
export const no = (
  code: string,
  details: object = {},
  message = "words of the service",
): Answer => ({ ok: false, error: { code, message, details } });

interface Stored {
  kind: Kind;
  id: string;
  title: string;
  content: string;
  encrypted?: boolean;
  description?: string;
  vendor?: boolean;
  /** 技能里除了 `SKILL.md` 的文件；`null` 是不能当文字看的。 */
  files?: Record<string, { content: string | null; executable?: boolean }>;
  pins?: Pin[];
  unreadable?: string;
  required_by?: string[];
}
const note = (id: string, title: string, body: string, about?: string) => ({
  kind: "note" as const,
  id,
  title,
  description: about,
  content: `---\ntitle: ${JSON.stringify(title)}\n${about ? `description: ${JSON.stringify(about)}\n` : ""}---\n${body}\n`,
});

/** 一个技能，要用时放进 `entries`，再在 `sets` 里给谁用。 */
export const skill = (
  id: string,
  about: string,
  more: Partial<Stored> = {},
): Stored => ({
  ...{ kind: "skill" as const, id, title: id, description: about },
  content: `---\nname: ${id}\ndescription: ${JSON.stringify(about)}\n---\n# ${id}\n\n1. 先看。\n`,
  ...more,
});

const LANDINGS = [
  ["claude-work", "claude-code", "work"],
  ["claude-personal", "claude-code", "personal"],
  ["codex", "codex", null],
  ["codex/work", "codex", "work"],
] as const;
const ready = { state: "ready" };

export class Fake {
  head = 1;
  sent: { command: string; method: string; params: Params }[] = [];
  entries: Stored[] = [
    note("rules", "规矩", "先问再做。"),
    note("weekly", "周报怎么写", "先写结果。\n\n- 一件事一行", "写周报时"),
    note("travel", "出门的偏好", "靠窗。"),
    note("draft", "旧模板", "留着自己用。"),
  ];
  sets: Record<string, SetFields> = {
    common: { title: "共用", always: ["rules"], manual: ["draft"] },
    work: {
      title: "工作",
      on_demand: [{ note: "weekly", when: "写周报时" }],
      only: { notes: { weekly: ["claude-code"] } },
    },
    personal: { title: "个人", always: ["travel"] },
  };
  /** 要在本机确认的操作。确认框的回答在 `approve`。 */
  confirming = new Set<string>();
  approve: "yes" | "no" = "yes";
  /** 高风险的那几个操作，macOS 要验证是本人。 */
  owner = new Set<string>();
  sync: Params = {
    held: [],
    pins: [],
    conflicts: [],
    notices: [],
    summary: null,
    paused: null,
    failure: null,
    last_error: null,
    unpushed: 0,
    oldest: null,
    fetched_at: Math.floor(Date.now() / 1000) - 120,
    external_changes: 0,
    remote: "r",
    remote_configured: true,
  };
  held: Params = { held: [], records: [], pins: [], code_changes: [] };
  machine: Params = {
    targets: LANDINGS.map(([target, agent]) => ({
      target,
      agent,
      regions: [
        {
          region: { target, path: `~/.${target}/A.md`, locator: null },
          status: "clean",
          actions: [],
          other_targets: [],
          candidates: [],
        },
      ],
    })),
    unavailable: [],
  };
  devices: Params = {
    recipients: null,
    review: null,
    pending: [],
    paused: false,
  };
  secrets: Params = {
    published: [],
    local_only: [],
    drafts: [],
    paused: false,
    uses: [],
  };
  /** 覆盖或补上某个操作的回答；答 `undefined` 就还用默认的。 */
  answers: Record<string, (params: Params) => Answer | undefined> = {};

  /** 先不答的操作；去掉以后才答。 */
  slow = new Set<string>();
  /** 这个版本还没有的操作。 */
  without = new Set<string>();

  calls = (method: string) => this.sent.filter((s) => s.method === method);

  private usesOf({ kind, id }: Stored): Row["sets"] {
    const only = (set: SetFields) =>
      set.only?.[
        ({ note: "notes", skill: "skills", mcp: "mcp" } as const)[kind]
      ]?.[id];
    return Object.entries(this.sets).flatMap(([name, set]) => {
      const found = (use: Use, when?: string) => [
        {
          id: name,
          use,
          ...(when && { when }),
          ...(only(set) && { only: only(set) }),
        },
      ];
      if (kind === "skill")
        return set.skills?.includes(id) ? found("skill") : [];
      if (kind === "mcp") return set.mcp?.includes(id) ? found("mcp") : [];
      if (set.always?.includes(id)) return found("always");
      if (set.manual?.includes(id)) return found("manual");
      const later = set.on_demand?.find((d) => d.note === id);
      return later ? found("on_demand", later.when) : [];
    });
  }
  private row = (one: Stored): Row => ({
    kind: one.kind,
    id: one.id,
    title: one.encrypted ? one.id : one.title,
    ...(one.description && !one.encrypted && { description: one.description }),
    version: `${one.id}-${one.content.length}-${one.encrypted ? "x" : ""}${one.files ? JSON.stringify(one.files).length : ""}`,
    sets: this.usesOf(one),
    layouts: ["office"],
    encrypted: !!one.encrypted,
    vendor: !!one.vendor,
    ...(one.unreadable && { unreadable: one.unreadable }),
    ...(one.required_by && { required_by: one.required_by }),
  });
  private setRow = (id: string): Row => ({
    kind: "set",
    id,
    title: this.sets[id].title ?? id,
    version: `${id}-${JSON.stringify(this.sets[id]).length}`,
    sets: [],
    layouts: ["office"],
    encrypted: false,
    vendor: false,
    ...(id === "common" && { common: true }),
  });

  private read({ kind, id, path }: Params): Answer {
    if (kind === "set" && this.sets[id as string])
      return ok({
        ...this.setRow(id as string),
        path: `sets/${id}.toml`,
        content: "",
        fields: this.sets[id as string],
      });
    if (kind === "layout")
      return ok({
        ...{ kind, id, title: "办公室", version: "l", sets: [], layouts: [] },
        fields: {
          targets: [
            { id: "claude-work", agent: "claude-code", set: "work" },
            { id: "claude-personal", agent: "claude-code", set: "personal" },
            { id: "codex", agent: "codex", native_profiles: { work: "work" } },
          ],
        },
      });
    const found = this.entries.find((e) => e.kind === kind && e.id === id);
    if (!found) return no("not_found");
    const file = path === undefined ? null : found.files?.[path as string];
    if (file === undefined) return no("not_found");
    const content = file ? file.content : found.content;
    return ok({
      ...this.row(found),
      path: found.vendor
        ? `vendor/${id}/default/SKILL.md`
        : `${kind}s/${id}${found.encrypted ? ".age" : ""}`,
      content: found.encrypted ? null : content,
      ...(content === null && { unavailable: "binary" }),
      ...(kind === "skill" && {
        files: [
          [
            found.vendor ? "default/SKILL.md" : "SKILL.md",
            { content: found.content, executable: false },
          ] as const,
          ...Object.entries(found.files ?? {}),
        ].map(([path, { content, executable }]) => ({
          ...{ path, sha256: "", len: content?.length ?? 9 },
          executable: !!executable,
        })),
      }),
      ...(found.pins && { pins: found.pins }),
      ...(found.encrypted && { unavailable: "encrypted" }),
    } satisfies Entry);
  }

  private versionOf({ kind, id }: Params): string | undefined {
    if (kind === "set") return this.setRow(id as string).version;
    const found = this.entries.find((e) => e.kind === kind && e.id === id);
    return found && this.row(found).version;
  }
  private write(params: Params): Answer {
    const { kind, id, content, fields, expected, path } = params;
    if ((expected ?? undefined) !== this.versionOf(params))
      return no("plan_changed");
    this.head++;
    if (kind === "set") this.sets[id as string] = fields as SetFields;
    else if (path !== undefined) {
      const one = this.entries.find((e) => e.kind === kind && e.id === id)!;
      const { from = path, executable } = params;
      const { [from as string]: old, ...files } = one.files ?? {};
      one.files = {
        ...files,
        [path as string]: {
          content: content as string,
          executable: (executable as boolean) ?? !!old?.executable,
        },
      };
    } else {
      const text = content as string;
      const title = /^title: (.*)$/m.exec(text)?.[1] ?? (id as string);
      const about = /^description: (.*)$/m.exec(text)?.[1];
      const at = this.entries.findIndex((e) => e.kind === kind && e.id === id);
      const next: Stored = {
        ...this.entries[at],
        kind: kind as Kind,
        id: id as string,
        title: title.replace(/^"|"$/g, ""),
        content: text,
        ...(about && { description: about.replace(/^"|"$/g, "") }),
      };
      if (at < 0) this.entries.push(next);
      else this.entries[at] = next;
    }
    return ok({
      written: true,
      version: this.versionOf(params),
      apply: { applied: [], held: [] },
    });
  }

  private answer(method: string, params: Params): Answer {
    const own = this.answers[method]?.(params);
    if (own) return own;
    switch (method) {
      case "system.describe":
        return ok({
          operations: Object.keys(OPERATIONS).map((name) => ({
            method: name,
            write: false,
            network: false,
            admin: false,
            confirm: "never",
            implemented: !this.without.has(name),
          })),
        });
      case "system.version":
        return ok({ version: "0.0.0" });
      case "sync.status":
        return ok({
          head: `h${this.head}`,
          applied: `h${this.head}`,
          ...this.sync,
        });
      case "library.list":
        return ok({
          head: `h${this.head}`,
          entries: [
            ...this.entries.map(this.row),
            ...Object.keys(this.sets).map(this.setRow),
            {
              ...{
                kind: "layout",
                id: "office",
                title: "办公室",
                version: "l",
              },
              ...{ sets: [], layouts: [], encrypted: false, vendor: false },
            },
          ],
        });
      case "layout.list":
        return ok({
          layouts: [
            {
              id: "office",
              title: "办公室",
              description: null,
              selected: true,
              needs: [],
              problem: null,
              targets: LANDINGS.map(([id, agent]) => ({
                id,
                agent,
                role: id.includes("/")
                  ? {
                      kind: "profile_increment",
                      profile: "work",
                      root: "codex",
                    }
                  : { kind: "whole" },
                status: ready,
              })),
            },
          ],
        });
      case "adapter.list":
        return ok({
          adapters: [
            {
              landings: LANDINGS.map(([id, , persona]) => ({
                id,
                title: id,
                persona,
                status: ready,
              })),
            },
          ],
        });
      case "local.scan":
        return ok({ instances: [] });
      case "library.read":
        return this.read(params);
      case "library.preview":
        return ok({
          plan: `plan-${this.head}-${JSON.stringify(params).length}`,
          version: this.versionOf(params) ?? null,
          unchanged: false,
          assurance: null,
          effects: [],
          changes: [],
          sets: [],
          layouts: [],
          targets: [],
        });
      case "library.write":
        return this.write(params);
      case "library.delete": {
        this.head++;
        if (params.path) {
          const one = this.entries.find((e) => e.id === params.id)!;
          delete one.files![params.path as string];
        } else this.entries = this.entries.filter((e) => e.id !== params.id);
        return ok({ written: true, version: null, apply: { applied: [] } });
      }
      case "local.status":
        return ok(this.machine);
      case "sync.held":
        return ok(this.held);
      case "device.list":
        return ok(this.devices);
      case "secret.list":
        return ok(this.secrets);
      default:
        return no("not_found");
    }
  }

  invoke = async (
    command: string,
    args: { method: string; params: Params } = { method: "", params: {} },
  ) => {
    if (command === "last_check" || command === "drafts") return null;
    const { method, params } = args;
    this.sent.push({ command, method, params });
    while (this.slow.has(method))
      await new Promise((resolve) => setTimeout(resolve, 5));
    let answer: Answer;
    if (command === "api_confirm")
      answer =
        this.approve === "yes"
          ? this.answer(method, params)
          : no("confirmation_declined");
    else if (this.confirming.has(method))
      answer = no("needs_local_confirmation", {
        method,
        binding: "ab12cd34" + "0".repeat(56),
        code: "AB12-CD34",
        assurance: this.owner.has(method) ? "owner" : "presence",
        summary: ["本机服务算出来的说明"],
        details: [],
        effects: [],
        overview: null,
      });
    else answer = this.answer(method, params);
    return { api_version: "2", ...answer };
  };
}
