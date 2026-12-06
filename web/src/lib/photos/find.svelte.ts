// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos for the app's one search: the photos that match (`photoSearch`,
// the viewer's own library only), and the people, pets, places and albums
// whose names do. The command palette and the search page each keep one.

import { PhotoAlbumsStore, PhotoPeopleStore, PhotoPlacesStore, PhotoSearchStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { app } from "$lib/session.svelte.js";

/** A person, pet, place or album whose name matched. */
export interface PhotoCollectionHit {
  kind: "person" | "pet" | "place" | "album";
  id: string;
  name: string;
  href: string;
  /** People and pets: their `PhotoDetection` cover, for `FaceCover`. */
  face?: any;
  /** Places and albums: a cover thumbnail's URL, as GraphQL gives it. */
  thumbUrl?: string | null;
  count?: number;
}

interface Names {
  clusters: any[];
  places: any[];
  albums: any[];
}

const KIND_LABEL = { person: "Person", pet: "Pet", place: "Place", album: "Album" } as const;
export const kindLabel = (hit: PhotoCollectionHit) => KIND_LABEL[hit.kind];

/** Whether the viewer has any photos to search: their own, or albums shared with them. */
export const searchesPhotos = () => !!(app.photos.libraryId || app.photos.shared);

export class PhotoFinder {
  hits = $state.raw<any[]>([]);
  collections = $state.raw<PhotoCollectionHit[]>([]);
  /** The query the results are for. */
  answered = $state("");
  loading = $state(false);
  #asked = 0;
  #names: Promise<Names> | null = null;

  /** Names are read once per finder, the first time something is looked for. */
  #loadNames(): Promise<Names> {
    const own = !!app.photos.libraryId;
    const cached = { policy: "CacheOrNetwork" as const };
    this.#names ??= Promise.all([
      own ? request(new PhotoPeopleStore(), {}, cached).then((data) => [...data.people, ...data.pets]).catch(() => []) : [],
      own ? request(new PhotoPlacesStore(), {}, cached).then((data) => data.photoPlaces).catch(() => []) : [],
      request(new PhotoAlbumsStore(), {}, cached).then((data) => data.photoAlbums).catch(() => []),
    ]).then(([clusters, places, albums]) => ({ clusters, places, albums }));
    return this.#names;
  }

  /** Read names afresh next time: an album made or a person named since. */
  forget(): void {
    this.#names = null;
  }

  /** Look for `query`: up to `photos` photos and `named` people, places and albums. */
  async find(query: string, { photos, named }: { photos: number; named: number }): Promise<void> {
    const asked = ++this.#asked;
    const text = query.trim();
    if (text.length < 2) {
      this.hits = [];
      this.collections = [];
      this.answered = "";
      this.loading = false;
      return;
    }
    this.loading = true;
    const [hits, names] = await Promise.all([
      app.photos.libraryId && photos > 0
        ? request(new PhotoSearchStore(), { query: text, first: photos }).then((data) => data.photoSearch).catch(() => [])
        : [],
      this.#loadNames(),
    ]);
    if (asked !== this.#asked) return;
    this.hits = hits;
    this.collections = match(names, text).slice(0, named);
    this.answered = text;
    this.loading = false;
  }
}

/** Names that start with the query first, then those with a word that does, then the rest that contain it. */
function match(names: Names, text: string): PhotoCollectionHit[] {
  const needle = text.toLocaleLowerCase();
  const rank = (name: string) => {
    const hay = name.toLocaleLowerCase();
    if (hay.startsWith(needle)) return 0;
    if (hay.split(/\s+/).some((word) => word.startsWith(needle))) return 1;
    return hay.includes(needle) ? 2 : -1;
  };
  const all: (PhotoCollectionHit & { rank: number })[] = [
    ...names.clusters.filter((cluster) => cluster.name && !cluster.hidden).map((cluster) => ({
      kind: cluster.kind === "PET" ? ("pet" as const) : ("person" as const),
      id: cluster.id,
      name: cluster.name,
      href: `/photos/people/${cluster.id}`,
      face: cluster.cover,
      count: cluster.assetCount,
      rank: rank(cluster.name),
    })),
    ...names.places.filter((place) => !sameNamedChild(names.places, place)).map((place) => ({ kind: "place" as const, id: place.tagId, name: place.name, href: `/photos/places/${place.tagId}`, thumbUrl: place.cover?.thumbUrl ?? null, count: place.assetCount, rank: rank(place.name) })),
    ...names.albums.map((album) => ({ kind: "album" as const, id: album.id, name: album.title, href: `/photos/albums/${album.id}`, thumbUrl: album.cover?.thumbUrl ?? null, count: album.itemCount, rank: rank(album.title) })),
  ];
  return all
    .filter((hit) => hit.rank >= 0)
    .sort((a, b) => a.rank - b.rank || (b.count ?? 0) - (a.count ?? 0))
    .map(({ rank: _, ...hit }) => hit);
}

/** Lisbon the city sits in Lisbon the region: the city is the one meant, and one "Lisbon" is listed. */
const sameNamedChild = (places: any[], place: any) => places.some((each) => each.parentId === place.tagId && each.name === place.name);
