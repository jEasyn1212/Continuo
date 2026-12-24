import { expect, test } from "vitest";
import { settledText } from "./runText";

test("What became of an interrupted operation says whether it has to be done again", () => {
  const title = "发布密钥";
  expect(settledText({ title, publication: "published" })).toBe(
    "上次中断的「发布密钥」已经推到私有仓，不用重做。",
  );
  const error = { message: "原文件已变化" };
  expect(settledText({ title, publication: "published", error })).toBe(
    "上次中断的「发布密钥」已经推到私有仓：原文件已变化。",
  );
  // Given up without knowing that it had arrived.
  const undo = "要取消信任，另外移除这台设备";
  expect(
    settledText({ title, publication: "published", given_up: true, undo }),
  ).toBe(
    `你放弃的「${title}」其实已经推到私有仓了，会照常同步到各台电脑。${undo}。`,
  );
  expect(settledText({ title, publication: "not_published" })).toBe(
    "上次中断的「发布密钥」没有推上去，已经退回到操作之前。还需要的话，重做一次。",
  );
});
