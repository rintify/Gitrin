<script lang="ts">
  import { onMount } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { fadeView } from '../ui/motion'
  import { shortOid, shortRef } from '../api'
  import { cancelJob, harnessNames, jobs as listJobs, type Job } from './api'
  import { unavailable } from '../ui/unavailable'

  let jobs = $state.raw<Job[]>([])
  onMount(() => {
    let active = true
    let revision = 0
    const refresh = async () => {
      const current = ++revision
      try {
        const result = await listJobs()
        if (active && current === revision) jobs = result
      } catch (reason) {
        if (active) error = String(reason)
      }
    }
    const subscription = listen('ai-changed', refresh)
    void subscription.then(refresh).catch(reason => { if (active) error = String(reason) })
    return () => { active = false; void subscription.then(stop => stop()).catch(() => {}) }
  })

  async function close() {
    try { await getCurrentWindow().close() }
    catch (reason) { error = String(reason) }
  }
  let error = $state('')
  const phases = { queued: '待機中', running: '生成中', confirming: '確認待ち', cancelling: '中断中', applying: '反映中' }

  async function cancel(id: number) {
    error = ''
    try { await cancelJob(id) }
    catch (reason) { error = String(reason) }
  }
</script>

<svelte:window onkeydown={event => { if (event.key === 'Escape' && !event.isComposing) void close() }} />
<main aria-label="AI 稼働状況">
  <div class="dialog-content">
    {#if jobs.length}
      <ul class="jobs">
        {#each jobs as job (job.id)}
          <li transition:fadeView>
            <div class="target">
              <strong class="truncate" data-tooltip={job.root}>{job.root.split(/[\\/]/).at(-1) || job.root}</strong>
              <small class="truncate">{shortRef(job.branch)} · {shortOid(job.oid)} · {harnessNames[job.harness]} · {job.model}</small>
            </div>
            <span>{phases[job.phase]}</span>
            <button class="quiet" {...unavailable(job.phase === 'applying' && '生成したメッセージを反映中です', job.phase === 'cancelling' && '中断しています')} onclick={() => cancel(job.id)}>中断</button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="empty">稼働中のセッションはありません</p>
    {/if}
    {#if error}<p class="tone-remove" role="alert">{error}</p>{/if}
    <div class="dialog-buttons"><button class="quiet" onclick={close}>閉じる</button></div>
  </div>
</main>

<style>
  main { height: 100%; overflow: auto; padding: 22px; }
  .jobs { display: grid; gap: 2px; margin: 0; padding: 0; overflow-y: auto; max-height: 55vh; list-style: none; }
  li { display: flex; align-items: center; gap: 12px; padding: 6px 0; }
  .target { display: grid; flex: 1; gap: 3px; min-width: 0; }
  small { color: var(--muted); }
  button { flex-shrink: 0; }
</style>
