import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { useLatest, useLoad } from "./requests";
afterEach(cleanup);

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (error: unknown) => void;
  const promise = new Promise<T>((a, b) => ((resolve = a), (reject = b)));
  return { promise, resolve, reject };
}

test("A slow answer for the previous entry never replaces the new one", async () => {
  const asked: Record<string, ReturnType<typeof deferred<string>>> = {
    a: deferred(),
    b: deferred(),
  };
  const { result, rerender } = renderHook(
    ({ id }) => useLoad(id, () => asked[id].promise),
    { initialProps: { id: "a" } },
  );
  rerender({ id: "b" });
  await act(async () => asked.b.resolve("content of b"));
  expect(result.current.data).toBe("content of b");
  await act(async () => asked.a.resolve("content of a"));
  expect(result.current.data).toBe("content of b");
});

test("The previous entry's content and error are gone as soon as the key changes", async () => {
  const seen: unknown[] = [];
  const { result, rerender } = renderHook(
    ({ id }) => {
      const loaded = useLoad(id, () =>
        id === "a" ? Promise.resolve("A") : new Promise<string>(() => {}),
      );
      seen.push([id, loaded.data]);
      return loaded;
    },
    { initialProps: { id: "a" as string | null } },
  );
  await waitFor(() => expect(result.current.data).toBe("A"));
  rerender({ id: "b" });
  expect(seen).not.toContainEqual(["b", "A"]);
  expect(result.current.loading).toBe(true);
  rerender({ id: null });
  expect(result.current).toMatchObject({ data: undefined, loading: false });
});

test("Reloading keeps the content on screen, and only the newest answer counts", async () => {
  const rounds = [deferred<number>(), deferred<number>(), deferred<number>()];
  let round = 0;
  const { result } = renderHook(() =>
    useLoad("k", () => rounds[round++].promise),
  );
  await act(async () => rounds[0].resolve(0));
  act(() => result.current.reload());
  expect(result.current).toMatchObject({ data: 0, loading: true });
  act(() => result.current.reload());
  await act(async () => rounds[2].resolve(2));
  await act(async () => rounds[1].reject(new Error("late failure")));
  expect(result.current).toMatchObject({ data: 2, loading: false });
  expect(result.current.error).toBeUndefined();
});

test("An older action is stale once a newer one began or the page is gone", () => {
  const { result, unmount } = renderHook(() => useLatest());
  const first = result.current.begin();
  const second = result.current.begin();
  expect([first(), second()]).toEqual([false, true]);
  unmount();
  expect(second()).toBe(false);
});
