// SPDX-License-Identifier: AGPL-3.0-only
//
// Likes and comments in a shared album, on the album itself or on one photo
// in it: read, liked and written here so the album page and the viewer
// behave alike.

import { CommentOnPhotoAlbumStore, DeletePhotoAlbumCommentStore, PhotoAlbumThreadStore, SetPhotoAlbumLikeStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { attempt, confirmAction } from "$lib/ui.svelte.js";

/** The longest comment, in characters; the server holds to it too. */
export const MAX_COMMENT = 2000;

export interface Person { id: string; name: string }
export interface Likes { count: number; liked: boolean; people: Person[] }
export interface AlbumComment {
  id: string;
  workId: string | null;
  body: string;
  at: string;
  formerMember: boolean;
  canDelete: boolean;
  mine: boolean;
  author: Person | null;
}

/** "Ana", "Ana and Ben", "Ana, Ben and 3 others". */
export function likedBy(likes: Likes, viewerId?: string | null): string {
  const names = likes.people.map((person) => (person.id === viewerId ? "you" : person.name));
  // You first, as people read their own name fastest.
  names.sort((a, b) => Number(b === "you") - Number(a === "you"));
  if (names.length <= 2) return names.join(" and ");
  const rest = names.length - 2;
  return `${names.slice(0, 2).join(", ")} and ${rest} ${rest === 1 ? "other" : "others"}`;
}

/** Ask, then delete `comment` for everyone; whether it went. */
export async function deleteComment(comment: AlbumComment): Promise<boolean> {
  const whose = comment.mine ? "Your comment" : `${comment.author?.name ?? "Their"}’s comment`;
  const ok = await confirmAction({ title: "Delete this comment?", message: `${whose} goes for everyone in the album.`, confirmLabel: "Delete", danger: true });
  if (!ok) return false;
  return (await attempt(() => request(new DeletePhotoAlbumCommentStore(), { id: comment.id }), "Comment deleted")) != null;
}

/** Likes and comments on album `albumId` as a whole, or on `workId` in it. */
export class Thread {
  likes = $state.raw<Likes | null>(null);
  comments = $state.raw<AlbumComment[] | null>(null);
  /** Why the last read failed, while nothing has been read. */
  error = $state("");
  sending = $state(false);
  readonly albumId: string;
  readonly workId: string | null;
  /** Bumped by every read and like, so an answer overtaken by another is dropped. */
  #ticket = 0;

  constructor(albumId: string, workId: string | null = null) {
    this.albumId = albumId;
    this.workId = workId;
  }

  async load(): Promise<void> {
    const ticket = ++this.#ticket;
    try {
      const data = await request(new PhotoAlbumThreadStore(), { id: this.albumId, workId: this.workId });
      if (ticket !== this.#ticket) return;
      if (!data.photoAlbum) {
        this.error = "This album isn’t shared with you any more.";
        return;
      }
      this.likes = data.photoAlbum.likes;
      this.comments = data.photoAlbum.comments;
      this.error = "";
    } catch (cause) {
      if (ticket === this.#ticket && !this.comments) this.error = cause instanceof Error ? cause.message : String(cause);
    }
  }

  /** Like it, or take the like back; shown at once and undone if it fails. */
  async toggleLike(): Promise<void> {
    const before = this.likes;
    if (!before) return;
    const liked = !before.liked;
    const ticket = ++this.#ticket;
    this.likes = { ...before, liked, count: Math.max(0, before.count + (liked ? 1 : -1)) };
    const result = await attempt(() => request(new SetPhotoAlbumLikeStore(), { id: this.albumId, workId: this.workId, liked }));
    if (ticket !== this.#ticket) return;
    this.likes = result ? result.setPhotoAlbumLike : before;
  }

  /** Post `body`; whether it went, so the composer keeps what was typed if not. */
  async send(body: string): Promise<boolean> {
    this.sending = true;
    const result = await attempt(() => request(new CommentOnPhotoAlbumStore(), { id: this.albumId, workId: this.workId, body }));
    this.sending = false;
    if (!result) return false;
    const added = result.commentOnPhotoAlbum;
    const list = this.comments ?? [];
    if (!list.some((each) => each.id === added.id)) this.comments = [...list, added];
    return true;
  }

  async remove(comment: AlbumComment): Promise<void> {
    if (await deleteComment(comment)) this.comments = (this.comments ?? []).filter((each) => each.id !== comment.id);
  }
}
