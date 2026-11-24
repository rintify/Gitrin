<script lang="ts">
  import { harnessNames, answerPrompt, type Decision, type Job } from './api'
  import { shortOid } from '../api'
  import Modal from '../ui/Modal.svelte'

  let { job }: { job: Job & { prompt: NonNullable<Job['prompt']> } } = $props()
  let submitting = $state(false)
  let error = $state('')
  const first = $derived(job.prompt.kind === 'repository')

  async function answer(decision: Decision) {
    if (submitting) return
    submitting = true
    error = ''
    try {
      await answerPrompt(job.id, job.prompt.kind, decision)
    } catch (reason) {
      error = String(reason)
      submitting = false
    }
  }
</script>

<Modal title={first ? 'このリポジトリの AI 自動生成を許可しますか？' : '機密情報の可能性がある内容を検知しました'}
  icon="alert" onclose={() => answer('skip')}>
  <div class="dialog-content">
    <p class="target">{job.root} · {shortOid(job.oid)}</p>
    {#if first}
      <p>コミットの差分、ファイル名、直近のコミットメッセージを {harnessNames[job.harness]} に送信します</p>
      <p class="muted">許可・拒否はこのリポジトリに保存され、AI サービスを切り替えても適用されます</p>
    {:else}
      <ul>{#each job.prompt.findings as finding}<li>{finding}</li>{/each}</ul>
      <p>{harnessNames[job.harness]} にこのコミットの内容を送信しますか？</p>
    {/if}
    {#if error}<p role="alert" class="tone-remove">{error}</p>{/if}
    <div class="dialog-buttons">
      <button type="button" class="quiet" disabled={submitting} onclick={() => answer('skip')}>{first ? '今回は見送る' : '送信しない'}</button>
      {#if first}<button type="button" class="quiet" disabled={submitting} onclick={() => answer('deny')}>このリポジトリを拒否</button>{/if}
      <button type="button" class={first ? 'primary' : 'primary tone-change'} disabled={submitting} onclick={() => answer('allow')}>{first ? '許可' : '今回だけ送信'}</button>
    </div>
  </div>
</Modal>

<style>
  p, ul { margin: 0; }
  .target { overflow-wrap: anywhere; color: var(--muted); }
</style>
