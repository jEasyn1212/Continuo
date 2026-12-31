/** 时间怎么写。一律传秒（本机服务给的都是），只在给人看的时候用，不拿来判断先后。 */
const date = (seconds: number) => new Date(seconds * 1000);
const midnight = (at: Date) =>
  new Date(at.getFullYear(), at.getMonth(), at.getDate()).getTime();
const DAY = 86_400_000;

/** 「今天」「昨天」「12 月 29 日」；不是今年的带上年份。同步记录按它分段。 */
export function dayText(seconds: number, now = new Date()): string {
  const at = date(seconds);
  const days = Math.round((midnight(now) - midnight(at)) / DAY);
  if (days === 0) return "今天";
  if (days === 1) return "昨天";
  const day = `${at.getMonth() + 1} 月 ${at.getDate()} 日`;
  return at.getFullYear() === now.getFullYear()
    ? day
    : `${at.getFullYear()} 年 ${day}`;
}
/** 「09:12」 */
export function clockText(seconds: number): string {
  const at = date(seconds);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(at.getHours())}:${two(at.getMinutes())}`;
}
/** 「今天 14:32」 */
export const timeText = (seconds: number, now?: Date) =>
  `${dayText(seconds, now)} ${clockText(seconds)}`;
/** 「刚刚」「2 分钟前」「3 小时前」，一天以上写日期。 */
export function agoText(seconds: number, now = new Date()): string {
  const minutes = Math.floor((now.getTime() / 1000 - seconds) / 60);
  if (minutes < 1) return "刚刚";
  if (minutes < 60) return `${minutes} 分钟前`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)} 小时前`;
  return dayText(seconds, now);
}
