<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  import type { SheetChoice } from "$components/Sheet.svelte";

  export type MenuChoice = SheetChoice;
</script>

<script lang="ts">
  import type { ElementNode, FocusNode } from "svelte-tv-native";
  import Sheet from "$components/Sheet.svelte";

  let { title, choices, ...props }: {
    title: string;
    subtitle?: string;
    choices: MenuChoice[];
    value: string;
    onPick: (value: string) => void;
    onDismiss: () => void;
    onKeyPress: FocusNode["onKeyPress"];
    fallbackFocus: () => ElementNode | undefined;
  } = $props();
</script>

<!-- Keep the opener and the player's viewport while replacing only the menu page. -->
<Sheet {...props} {title} portalled={false} page={title} choices={choices.map((item) => ({ ...item, id: `${title}-${item.value}` }))} />
