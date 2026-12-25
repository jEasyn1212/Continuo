// A new answer of the library can be on screen a moment before React runs its effects. What the
// person does in that moment has to hold.
import { act, cleanup, render, screen } from "@testing-library/react";
import { useLayoutEffect } from "react";
import { afterEach, expect, test } from "vitest";
import { useText, type Draft } from "./Editor";
import type { Entry } from "./types";

afterEach(cleanup);
const version = (content: string) => ({ content, version: content }) as Entry;

let draft: Draft;
/** `meanwhile` runs as soon as `read` is on screen, before React's delayed effects. */
function Page({ read, meanwhile }: { read: Entry; meanwhile?: () => void }) {
  draft = useText(read);
  useLayoutEffect(() => meanwhile?.(), [read]);
  return (
    <p>
      {draft.text} {draft.theirs ? "conflict" : "settled"}
    </p>
  );
}

test("My text stays chosen when the library is read again at that moment", () => {
  const { rerender } = render(<Page read={version("old")} />);
  act(() => draft.edit("mine"));
  rerender(<Page read={version("theirs")} />);
  screen.getByText("mine conflict");
  rerender(
    <Page read={version("theirs")} meanwhile={() => draft.keepMine()} />,
  );
  screen.getByText("mine settled");
  expect(draft.base!.content).toBe("theirs");
  expect(draft.dirty).toBe(true);
});

test("What is typed at that moment is not replaced by what was read", () => {
  const { rerender } = render(<Page read={version("old")} />);
  rerender(
    <Page read={version("newer")} meanwhile={() => draft.edit("mine")} />,
  );
  screen.getByText(/^mine/);
});

test("A file of Windows lines keeps them, whatever the text area makes of them", () => {
  render(<Page read={version("one\r\ntwo\r\n")} />);
  act(() => draft.edit("one\ntwo\nthree\n"));
  expect(draft.text).toBe("one\r\ntwo\r\nthree\r\n");
  act(() => draft.edit("one\ntwo\n"));
  expect(draft.dirty).toBe(false);
  cleanup();
  // Mixed ones are the person's own.
  render(<Page read={version("one\r\ntwo\n")} />);
  act(() => draft.edit("one\ntwo\nthree\n"));
  expect(draft.text).toBe("one\ntwo\nthree\n");
});
