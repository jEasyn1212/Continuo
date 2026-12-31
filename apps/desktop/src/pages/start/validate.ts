// Checks while typing. The service checks again and has the last word.

const HIDDEN = /[\p{Cc}\p{Cf}]/u;

export const isId = (value: string) =>
  value.length <= 64 && /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/.test(value);

export function pathProblem(value: string): string | null {
  if (!value) return "请填位置。";
  if (HIDDEN.test(value)) return "里面有看不见的字符，请重新输入。";
  if (!/^(~\/|\/)/.test(value)) return "请写完整路径，以 / 或 ~/ 开头。";
  if (value.split("/").includes("..")) return "路径里不能有 .. 。";
  if (/^(~|~?\/+)$/.test(value.replace(/\/+$/, "") || "/"))
    return "请在主目录下起一个新文件夹的名字。";
  if (/^~\/\.continuo(\/|$)/.test(value))
    return "这里放着旧版 Continuo 的数据，请换一个位置。";
  return null;
}

export function deviceProblem(value: string): string | null {
  if (!value) return "请给这台电脑起个名字。";
  return isId(value)
    ? null
    : "只能用小写字母、数字和短横线，以字母开头，例如 studio-mac。";
}

export function remoteProblem(value: string): string | null {
  if (!value) return "请填私有仓库地址。";
  if (HIDDEN.test(value) || /\s/.test(value))
    return "地址里有空格或看不见的字符，请重新输入。";
  if (
    /^[a-z+]+:\/\/[^/]*:[^/]*@/i.test(value) ||
    /^https?:\/\/[^/]*@/i.test(value)
  )
    return "地址里不要带用户名、密码或令牌。";
  if (value.startsWith("/")) return pathProblem(value);
  return /^(https:\/\/github\.com\/|ssh:\/\/git@github\.com\/|git@github\.com:)[\w.-]+\/[\w.-]+$/.test(
    value,
  )
    ? null
    : "现在支持 GitHub 仓库，例如 git@github.com:名字/仓库.git，或者这台电脑上已有的裸仓库路径。";
}
