// SPDX-License-Identifier: AGPL-3.0-only

export const BACKDROP_SOURCE = Symbol("backdrop source");
export type BackdropSource = (src?: string | null, dim?: boolean) => void;

export const CATALOG_SCENE = Symbol("catalog scene");

export interface CatalogScene {
  backdrop: (routeKey: string, src?: string | null) => void;
  focusNav: (routeKey: string) => void;
}
