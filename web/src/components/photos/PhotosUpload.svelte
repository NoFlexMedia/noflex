<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  import { uploads } from "$lib/photos/upload.svelte.js";
  import { toast } from "$lib/ui.svelte.js";

  let filePicker = $state(null);

  /** Queue `files` for the viewer's library, saying what was left out. */
  export function queuePhotos(files) {
    const list = [...files];
    const ignored = uploads.add(list);
    if (ignored && ignored === list.length) toast("None of those are photos or videos NoFlex reads.", "error");
    else if (ignored) toast(`Left out ${ignored} ${ignored === 1 ? "file that isn’t a photo or video" : "files that aren’t photos or videos"}.`);
  }

  /** Opens the file picker, for a page's own Upload button (an empty timeline's). */
  export const pickPhotos = () => filePicker?.click();
</script>

<script>
  import CloudArrowUp from "phosphor-svelte/lib/CloudArrowUp";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import FolderSimplePlus from "phosphor-svelte/lib/FolderSimplePlus";
  import UploadSimple from "phosphor-svelte/lib/UploadSimple";
  import { ACCEPT } from "$lib/photos/upload.svelte.js";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import TakeoutImport from "./TakeoutImport.svelte";

  /**
   * Upload, in the top bar on every Photos page as Google Photos has it:
   * photos and videos, a whole folder, or a Google Takeout. What lands goes
   * to the viewer's library, wherever they are; the tray in Photos' layout
   * follows it.
   */

  let folderPicker = $state();
  let takeoutOpen = $state(false);

  function picked(event) {
    queuePhotos(event.currentTarget.files ?? []);
    event.currentTarget.value = "";
  }
</script>

<input class="picker" type="file" multiple accept={ACCEPT} bind:this={filePicker} onchange={picked} tabindex="-1" aria-hidden="true" />
<input class="picker" type="file" multiple webkitdirectory bind:this={folderPicker} onchange={picked} tabindex="-1" aria-hidden="true" />

<Menu width={240}>
  {#snippet trigger(props)}
    <button {...props} class="btn upload" type="button" aria-label="Upload photos"><UploadSimple size={18} /><span>Upload</span></button>
  {/snippet}
  <MenuItem icon={CloudArrowUp} onSelect={() => filePicker.click()}>Photos and videos…</MenuItem>
  <MenuItem icon={FolderSimplePlus} onSelect={() => folderPicker.click()}>A whole folder…</MenuItem>
  <MenuItem icon={FileZip} onSelect={() => (takeoutOpen = true)}>From Google Takeout…</MenuItem>
</Menu>

<TakeoutImport bind:open={takeoutOpen} />

<style>
  .picker { display: none; }
  .upload { height: 40px; padding: 0 16px 0 13px; border-radius: 999px; background: rgb(255 255 255 / 0.07); border: 1px solid var(--line); backdrop-filter: blur(16px); }
  .upload:hover { border-color: var(--line-strong); }
  @media (max-width: 759px) {
    .upload { width: 40px; padding: 0; justify-content: center; }
    .upload span { display: none; }
  }
</style>
