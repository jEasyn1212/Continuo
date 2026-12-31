import { createContext, useContext } from "react";
import type { useTheme } from "../common/ui";

export type Theme = ReturnType<typeof useTheme>;
export const ThemeContext = createContext<Theme | null>(null);
/** 现在是浅是深，和换过去。存在这台电脑上，不进仓库。 */
export function useThemeChoice() {
  const theme = useContext(ThemeContext);
  if (!theme) throw new Error("Theme is missing");
  return {
    theme: theme.theme,
    setTheme: (next: Theme["theme"]) =>
      next !== theme.theme && theme.toggleTheme(),
  };
}
