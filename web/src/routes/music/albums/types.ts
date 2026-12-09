// SPDX-License-Identifier: AGPL-3.0-only

/** The Albums tab's release types, as `?type=` names them. */
export const RELEASE_TYPES = [
  { value: "", label: "All" },
  { value: "album", label: "Albums" },
  { value: "ep,single", label: "EPs and singles" },
  { value: "live", label: "Live" },
  { value: "compilation", label: "Compilations" },
];

/** `works`' filter for albums of `type` (`ALBUM_TYPE` slugs, comma-separated), or all of them. */
export function albumsFilter(type: string | null) {
  const values = type ? type.split(",").filter(Boolean) : [];
  return { kinds: ["ALBUM"], ...(values.length ? { rules: { rules: [{ facet: "ALBUM_TYPE", values }] } } : {}) };
}
