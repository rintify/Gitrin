<script lang="ts">
  import { untrack } from 'svelte'
  import { shortRef, type Branch, type EditBranchAction } from '../api'
  import EnterShortcut from '../ui/EnterShortcut.svelte'
  import Modal from '../ui/Modal.svelte'
  import SelectMenu from '../ui/SelectMenu.svelte'
  import { slideView } from '../ui/motion'
  import { executeShortcut } from '../ui/shortcuts'
  import { textInputAttributes } from '../ui/textInputAttributes'
  import { reasonOf, reasons, unavailable } from '../ui/unavailable'

  let { branch, branches, busy, onedit, onclose }: {
    branch: Branch
    branches: Branch[]
    busy: boolean
    onedit: (action: EditBranchAction, onError: (message: string) => void) => Promise<boolean>
    onclose: () => void
  } = $props()

  const initial = untrack(() => branch)
  const nameId = $props.id()
  let name = $state(initial.name)
  let upstream = $state(initial.upstream ?? '')
  let saving = $state(false)
  let error = $state('')
  const sourceExists = $derived(branches.some(item => item.reference === initial.reference))
  const options = $derived.by(() => {
    const choices = branches.filter(item => item.reference !== initial.reference)
      .map(item => ({ value: item.reference, label: item.remote ? item.name : item.name + '（ローカル）' }))
    if (initial.upstream && !choices.some(item => item.value === initial.upstream)) {
      choices.unshift({ value: initial.upstream, label: shortRef(initial.upstream) + '（候補にありません）' })
    }
    return [{ value: '', label: '追跡なし' }, ...choices]
  })
  const newName = $derived(name.trim())
  const trackingChanged = $derived(upstream !== (initial.upstream ?? ''))
  const workingReason = $derived(reasonOf(saving && reasons.saving, busy && reasons.busy))
  const saveBlocked = $derived(reasonOf(workingReason, !sourceExists && 'ブランチが見つかりません', !newName && reasons.required('ブランチ名'),
    newName === initial.name && !trackingChanged && '変更がありません'))
  const canSave = $derived(!saveBlocked)

  function close() {
    if (!saving) onclose()
  }

  async function save() {
    if (!canSave) return
    saving = true
    error = ''
    try {
      const saved = await onedit({
        kind: 'edit_branch',
        branch: initial.reference,
        name: newName,
        tracking: trackingChanged ? { expected: initial.upstream, upstream: upstream || null } : undefined,
      }, message => error = message)
      if (saved) onclose()
      else if (!error) error = 'ブランチの設定を保存できませんでした'
    } finally {
      saving = false
    }
  }
</script>

<Modal title="ブランチを編集" icon="edit" onclose={close} onexecute={save}>
  <div class="dialog-content">
    <label for={nameId}>ブランチ名</label>
    <!-- svelte-ignore a11y_autofocus -->
    <input {...textInputAttributes} id={nameId} type="text" bind:value={name} {...unavailable(workingReason)} autofocus />
    <span class="field-label">追跡先</span>
    <SelectMenu label="追跡先" bind:value={upstream} {options} search="追跡先を検索" disabled={workingReason} />
    {#if error || !sourceExists && !saving}
      <p class="dialog-message tone-remove copyable" role="alert" transition:slideView>{error || 'ブランチが見つかりません'}</p>
    {/if}
    <div class="dialog-buttons">
      <button type="button" class="quiet" {...unavailable(saving && reasons.saving)} onclick={close}>キャンセル</button>
      <button type="button" class="primary tone-change shortcut-button" aria-keyshortcuts={executeShortcut.aria} {...unavailable(saveBlocked)} onclick={save}>
        <span class="shortcut-button-label">保存</span><EnterShortcut />
      </button>
    </div>
  </div>
</Modal>

<style>
  .field-label { font-size: 11px; font-weight: 600; color: #cdcdcd; }
  .dialog-content { grid-template-columns: minmax(0, 1fr); }
</style>
