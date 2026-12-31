// 条目页共用的计算：标题怎么从开头的设置里读出来、存完说到哪一步。
import { describe, expect, it } from "vitest";
import type { Preview, Written } from "../../common/entry/types";
import { valueIn, withValue } from "./heading";
import { outcomeOf } from "./outcome";
import { idProblem, readText, reasonTexts } from "./words";

describe("标题", () => {
  it.each([
    ["title: 规矩", "规矩"],
    ['title: "说\\"好\\""', '说"好"'],
    ["title: 'it''s'", "it's"],
    ["description: x", ""],
    ["", ""],
    ["title: |\n  两行\n  标题", null],
    ["title: 一行\n  接着一行", null],
    ["title: [a, b]", null],
    ["title: a: b", null],
    ['title: "没关上', null],
  ])("%j → %j", (meta, title) => expect(valueIn(meta, "title")).toBe(title));

  it("只换标题那一行，别的一个字不动", () => {
    expect(withValue("a: 1\r\ntitle: 旧\r\nb: 2", "title", "$& 新")).toBe(
      'a: 1\r\ntitle: "$& 新"\r\nb: 2',
    );
    expect(withValue("a: 1", "title", "新")).toBe('title: "新"\na: 1');
    expect(withValue("", "title", "新")).toBe('title: "新"');
    expect(withValue("name: a", "description", "新")).toBe(
      'name: a\ndescription: "新"',
    );
  });
});

describe("存完说到哪一步", () => {
  const sync = {
    head: "2",
    unpushed: 0,
    remote_configured: true,
    failure: null,
    paused: false,
    conflicts: [],
  } as unknown as NonNullable<Parameters<typeof outcomeOf>[2]>;
  const key = (target: string) => ({ target, slot: "instructions", id: "a" });
  const saved = (
    apply: object | null,
    targets = ["work", "home"],
    written = true,
  ) => ({
    written: { written, version: "v", apply } as unknown as Written,
    preview: {
      targets: targets.map((target) => ({
        target,
        items: [`${target}:instructions:a`],
        reasons: [],
      })),
    } as unknown as Preview,
  });
  const say = (...args: Parameters<typeof outcomeOf>) =>
    outcomeOf(...args).map((l) => `${l.state} ${l.text}`);
  const name = (target: string) => target;

  it("写进了几份、推到仓库了", () =>
    expect(
      say(
        [
          saved({
            applied: [key("work"), key("home")],
          }),
        ],
        name,
        sync,
        "1",
      ),
    ).toEqual(["done 存好了", "done 写进了 2 份配置", "done 推到仓库了"]));

  it("一份配置写进了一条、另一条还在等：算在等的里面", () => {
    const lines = say(
      [
        saved(
          {
            applied: [key("work"), key("home")],
            held: [{ item: "home", key: key("home"), new: true }],
          },
          ["work", "home"],
        ),
      ],
      name,
      sync,
      "1",
    );
    expect(lines).toContain("done 写进了 1 份配置");
    expect(lines).toContain("you 1 份等你决定");
  });

  it("还没重读到存以后的样子时，不说已经推上去", () =>
    expect(say([saved({ applied: [] })], name, sync, "2").at(-1)).toBe(
      "soon 再推到仓库",
    ));

  it("以前就在等的不怪这次，是不是这次的由本机服务说；顺带写进的也说一声", () => {
    const old = { target: "work", slot: "instructions", id: "old" };
    const more = saved(
      {
        applied: [key("home"), { ...key("home"), id: "late" }],
        held: [
          { item: "x", key: { ...key("work"), id: "moved" }, new: true },
          { item: "y", key: old, new: false },
        ],
      },
      ["work", "home"],
    );
    const lines = say([more], name, sync, "1");
    expect(lines).toContain("you 1 份等你决定");
    expect(lines).toContain("note 顺带写进了以前没写的 1 处");
    expect(lines).toContain("note 另有 1 处以前的在等你决定");
    // 说这条不是新的，就算影响里有它，也不算这次的。
    const same = saved({
      applied: [],
      held: [{ item: "x", key: key("work"), new: false }],
    });
    expect(say([same], name, sync, "1").join()).not.toContain("份等你决定");
    // 老版本不说是不是新的：影响里没有它的，不算这次的。
    const quiet = saved({ applied: [], held: [{ item: "y", key: old }] });
    expect(say([quiet], name, sync, "1")).toContain(
      "note 另有 1 处以前的在等你决定",
    );
  });

  it("改动技能脚本时，别的配置上只是跟着换的连接不 inflate 保存后的配置份数", () => {
    const skillKey = (target: string) => ({
      target,
      slot: "skill",
      id: "release-check",
    });
    const mcpKey = (target: string) => ({
      target,
      slot: "mcp",
      id: "web-search",
    });
    const one = {
      written: {
        written: true,
        version: "v",
        apply: {
          applied: [],
          held: [
            {
              item: "claude-work:skill:release-check",
              key: skillKey("claude-work"),
              new: true,
            },
            {
              item: "codex/work:skill:release-check",
              key: skillKey("codex/work"),
              new: true,
            },
            {
              item: "claude-work:mcp:web-search",
              key: mcpKey("claude-work"),
              new: true,
            },
            {
              item: "claude-personal:mcp:web-search",
              key: mcpKey("claude-personal"),
              new: true,
            },
          ],
        },
      } as unknown as Written,
      preview: {
        targets: ["claude-work", "codex/work"].map((target) => ({
          target,
          items: [`${target}:skill:release-check`],
          reasons: [],
        })),
      } as unknown as Preview,
    };
    const lines = outcomeOf([one], name, sync, "1");
    expect(lines.map((l) => `${l.state} ${l.text}`)).toContain(
      "you 2 份等你决定",
    );
    expect(lines.find((l) => l.state === "you")?.item).toBe(
      "claude-work:skill:release-check",
    );
  });

  it("之前选了不再管的那份：说不写、要重新交给 Continuo，不说写进了", () => {
    const one = saved(
      {
        applied: [],
        unreachable: [{ target: "work", reason: "要重新接管" }],
      },
      ["work"],
    );
    one.preview.targets[0].reasons = [{ reason: "abandoned" }];
    const lines = outcomeOf([one], name, sync, "1");
    expect(lines[1]).toMatchObject({ state: "not", text: "1 份不写" });
    expect(lines[1].detail).toContain("要重新交给 Continuo 才会接着写");
    expect(lines.some((l) => l.text.startsWith("写进了"))).toBe(false);
  });

  it("算不出的那几份，存完也不说成不用改", () => {
    const one = saved({ applied: [] }, []);
    one.preview.unresolved = [{}, {}] as never;
    expect(say([one], name, sync, "1")).toContain(
      "not 有 2 份配置现在算不出，别的不用改",
    );
  });

  it("没有真的写：说和存着的一样", () =>
    expect(say([saved(null, [], false)], name, sync)).toEqual([
      "done 和存着的一样，没有要改的",
    ]));

  it("写进去那一步没做完：存好了，但不说写进了", () => {
    const lines = outcomeOf(
      [saved({ applied: [], error: { code: "io", message: "disk" } })],
      name,
      sync,
      "1",
    );
    expect(lines[1]).toMatchObject({
      state: "not",
      text: "还没写进 agent",
      raw: "disk (io)",
    });
  });

  it("推没推上去照实说", () => {
    const last = (over: object, automatic = true) =>
      say(
        [saved({ applied: [] })],
        name,
        { ...sync, ...over } as typeof sync,
        "1",
        automatic,
      ).at(-1);
    expect(last({ remote_configured: false })).toBe("note 只存在这台电脑上");
    expect(last({ unpushed: 1 })).toBe("soon 半分钟内推到仓库");
    expect(last({ unpushed: 1 }, false)).toBe("not 还没推到仓库");
    expect(last({ unpushed: 1, paused: true })).toBe("not 还没推到仓库");
  });
});

it("等 agent 版本的：别的都没事才会自动写进，不然版本对了还要问你", () => {
  const version = { reason: "version_unknown" };
  expect(reasonTexts([version])).toEqual([
    "认不出 agent 的版本，版本对了以后自动写进",
  ]);
  const asks = reasonTexts([version, { reason: "not_granted" }]);
  expect(asks[0]).toBe("认不出 agent 的版本，版本对了以后会先问你");
  expect(asks.join()).not.toContain("自动写进");
});

it("英文名和读法怎么说", () => {
  const taken = (id: string) => id === "rules";
  expect(idProblem("", taken)).toBe("");
  expect(idProblem("写邮件", taken)).toMatch("小写字母");
  expect(idProblem("rules", taken)).toMatch("已经有");
  expect(idProblem("mail", taken)).toBe("");
  expect(readText("on_demand", "写周报时")).toBe("写周报时读");
  expect(readText("always")).toBe("每次对话都读");
});
