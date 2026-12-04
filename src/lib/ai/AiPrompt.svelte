<script lang="ts">
  import { harnessNames, answerPrompt, type Decision, type Job } from './api'
  import { shortOid } from '../api'
  import Modal from '../ui/Modal.svelte'
  import { unavailable } from '../ui/unavailable'

  let { job }: { job: Job & { prompt: NonNullable<Job['prompt']> } } = $props()
  let submitting = $state(false)
  let error = $state('')
  const first = $derived(job.prompt.kind === 'repository')
  const action = $derived(job.manual ? '再生成' : '自動生成')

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

<Modal title={first ? `このリポジトリの AI ${action}を許可しますか？` : '機密情報の可能性がある内容を検知しました'}
  wide={!first} icon="alert" onclose={() => answer('skip')}>
  <div class="dialog-content">
    <p class="target">{job.root} · {shortOid(job.oid)}</p>
    {#if first}
      <p>コミットの差分、ファイル名、直近のコミットメッセージを {harnessNames[job.harness]} に送信します</p>
      <p class="muted">許可・拒否はこのリポジトリに保存され、AI サービスを切り替えても適用されます</p>
    {:else}
      <ul>
        {#each job.prompt.findings as finding}
          <li>
            <strong>{finding.kind}</strong>
            <span class="location">{finding.location}</span>
            <pre class="copyable"><code>{#each finding.parts as part}{#if part.matched}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</code></pre>
          </li>
        {/each}
      </ul>
      <p>{harnessNames[job.harness]} にこのコミットの内容を送信しますか？</p>
    {/if}
    {#if error}<p role="alert" class="tone-remove">{error}</p>{/if}
    <div class="dialog-buttons">
      <button type="button" class="quiet" {...unavailable(submitting && '回答を送信中です')} onclick={() => answer('skip')}>{first ? '今回は見送る' : '送信しない'}</button>
      {#if first}<button type="button" class="quiet" {...unavailable(submitting && '回答を送信中です')} onclick={() => answer('deny')}>このリポジトリを拒否</button>{/if}
      <button type="button" class={first ? 'primary' : 'primary tone-change'} {...unavailable(submitting && '回答を送信中です')} onclick={() => answer('allow')}>{first ? '許可' : '今回だけ送信'}</button>
    </div>
  </div>
</Modal>

<style>
  p, ul { margin: 0; }
  ul { max-height: 40vh; overflow: auto; list-style: none; padding: 0; }
  li { display: grid; gap: 3px; padding: 6px 0; overflow-wrap: anywhere; }
  pre { margin: 2px 0; min-width: 0; padding: 8px; white-space: pre-wrap; overflow-wrap: anywhere; background: var(--bg); font: 12px/1.6 var(--mono); }
  mark { background: #ffd987; color: #251b07; }
  .location { font: 12px var(--mono); }
  .target { overflow-wrap: anywhere; color: var(--muted); }
</style>
