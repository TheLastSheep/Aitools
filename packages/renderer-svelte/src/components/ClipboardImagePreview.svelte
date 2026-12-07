<script lang="ts">
  import { paintClipboardImagePreview } from "../lib/launcherImagePreview";

  let { image }: { image: File } = $props();
  let canvas: HTMLCanvasElement | undefined = $state();
  let ready = $state(false);

  $effect(() => {
    const surface = canvas;
    const selectedImage = image;
    ready = false;
    if (!surface) return;

    let active = true;
    const isCurrent = () => active && image === selectedImage;
    void paintClipboardImagePreview(selectedImage, surface, isCurrent).then((painted) => {
      if (isCurrent()) ready = painted;
    });
    return () => { active = false; };
  });
</script>

<span class="image-preview" aria-hidden="true">
  <canvas bind:this={canvas} width="56" height="44" hidden={!ready}></canvas>
  {#if !ready}
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none">
      <rect x="3" y="4" width="18" height="16" rx="2" stroke="currentColor" stroke-width="2" />
      <circle cx="8.5" cy="9.5" r="1.5" fill="currentColor" />
      <path
        d="m21 15-5-5-11 10"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  {/if}
</span>

<style>
  .image-preview {
    display: inline-grid;
    place-items: center;
    width: 28px;
    height: 22px;
    flex: 0 0 auto;
    color: var(--accent-text);
  }

  canvas {
    width: 100%;
    height: 100%;
    border-radius: 3px;
  }
</style>
