<script lang="ts">
  import { basename, cancel, shortOid, type OperationPlan } from '../api'
  import { askConfirm, askText } from '../ui/dialog'
  import Icon from '../ui/Icon.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import Modal from '../ui/Modal.svelte'
  import { textInputAttributes } from '../ui/textInputAttributes'
  import type { MenuItem } from '../ui/MenuPanel.svelte'
  import { reasonOf, reasons, unavailable } from '../ui/unavailable'
  import {
    displaySubmoduleUrl, family, previewSubmodule, submoduleStates, submoduleUpdates, withinCheckout,
    type Family, type Submodule, type SubmoduleAction, type SubmoduleResult, type SubmoduleUpdate,
  } from './api'
  import SubmoduleRail from './SubmoduleRail.svelte'

  let { root, revision, busy, communication, switchTo, run, savedPlan, report }: {
    root: string; revision: number; busy: boolean; communication: boolean
    switchTo: (root: string, oid?: string) => Promise<boolean>
    run: (owner: string, action: SubmoduleAction, label: string) => Promise<SubmoduleResult>
    savedPlan: (plan: OperationPlan) => OperationPlan
    report: (error: unknown) => void
  } = $props()

  let tree = $state.raw<Family | null>(null)
  let detail = $state.raw<Submodule>()
  const selected = $derived(tree?.entries.find(entry => entry.root === detail?.root) ?? detail)
  let addOwner = $state('')
  let addPath = $state('')
  let addUrl = $state('')
  let existing = $state(false)
  let updateRoot = $state('')
  let updateBefore = $state('')
  let updateRows = $state.raw<{ update: SubmoduleUpdate; state: 'pending' | 'done' | 'failed'; error?: string }[]>([])
  let updatesOpen = $state(false)
  let preparing = $state(false)
  let running = $state(false)
  let cancelled = false
  let moveRequest = 0

  $effect(() => {
    revision
    const expected = root
    if (!expected) { tree = null; return }
    let active = true
    void family(expected).then(result => { if (active && result?.current === root) tree = result })
      .catch(error => { if (active) report(error) })
    return () => { active = false }
  })

  const visibleTree = $derived.by(() => {
    if (!tree || !root) return null
    if (tree.current === root) return tree
    if (root !== tree.root && !tree.entries.some(entry => entry.root === root)) return null
    return { ...tree, current: root, entries: tree.entries.filter(entry =>
      withinCheckout(root, entry.owner)) }
  })

  export function add(owner: string) {
    if (busy) return
    addOwner = owner
    addPath = ''
    addUrl = ''
    existing = false
  }

  export function inspect(path: string) {
    const entry = tree?.entries.find(entry => entry.owner === root && entry.path === path)
    if (entry) detail = entry
    else void family(root).then(result => {
      if (result?.current === root) detail = result.entries.find(entry => entry.owner === root && entry.path === path)
    }).catch(report)
  }

  export async function parentMoved(expected: string, before: string) {
    if (root !== expected) return
    const request = ++moveRequest
    try {
      const updates = await submoduleUpdates(expected, before)
      if (root !== expected || request !== moveRequest) return
      updateRoot = expected
      updateBefore = before
      updateRows = updates.map(update => ({ update, state: 'pending' }))
      updatesOpen = false
    } catch (error) { if (root === expected && request === moveRequest) report(error) }
  }

  async function refreshRemaining() {
    if (!updateBefore || root !== updateRoot) return
    const refined = await submoduleUpdates(updateRoot, updateBefore)
    const known = new Set(updateRows.map(row => row.update.module.root))
    updateRows = [...updateRows, ...refined.filter(update => !known.has(update.module.root))
      .map(update => ({ update, state: 'pending' as const }))]
  }

  async function simple(owner: string, action: SubmoduleAction, label: string) {
    try { await run(owner, action, label); return true }
    catch (error) { report(error); return false }
  }

  async function submitAdd() {
    if (!addOwner || !addPath.trim() || (!existing && (!addUrl.trim() || !communication))) return
    if (await simple(addOwner, { kind: 'add', path: addPath.trim(), url: addUrl.trim(), existing }, 'サブモジュールを追加')) addOwner = ''
  }

  function select(path: string, module?: Submodule) {
    if (module && !module.head) detail = module
    else void switchTo(path)
  }

  async function acquire(module: Submodule) {
    if (await simple(module.owner, { kind: 'initialize', module }, 'サブモジュールを取得')) {
      detail = undefined
      await switchTo(module.root)
    }
  }

  async function remove(module: Submodule, kind: 'remove' | 'deinitialize') {
    const question = kind === 'remove' ? '親から登録を削除しますか？\n親の参照と .gitmodules に変更が入ります'
      : '子の作業フォルダを手元から外しますか？\n同じタブから取得し直せます'
    if (!await askConfirm(module.path + '\n\n' + question, true)) return
    if (withinCheckout(root, module.root) && !await switchTo(module.owner)) return
    if (await simple(module.owner, { kind, module }, kind === 'remove' ? 'サブモジュールの登録を削除' : 'サブモジュールを手元から外す')) {
      detail = undefined
    }
  }

  async function synchronize(module: Submodule) {
    if (await askConfirm(module.path + '\n\n手元の取得先を .gitmodules の URL に揃えますか？\n' + displaySubmoduleUrl(module.url ?? ''))) {
      await simple(module.owner, { kind: 'sync_url', module }, 'サブモジュールの取得先を同期')
    }
  }

  async function align(module: Submodule) {
    const expected = root
    preparing = true
    try {
      const update = await previewSubmodule(module.owner, module.path)
      if (root !== expected) return
      detail = undefined
      updateRoot = expected
      updateBefore = ''
      updateRows = [{ update, state: 'pending' }]
      updatesOpen = true
    } catch (error) { if (root === expected) report(error) }
    finally { preparing = false }
  }

  function actions(path: string, module?: Submodule): MenuItem[] {
    const items: MenuItem[] = []
    if (!module || module.head) {
      if (root !== path) items.push({ label: '開く', icon: 'repository', action: () => switchTo(path) })
      items.push({ label: 'サブモジュールを追加', icon: 'plus', tone: 'add', action: () => add(path) })
    }
    if (!module) return items
    items.push({ label: '状態を表示', icon: 'target', action: () => { detail = module } })
    if (!module.conflict && module.indexed) {
      if (!module.head) items.push({ label: '取得して開く', icon: 'pull', disabled: !communication && reasons.offline, action: () => acquire(module) })
      else if (module.head !== module.indexed) items.push({
        label: '親の指定に揃える', icon: 'compare', tone: 'change', disabled: preparing && reasons.working, action: () => align(module),
      })
    }
    if (module.head && module.url && module.localUrl !== module.url) {
      items.push({ label: '取得先を同期', icon: 'fetch', tone: 'change', action: () => synchronize(module) })
    }
    if (module.head) items.push({ label: '手元から外す', icon: 'minus', tone: 'remove', disabled: module.conflict && reasons.conflicts,
      divider: true, action: () => remove(module, 'deinitialize') })
    if (module.indexed) items.push({ label: '親から登録を削除', icon: 'trash', tone: 'remove', disabled: module.conflict && reasons.conflicts,
      divider: !module.head, action: () => remove(module, 'remove') })
    return items
  }

  function status(row: typeof updateRows[number], state: typeof row.state, error?: string) {
    updateRows = updateRows.map(item => item === row ? { ...item, state, error } : item)
  }

  async function execute(only?: string) {
    if (busy || running) return
    running = true
    cancelled = false
    const rows = updateRows.filter(row => row.state !== 'done' && (!only || row.update.module.root === only))
    const failed = new Set<string>()
    for (const row of rows) {
      if (cancelled) break
      const { module } = row.update
      if ([...failed].some(path => withinCheckout(module.owner, path))) continue
      let plan = savedPlan(row.update.plan)
      if (row.state === 'failed') {
        try { plan = savedPlan((await previewSubmodule(module.owner, module.path)).plan) }
        catch (error) { status(row, 'failed', String(error)); failed.add(module.root); continue }
      }
      try {
        const update = await previewSubmodule(module.owner, module.path)
        if (cancelled) break
        if (update.module.indexed !== module.indexed || !update.module.indexed) throw new Error('親の指定が変わりました')
        if (update.module.head === update.module.indexed) { status(row, 'done'); continue }
        if (update.plan.version !== plan.version) throw new Error('子の作業が変わりました。状態を確認して再実行してください')
        const perform = () => run(module.owner, { kind: 'align', module: update.module, plan }, '親の指定に揃える')
        let result = await perform()
        if (result.outcome.kind === 'name_branch') {
          const name = await askText('変更を保存する新しいブランチ名')
          if (cancelled) break
          if (!name?.trim()) { status(row, 'failed', '保存先のブランチ名が必要です'); failed.add(module.root); continue }
          plan = { ...plan, save_branch: name.trim() }
          result = await perform()
        }
        if (result.outcome.kind === 'completed') status(row, 'done')
        else {
          const reason = result.outcome.kind === 'organize'
            ? [result.outcome.reason, ...result.outcome.paths].join('\n') : '子の Changes で作業状態を確認してください'
          status(row, 'failed', reason); failed.add(module.root)
        }
      } catch (error) { status(row, 'failed', String(error)); failed.add(module.root) }
    }
    try { await refreshRemaining() } catch (error) { report(error) }
    running = false
  }

  function cancelUpdates() {
    cancelled = true
    void cancel().catch(report)
  }

  const pending = $derived(updateRows.filter(row => row.state !== 'done').length)
  const hasUpdates = $derived(root === updateRoot && pending > 0)
</script>

{#if visibleTree?.entries.length}
  <SubmoduleRail family={visibleTree} busy={reasonOf(running && 'サブモジュールを揃えています', busy && reasons.busy)} {select} {actions} />
{/if}

{#if hasUpdates && !updatesOpen}
  <button class="submodule-update quiet" {...unavailable(busy && reasons.busy)} data-tooltip="子を親の指定コミットに揃える" onclick={() => updatesOpen = true}>
    <Icon name="compare" size={14} />子も揃える <span>{pending}</span>
  </button>
{/if}

{#if addOwner}
  <Modal title="サブモジュールを追加" subtitle={basename(addOwner)} icon="plus" onclose={() => { if (!busy) addOwner = '' }}>
    <form class="dialog-content" onsubmit={event => { event.preventDefault(); void submitAdd() }}>
      <label class="module-checkbox"><input type="checkbox" bind:checked={existing} />既存のリポジトリを登録</label>
      <label for="module-path">親からの相対パス</label>
      <input {...textInputAttributes} id="module-path" bind:value={addPath} placeholder="libs/parser" {...unavailable(busy && reasons.busy)} />
      <label for="module-url">取得元 URL{existing ? '（空欄なら origin）' : ''}</label>
      <input {...textInputAttributes} id="module-url" bind:value={addUrl} {...unavailable(busy && reasons.busy)} />
      <div class="dialog-buttons">
        <button type="button" class="quiet" {...unavailable(busy && reasons.busy)} onclick={() => addOwner = ''}>キャンセル</button>
        <button class="primary tone-add" {...unavailable(busy && reasons.busy, !addPath.trim() && reasons.required('パス'),
          !existing && !addUrl.trim() && reasons.required('URL'), !existing && !communication && reasons.offline)}>追加</button>
      </div>
    </form>
  </Modal>
{/if}

{#if selected}
  {@const module = selected}
  <Modal title={module.name} subtitle={module.path} icon="repository" onclose={() => { if (!busy) detail = undefined }}>
    <div class="dialog-content">
      <dl class="module-detail">
        <dt>状態</dt><dd>{submoduleStates(module).map(state => state.label).join(' · ') || '親の指定と一致'}</dd>
        {#if module.url}<dt>共有 URL</dt><dd class="copyable">{displaySubmoduleUrl(module.url)}</dd>{/if}
        {#if module.localUrl && module.localUrl !== module.url}<dt>手元の URL</dt><dd class="copyable">{displaySubmoduleUrl(module.localUrl)}</dd>{/if}
        {#if module.indexed}<dt>親の指定</dt><dd class="copyable">{module.indexed}</dd>{/if}
        {#if module.head}<dt>子のコミット</dt><dd class="copyable">{module.head}</dd>{/if}
      </dl>
      <div class="dialog-buttons">
        <button class="quiet" {...unavailable(busy && reasons.busy)} onclick={() => detail = undefined}>閉じる</button>
        {#if module.head && module.indexed && module.head !== module.indexed && !module.conflict}
          <button class="tone-change" {...unavailable(busy && reasons.busy, preparing && reasons.working)} onclick={() => align(module)}>親の指定に揃える</button>
        {/if}
        {#if module.head}
          <button class="primary" {...unavailable(busy && reasons.busy)} onclick={() => { detail = undefined; void switchTo(module.root) }}>子を開く</button>
        {:else if module.indexed}
          <button class="primary" {...unavailable(busy && reasons.busy, !communication && reasons.offline, module.conflict && reasons.conflicts)} onclick={() => acquire(module)}>取得して開く</button>
        {/if}
      </div>
    </div>
  </Modal>
{/if}

{#if updatesOpen && root === updateRoot}
  <Modal title="子を親の指定に揃える" icon="compare" onclose={() => { if (!running) updatesOpen = false }}>
    <div class="dialog-content">
      <div class="update-list" aria-live="polite">
        {#each updateRows as row (row.update.module.root)}
          {@const module = row.update.module}
          {@const plan = savedPlan(row.update.plan)}
          <div class="update-row">
            <div>
              <strong data-tooltip={module.root}>{withinCheckout(module.root, updateRoot) ? module.root.slice(updateRoot.length + 1) || module.path : module.path}</strong>
              <div class="update-status">{row.state === 'done' ? '完了' : row.state === 'failed' ? '保留'
                : plan.changes.some(file => !file.submodule || file.staged !== '.') ? '自動コミットして更新' : '更新'}
                · {shortOid(module.head ?? '')} → {shortOid(module.indexed ?? '')}</div>
              {#if row.error}<div class="update-error">{row.error}</div>{/if}
            </div>
            {#if row.state !== 'done'}
              <button class="quiet" {...unavailable(running && 'サブモジュールを揃えています', busy && reasons.busy)} onclick={() => { updatesOpen = false; void switchTo(module.root) }}>子を開く</button>
              {#if updateRows.length > 1}<button {...unavailable(running && 'サブモジュールを揃えています', busy && reasons.busy)} onclick={() => execute(module.root)}>揃える</button>{/if}
            {/if}
          </div>
        {/each}
      </div>
      <div class="dialog-buttons">
        <LoadingSpinner pending={running} label="子を更新中" />
        {#if running}<button onclick={cancelUpdates}>キャンセル</button>{:else}
          <button class="quiet" onclick={() => updatesOpen = false}>閉じる</button>
          {#if pending}<button class="primary tone-change" {...unavailable(busy && reasons.busy)} onclick={() => execute()}>{pending === 1 ? '揃える' : 'まとめて揃える'}</button>{/if}
        {/if}
      </div>
    </div>
  </Modal>
{/if}

<style>
  .submodule-update { position: absolute; inset: auto 71px 12px auto; z-index: 3; display: flex; align-items: center;
    gap: 7px; border: 1px solid var(--line); background: var(--surface); }
  .module-checkbox { display: flex; align-items: center; gap: 7px; }
  .module-detail { display: grid; grid-template-columns: auto minmax(0, 1fr); column-gap: 16px; row-gap: 8px; margin: 0; }
  dt, .update-status { color: var(--muted); }
  dd { margin: 0; overflow-wrap: anywhere; }
  .update-list { max-height: min(52vh, 430px); overflow-y: auto; }
  .update-row { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; gap: 8px; align-items: start;
    padding: 10px 0; border-bottom: 1px solid var(--line); overflow-wrap: anywhere; }
  .update-status { margin-top: 4px; font-size: 12px; }
  .update-error { white-space: pre-wrap; color: var(--color-remove); }
</style>
