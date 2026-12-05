<script lang="ts">
  import { onDestroy } from 'svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { byteSize, duration, type MediaPreview } from './media'

  // Mount a new instance for another file: a new version of the same file keeps the
  // previous pictures until the new ones are ready.
  let { preview }: { preview: MediaPreview } = $props()

  type Side = { state: 'loading' } | { state: 'missing' } | { state: 'error'; message: string }
    | { state: 'ready'; url: string; size: number }
  const sideNames = ['変更前', '変更後'] as const
  let sides = $state.raw<Side[]>([{ state: 'loading' }, { state: 'loading' }])
  let details = $state<string[]>(['', ''])
  let failed = $state<boolean[]>([false, false])
  let shown = $state<boolean[]>([false, false])
  let players: HTMLAudioElement[] = $state([])
  let urls: string[] = []
  const loading = $derived(sides.some(side => side.state === 'loading'))

  function release() {
    for (const url of urls) URL.revokeObjectURL(url)
    urls = []
  }
  onDestroy(release)

  async function read(after: boolean, preview: MediaPreview): Promise<Side> {
    try {
      const bytes = await preview.load(after)
      if (!bytes) return { state: 'missing' }
      return { state: 'ready', url: URL.createObjectURL(new Blob([bytes as BlobPart], { type: preview.type.mime })), size: bytes.length }
    } catch (error) {
      return { state: 'error', message: String(error) }
    }
  }

  $effect(() => {
    const current = preview
    void current.version
    let active = true
    void Promise.all([read(false, current), read(true, current)]).then(next => {
      const created = next.flatMap(side => side.state === 'ready' ? [side.url] : [])
      if (!active) {
        for (const url of created) URL.revokeObjectURL(url)
        return
      }
      release()
      urls = created
      sides = next
      details = ['', '']
      failed = [false, false]
    })
    return () => { active = false }
  })

  function describe(index: number, text: string) {
    details[index] = text
    shown[index] = true
  }

  function playOnly(index: number) {
    for (const [other, player] of players.entries()) if (other !== index) player?.pause()
  }

  function missingLabel(index: number) {
    return index ? '変更後はファイルがありません' : '変更前はファイルがありません'
  }
</script>

<div class="media-diff {preview.type.kind}" aria-busy={loading}>
  {#each sides as side, index (index)}
    <figure class="media-side" class:before={index === 0} class:after={index === 1}>
      <figcaption>
        <span class="media-label">{sideNames[index]}</span>
        {#if side.state === 'ready'}
          <span class="media-meta copyable">{[details[index], byteSize(side.size)].filter(Boolean).join(' · ')}</span>
        {/if}
      </figcaption>
      <div class="media-stage">
        {#if side.state === 'ready' && failed[index]}
          <p class="media-note">このファイル形式は表示できません</p>
        {:else if side.state === 'ready' && preview.type.kind === 'image'}
          <img src={side.url} alt={sideNames[index]} class:shown={shown[index]} draggable="false"
            onload={event => {
              const image = event.currentTarget as HTMLImageElement
              describe(index, image.naturalWidth + ' × ' + image.naturalHeight)
            }}
            onerror={() => { failed[index] = true }} />
        {:else if side.state === 'ready'}
          <audio controls preload="metadata" src={side.url} class:shown={shown[index]} bind:this={players[index]}
            onloadedmetadata={event => describe(index, duration(event.currentTarget.duration))}
            onplay={() => playOnly(index)} onerror={() => { failed[index] = true }}></audio>
        {:else if side.state === 'missing'}
          <p class="media-note">{missingLabel(index)}</p>
        {:else if side.state === 'error'}
          <p class="media-note" role="alert">{side.message}</p>
        {/if}
      </div>
    </figure>
  {/each}
  <LoadingSpinner pending={loading} label="ファイルを読み込み中" />
</div>

<style>
  .media-diff { position: relative; flex: 1; min-height: 0; overflow: auto; background: var(--bg); }
  .media-diff.image {
    display: grid; gap: 1px; background: var(--line);
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); grid-auto-rows: minmax(160px, 1fr);
  }
  .media-diff.audio { display: flex; flex-direction: column; }
  .audio .media-side { flex: none; border-bottom: 1px solid var(--line); }
  .media-side { margin: 0; min-width: 0; min-height: 0; display: flex; flex-direction: column; background: var(--bg); }
  figcaption {
    flex: none; display: flex; align-items: baseline; gap: 10px; min-height: 30px; padding: 7px 12px;
    border-top: 2px solid var(--side-color); background: var(--surface); font-size: 12px;
  }
  .before { --side-color: var(--color-remove); }
  .after { --side-color: var(--color-add); }
  .media-label { color: var(--side-color); font-weight: 650; }
  .media-meta { color: var(--muted); font: 11px var(--mono); }
  .media-stage { position: relative; flex: 1; min-height: 0; display: grid; place-items: center; padding: 12px; }
  .image .media-stage {
    background-color: #1a1a1a;
    background-image: conic-gradient(#262626 25%, transparent 0 50%, #262626 0 75%, transparent 0);
    background-size: 16px 16px;
  }
  .audio .media-stage { padding: 14px 12px 18px; }
  img {
    position: absolute; inset: 12px; width: calc(100% - 24px); height: calc(100% - 24px);
    object-fit: scale-down; image-rendering: auto;
  }
  img, audio { opacity: 0; transition: opacity var(--view-duration) ease-out; }
  img.shown, audio.shown { opacity: 1; }
  audio { width: min(100%, 560px); }
  .media-note { margin: 0; color: var(--muted); text-align: center; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
