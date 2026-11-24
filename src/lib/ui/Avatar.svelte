<script lang="ts">
  import Icon from './Icon.svelte'
  let { name, size = 24 }: { name: string; size?: number } = $props()
  const displayName = $derived(name.split('<', 1)[0].trim())
  const initial = $derived(Array.from(displayName)[0]?.toLocaleUpperCase())
</script>

<span class="avatar" title={displayName || name} aria-hidden="true" style:--avatar-size={size + 'px'}>
  <span class="fallback">{#if initial}{initial}{:else}<Icon name="user" size={Math.round(size * .63)} />{/if}</span>
</span>

<style>
  .avatar { display: grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); place-items: center; flex: 0 0 var(--avatar-size); width: var(--avatar-size); height: var(--avatar-size); border-radius: 50%; overflow: hidden; background: #343434; color: var(--text); font-size: calc(var(--avatar-size) * .56); line-height: 1; font-weight: 700; }
</style>
