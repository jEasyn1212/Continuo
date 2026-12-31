/*
 * 先读人正看着的，再读慢的。本机服务一次忙不过来几样：一起问，快的也要陪着慢的等。列表和打开的
 * 那一条算「先」，每份配置写成什么样、等决定的、电脑和密钥算「后」，等前面的都答完再问。
 */
const front = new Set<Promise<unknown>>();

export function readFirst<T>(load: () => Promise<T>): Promise<T> {
  const asked = load();
  const done = asked.then(
    () => {},
    () => {},
  );
  front.add(done);
  void done.then(() => front.delete(done));
  return asked;
}
/** 列表答完，页面才知道打开的是哪一条，才去读它：给它留一点时间排到前面。 */
const GRACE = 40;
export async function readLater<T>(load: () => Promise<T>): Promise<T> {
  do {
    await Promise.all(front);
    await new Promise((resolve) => setTimeout(resolve, GRACE));
  } while (front.size);
  return load();
}
