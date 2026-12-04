<script lang="ts">
  import Icon from './Icon.svelte'
  import { githubAuthorAvatar, githubProfileAvatar } from '../github/githubAvatar'
  let { name, size = 24, online, profile }: {
    name: string; size?: number; online: boolean; profile?: string | null
  } = $props()
  let loaded = $state<string>()
  const source = $derived(online ? githubProfileAvatar(profile) ?? githubAuthorAvatar(name) : undefined)
  const displayName = $derived(name.split('<', 1)[0].trim())
  const initial = $derived(Array.from(displayName)[0]?.toLocaleUpperCase())
</script>

<span class="avatar" data-tooltip={displayName || name} aria-hidden="true" style:--avatar-size={size + 'px'}>
  <span class="fallback">{#if initial}{initial}{:else}<Icon name="user" size={Math.round(size * .63)} />{/if}</span>
  {#if source}
    {#key source}
      {@const url = source}
      <img src={url} alt="" loading="lazy" decoding="async" draggable="false" referrerpolicy="no-referrer"
        class:loaded={loaded === url} onload={() => { if (source === url) loaded = url }}
        onerror={() => { if (loaded === url) loaded = undefined }} />
    {/key}
  {/if}
</span>

<style>
  .avatar { display: grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); place-items: center; flex: 0 0 var(--avatar-size); width: var(--avatar-size); height: var(--avatar-size); border-radius: 50%; overflow: hidden; background: #343434; color: var(--text); font-size: calc(var(--avatar-size) * .56); line-height: 1; font-weight: 700; }
  .fallback, img { grid-area: 1 / 1; }
  img { display: block; width: 100%; height: 100%; object-fit: cover; opacity: 0; transition: opacity var(--view-duration) ease-out; }
  img.loaded { opacity: 1; }
</style>
