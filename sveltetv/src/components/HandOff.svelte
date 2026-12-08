<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import qrcode from "qrcode-generator";
  import { Text, View } from "svelte-tv-native";
  import { color, radius, type, weight } from "../theme.js";

  /** @type {{url: string, title?: string, detail?: string}} */
  let { url, title = "Continue on another device", detail } = $props();
  const WIDTH = 1440;
  const QR = 360;
  const TEXT = WIDTH - QR - 120;
  const local = $derived(/^[a-z]+:\/\/(localhost|127(?:\.\d+){3}|0\.0\.0\.0|\[::1?\])(?=[:/?#]|$)/i.test(url));
  const code = $derived(!local && url ? makeCode(url) : null);

  /** @param {string} text */
  function makeCode(text) {
    try {
      const qr = qrcode(0, "M");
      qr.addData(text);
      qr.make();
      const count = qr.getModuleCount();
      const module = Math.floor(QR / (count + 8));
      const inset = Math.floor((QR - module * count) / 2);
      const runs = [];
      // Coalesce dark modules in each row to keep the WebGL node count down.
      for (let row = 0; row < count; row++) {
        for (let col = 0; col < count; col++) {
          if (!qr.isDark(row, col)) continue;
          const start = col;
          while (col + 1 < count && qr.isDark(row, col + 1)) col++;
          runs.push({ x: inset + start * module, y: inset + row * module, width: (col - start + 1) * module });
        }
      }
      return { module, runs };
    } catch {
      return null;
    }
  }
</script>

<View width={WIDTH} height={488} skipFocus>
  <Text width={TEXT} contain="width" maxLines={2} lineHeight={68} fontSize={type.heading} fontWeight={weight.bold} color={color.text}>{title}</Text>
  {#if detail}
    <Text y={152} width={TEXT} contain="width" maxLines={3} lineHeight={42} fontSize={type.body} color={color.text2}>{detail}</Text>
  {/if}
  <Text y={292} fontSize={type.caption} color={color.text2}>
    {local ? "On the server itself, open" : code ? "Scan the code, or open" : "On your phone or computer, open"}
  </Text>
  <View y={336} width={TEXT} height={84} borderRadius={radius.m} color={color.accentSoft}>
    <Text x={28} width={TEXT - 56} height={84} lineHeight={84} contain="both" maxLines={1}
      fontSize={type.title} fontWeight={weight.semibold} color={color.accent}>{url}</Text>
  </View>
  {#if local}
    <Text y={432} width={TEXT} contain="width" maxLines={2} lineHeight={28} fontSize={type.caption} color={color.text2}>
      That address only works on the server itself. From another device, use the server’s address on your network.
    </Text>
  {/if}
  {#if code}
    <View x={WIDTH - QR} y={24} width={QR} height={QR} color={0xffffffff} borderRadius={radius.m}>
      {#each code.runs as run}
        <View x={run.x} y={run.y} width={run.width} height={code.module} color={color.black} />
      {/each}
    </View>
    <Text x={WIDTH - QR} y={404} width={QR} contain="width" textAlign="center" fontSize={22} color={color.text2}>Scan with your phone’s camera</Text>
  {/if}
</View>
