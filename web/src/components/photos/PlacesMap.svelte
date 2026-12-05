<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Minus from "phosphor-svelte/lib/Minus";
  import Plus from "phosphor-svelte/lib/Plus";
  import { onDestroy } from "svelte";
  import { authHeaders } from "$lib/tokens.js";

  /**
   * Where the viewer's photos were taken, on the map the server proxies:
   * `map` is `photoMap`, `points` is `photoMapPoints`. Everything the map
   * draws comes from this server (`noflex-map://` resolves to
   * `/photos/map/`), so the map's host never sees the viewer. MapLibre loads
   * only here, its worker from this origin as the CSP's `script-src 'self'`
   * allows. `onopen(workId, nearby)` opens a photo.
   */
  let { map, points, onopen } = $props();
  let container = $state();
  let failed = $state("");
  let instance = null;

  const SCHEME = "noflex-map://";
  async function load(url, type, signal) {
    const response = await fetch(url, { headers: authHeaders(), signal });
    if (!response.ok) throw new Error(`the map answered ${response.status}`);
    return type === "json" ? response.json() : response.arrayBuffer();
  }

  $effect(() => {
    if (!container || instance) return;
    let cancelled = false;
    (async () => {
      const [maplibre, { default: workerUrl }] = await Promise.all([
        import("maplibre-gl"),
        import("maplibre-gl/dist/maplibre-gl-worker.mjs?url"),
        import("maplibre-gl/dist/maplibre-gl.css"),
      ]);
      if (cancelled) return;
      maplibre.setWorkerUrl(workerUrl);
      maplibre.addProtocol("noflex-map", async (params, abort) => ({
        data: await load(`/photos/map/${params.url.slice(SCHEME.length)}`, params.type, abort.signal),
      }));
      const style = await load(map.styleUrl, "json");
      if (cancelled) return;
      const features = points.map((point) => ({
        type: "Feature",
        geometry: { type: "Point", coordinates: [point.longitude, point.latitude] },
        properties: { workId: point.workId },
      }));
      instance = new maplibre.Map({
        container,
        style,
        // Not compact: its toggle's icon is a `data:` image, which the CSP
        // refuses, as it does MapLibre's own zoom buttons'.
        attributionControl: { compact: false },
        center: features[0]?.geometry.coordinates ?? [0, 20],
        zoom: features.length ? 3 : 1,
      });
      instance.on("load", () => {
        instance.addSource("photos", { type: "geojson", data: { type: "FeatureCollection", features }, cluster: true, clusterRadius: 44 });
        const accent = getComputedStyle(container).getPropertyValue("--accent").trim() || "#d4ff5a";
        instance.addLayer({ id: "clusters", type: "circle", source: "photos", filter: ["has", "point_count"], paint: { "circle-color": accent, "circle-radius": ["step", ["get", "point_count"], 16, 10, 22, 100, 28], "circle-stroke-width": 3, "circle-stroke-color": "#0b0c10" } });
        instance.addLayer({ id: "count", type: "symbol", source: "photos", filter: ["has", "point_count"], layout: { "text-field": ["get", "point_count_abbreviated"], "text-font": ["Noto Sans Bold"], "text-size": 13 }, paint: { "text-color": "#0b0c10" } });
        instance.addLayer({ id: "photo", type: "circle", source: "photos", filter: ["!", ["has", "point_count"]], paint: { "circle-color": accent, "circle-radius": 8, "circle-stroke-width": 3, "circle-stroke-color": "#0b0c10" } });
        if (features.length > 1) {
          const bounds = new maplibre.LngLatBounds();
          for (const feature of features) bounds.extend(feature.geometry.coordinates);
          instance.fitBounds(bounds, { padding: 60, maxZoom: 12, duration: 0 });
        }
      });
      instance.on("click", "clusters", async (event) => {
        const cluster = event.features[0];
        const zoom = await instance.getSource("photos").getClusterExpansionZoom(cluster.properties.cluster_id);
        instance.easeTo({ center: cluster.geometry.coordinates, zoom });
      });
      instance.on("click", "photo", (event) => {
        const ids = event.features.map((feature) => feature.properties.workId);
        onopen(ids[0], ids);
      });
      for (const layer of ["clusters", "photo"]) {
        instance.on("mouseenter", layer, () => { instance.getCanvas().style.cursor = "pointer"; });
        instance.on("mouseleave", layer, () => { instance.getCanvas().style.cursor = ""; });
      }
    })().catch((error) => { failed = error.message; });
    return () => { cancelled = true; };
  });
  onDestroy(() => { instance?.remove(); instance = null; });
</script>

<div class="frame">
  <div class="map" bind:this={container}></div>
  {#if failed}<p class="failed">The map couldn’t load: {failed}</p>{/if}
  <div class="zoom">
    <button class="icon-btn sm" type="button" aria-label="Zoom in" onclick={() => instance?.zoomIn()}><Plus size={16} /></button>
    <button class="icon-btn sm" type="button" aria-label="Zoom out" onclick={() => instance?.zoomOut()}><Minus size={16} /></button>
  </div>
</div>

<style>
  .frame { position: relative; height: min(56vh, 520px); border-radius: var(--r-lg); overflow: hidden; background: var(--surface); border: 1px solid var(--line); margin-bottom: 26px; }
  .map { position: absolute; inset: 0; }
  .zoom { position: absolute; top: 10px; right: 10px; z-index: 2; display: grid; gap: 6px; }
  /* Opaque: the map under them is light, and the theme's surfaces are see-through. */
  .zoom .icon-btn { background: var(--bg-raised); color: var(--text); border: 1px solid var(--line); box-shadow: 0 6px 18px -8px rgb(0 0 0 / 0.6); }
  .zoom .icon-btn:hover { background: linear-gradient(var(--surface-3), var(--surface-3)), var(--bg-raised); }
  /* MapLibre colours the attribution's links for its light box, not the words between them. */
  .map :global(.maplibregl-ctrl-attrib) { color: rgb(0 0 0 / 0.75); }
  .failed { position: absolute; inset: 0; display: grid; place-items: center; color: var(--text-3); padding: 20px; text-align: center; }
  @media (max-width: 640px) { .frame { height: 52vh; } }
</style>
