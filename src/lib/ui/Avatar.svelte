<script lang="ts">
  import Icon from './Icon.svelte'
  let { name, url = null, size = 24 }: { name: string; url?: string | null; size?: number } = $props()
  let loaded = $state<string>()
  const displayName = $derived(name.split('<', 1)[0].trim())
  const initial = $derived(Array.from(displayName)[0]?.toLocaleUpperCase())
</script>

<span class="avatar" title={displayName || name} aria-hidden="true" style:--avatar-size={size + 'px'}>
  <span class="fallback">{#if initial}{initial}{:else}<Icon name="user" size={Math.round(size * .63)} />{/if}</span>
  {#if url}
    {#key url}
      {@const source = url}
      <img src={source} alt="" draggable="false" referrerpolicy="no-referrer"
        class:loaded={loaded === source} onload={() => { if (source === url) loaded = source }}
        onerror={() => { if (loaded === source) loaded = undefined }} />
    {/key}
  {/if}
</span>

<style>
  .avatar { display: grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); place-items: center; flex: 0 0 var(--avatar-size); width: var(--avatar-size); height: var(--avatar-size); border-radius: 50%; overflow: hidden; background: #343434; color: var(--text); font-size: calc(var(--avatar-size) * .56); line-height: 1; font-weight: 700; }
  .fallback, img { grid-area: 1 / 1; }
  img { display: block; width: 100%; height: 100%; object-fit: cover; opacity: 0; transition: opacity var(--view-duration) ease-out; }
  img.loaded { opacity: 1; }
</style>
