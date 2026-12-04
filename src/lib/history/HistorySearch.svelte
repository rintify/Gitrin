<script lang="ts">
  import { slideView } from '../ui/motion'
  import { onDestroy, untrack } from 'svelte'
  import * as api from '../api'
  import type { Search } from '../api'
  import Icon from '../ui/Icon.svelte'
  import { textInputAttributes } from '../ui/textInputAttributes'
  import { unavailable } from '../ui/unavailable'

  let { initial }: { initial: Search } = $props()
  let kind = $state(untrack(() => initial.kind))
  let query = $state(untrack(() => initial.query))
  let sent = untrack(() => initial)
  let error = $state('')
  let timer: ReturnType<typeof setTimeout>
  let composing = false

  function submit() {
    clearTimeout(timer)
    if (composing) return
    const search: Search = { kind, query: kind === 'path' ? query : query.trim() }
    if (search.kind === sent.kind && search.query === sent.query) return
    const previous = sent
    sent = search
    error = ''
    void api.updateHistorySearch(search).catch(failure => {
      if (sent !== search) return
      sent = previous
      error = String(failure)
    })
  }

  function schedule() {
    clearTimeout(timer)
    if (!composing) timer = setTimeout(submit, 240)
  }

  function keydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && !event.isComposing && !composing) {
      event.preventDefault()
      void api.closeHistorySearch().catch(failure => { error = String(failure) })
    }
  }

  onDestroy(() => clearTimeout(timer))
</script>

<svelte:window onkeydown={keydown} />

<form class="search-window" onsubmit={event => { event.preventDefault(); submit() }}>
  <label for="history-query">検索語</label>
  <div class="search-input">
    <!-- svelte-ignore a11y_autofocus -->
    <input {...textInputAttributes} id="history-query" class="grow" autofocus bind:value={query}
      oninput={schedule} oncompositionstart={() => { composing = true; clearTimeout(timer) }}
      oncompositionend={() => { composing = false; schedule() }} />
    <button type="button" class="icon quiet" aria-label="検索を解除" data-tooltip="検索を解除"
      {...unavailable(!query && '検索語が入力されていません')} onclick={() => { query = ''; submit() }}><Icon name="close" size={15} /></button>
    <button class="primary">検索</button>
  </div>
  <div class="search-scope">
    <span id="history-search-scope">検索対象</span>
    <div class="segmented" role="group" aria-labelledby="history-search-scope">
      <button type="button" aria-pressed={kind === 'text'} onclick={() => { kind = 'text'; submit() }}>メッセージ・作者・SHA</button>
      <button type="button" aria-pressed={kind === 'path'} onclick={() => { kind = 'path'; submit() }}>変更パス</button>
    </div>
  </div>
  {#if error}<p class="tone-remove" role="alert" transition:slideView>{error}</p>{/if}
</form>

<style>
  .search-window { height: 100%; overflow: auto; display: grid; align-content: start; gap: 7px; padding: 13px 15px; }
  .search-window label { font-weight: 650; }
  .search-input, .search-scope { display: flex; align-items: center; gap: 6px; }
  .search-scope { margin-top: 5px; justify-content: space-between; gap: 10px; }
  .search-scope > span { white-space: nowrap; color: var(--muted); font-size: 12px; }
  .search-window p { margin: 0; font-size: 11px; overflow-wrap: anywhere; }
</style>
