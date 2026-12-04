<script lang="ts">
  import { slideView } from '../ui/motion'
  import type { GithubAccount } from '../api'
  import Avatar from '../ui/Avatar.svelte'
  import Icon from '../ui/Icon.svelte'
  import Modal from '../ui/Modal.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { reasons, unavailable } from '../ui/unavailable'

  let { status, checking, checkError, communication, refresh, close }: {
    status: GithubAccount | null; checking: boolean; checkError: string; communication: boolean
    refresh: () => void; close: () => void
  } = $props()
</script>

<Modal title="GitHub アカウント" icon="user" onclose={close}>
  <div class="dialog-content">
    <div class="account-content loading-region">
      <LoadingSpinner pending={checking} label="GitHub CLI のアカウントを確認中" />
      {#if !communication}<p class="muted">通信設定から外部通信をオンにできます</p>
      {:else if status?.account}
        <div class="account" transition:slideView><Avatar name={status.account.login} size={34} online={communication} profile={status.account.avatar} />
          <strong>{status.account.login}</strong>
        </div>
        <p class="muted" transition:slideView>GitHub CLI のアカウントを使用しています</p>
      {:else if status?.guidance}
        <p class="copyable" transition:slideView>{status.guidance}</p>
      {/if}
    </div>
    {#if checkError}<p class="tone-remove" role="alert" transition:slideView>{checkError}</p>{/if}
    <div class="dialog-buttons">
      <button type="button" class="quiet" {...unavailable(!communication && reasons.offline, checking && 'GitHub アカウントを確認中です')} onclick={refresh}><Icon name="fetch" />再確認</button>
      <button type="button" class="primary" onclick={close}>閉じる</button>
    </div>
  </div>
</Modal>

<style>
  .account-content { display: grid; gap: 9px; align-content: center; min-height: 74px; }
  .account { display: flex; align-items: center; gap: 10px; }
  .dialog-content p { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
