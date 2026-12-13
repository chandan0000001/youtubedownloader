import { createContext } from "react";
export type PageMetadata = {
  title: string;
  description: string;
  noindex: boolean;
};
export const SeoContext = createContext<((page: PageMetadata) => void) | null>(
  null,
);
