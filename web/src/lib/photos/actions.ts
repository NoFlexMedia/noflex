// SPDX-License-Identifier: AGPL-3.0-only
//
// What can be done to photos, one or many: the mutations behind the action
// bar and the viewer. Saving them is a zip (`components/photos/download.ts`).

import {
  AddToPhotoAlbumStore,
  DeletePhotosStore,
  EditPhotosStore,
  EmptyPhotoTrashStore,
  RemoveFromPhotoAlbumStore,
  RestorePhotosStore,
  SetPhotosArchivedStore,
  SetPhotosFavoriteStore,
  TrashPhotosStore,
} from "$houdini";
import { request } from "$lib/graphql.js";
import type { PhotoTile } from "./timeline.svelte.js";

export async function setFavorite(ids: string[], favorite: boolean): Promise<PhotoTile[]> {
  return (await request(new SetPhotosFavoriteStore(), { workIds: ids, favorite })).setPhotosFavorite;
}

export async function setArchived(ids: string[], archived: boolean): Promise<PhotoTile[]> {
  return (await request(new SetPhotosArchivedStore(), { workIds: ids, archived })).setPhotosArchived;
}

export async function trash(ids: string[]): Promise<PhotoTile[]> {
  return (await request(new TrashPhotosStore(), { workIds: ids })).trashPhotos;
}

export async function restore(ids: string[]): Promise<PhotoTile[]> {
  return (await request(new RestorePhotosStore(), { workIds: ids })).restorePhotos;
}

/** Delete trashed photos for good; returns the ids that went. */
export async function deleteForever(ids: string[]): Promise<string[]> {
  return (await request(new DeletePhotosStore(), { workIds: ids })).deletePhotos;
}

export async function emptyTrash(): Promise<string[]> {
  return (await request(new EmptyPhotoTrashStore())).emptyPhotoTrash;
}

export interface EditInput {
  takenAt?: string;
  shiftMinutes?: number;
  location?: { latitude: number; longitude: number };
  clearLocation?: boolean;
}

export async function edit(ids: string[], input: EditInput): Promise<PhotoTile[]> {
  return (await request(new EditPhotosStore(), { workIds: ids, input })).editPhotos;
}

export async function addToAlbum(album: string, ids: string[]): Promise<{ id: string; title: string; itemCount: number }> {
  return (await request(new AddToPhotoAlbumStore(), { id: album, workIds: ids })).addToPhotoAlbum;
}

export async function removeFromAlbum(album: string, ids: string[]): Promise<{ itemCount: number }> {
  return (await request(new RemoveFromPhotoAlbumStore(), { id: album, workIds: ids })).removeFromPhotoAlbum;
}
