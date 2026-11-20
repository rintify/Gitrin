<script lang="ts">
  import { untrack } from 'svelte'
  import * as api from '../api'
  import type { Commit, DiffSource, FileDiff, Selection } from '../api'
  import type { Snippet } from 'svelte'
  import { copyFilePath, copyShortcut, type CopyText } from '../clipboard'
  import { createContextMenu, isContextMenuKey } from '../ui/contextMenu.svelte'
  import DiffView from '../diff/DiffView.svelte'
  import DiffExpandButton from '../diff/DiffExpandButton.svelte'
  import FileStatus from '../files/FileStatus.svelte'
  import FileTree from '../files/FileTree.svelte'
  import { filePathActions } from '../files/fileActions'
  import { copyCommand } from '../ui/shortcuts'
  import Icon from '../ui/Icon.svelte'
  import CommitMarkdown from './CommitMarkdown.svelte'
  import SelectMenu from '../ui/SelectMenu.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { createViewCrossfade } from '../ui/motion'
  import MenuPanel from '../ui/MenuPanel.svelte'

  let { visible, oid, comparison = null, comparisonVersion, historyRange = null, selectionCount = 0, parent = $bindable(0),
    splitFiles = false, waiting = false, label, swap, clear, close, actions, copyText, report, onsearchpath }: {
    visible: boolean; oid: string | null; comparison?: [Selection, Selection] | null; comparisonVersion?: string; parent?: number
    historyRange?: { oldest: string; newest: string } | null; selectionCount?: number; copyText?: CopyText
    splitFiles?: boolean; waiting?: boolean; report?: (error: unknown) => void
    onsearchpath?: (path: string) => void
    label?: (selection: Selection) => string; swap?: () => void; clear?: () => void; close?: () => void
    actions?: Snippet<[Commit]>
  } = $props()
  const inspectorId = $props.id()
  type Inspection = {
    key: string
    count: number
    source: DiffSource | null
    details: Commit | null
    detailsError: string
    changes: FileDiff[]
    filesError: string
    file: FileDiff | undefined
    patch: string
    diffError: string
  }
  let presented = $state.raw<Inspection>()
  let fileRequest = $state.raw<{ key: string; path: string }>()
  let parentTitles = $state.raw(new Map<string, string>())
  let diffView = $state<ReturnType<typeof DiffView>>()
  let loading = $state(false)
  let region = $state<HTMLDivElement>()
  let content = $state<HTMLDivElement>()
  let fileList = $state<HTMLDivElement>()
  let detailRegion = $state<HTMLElement>()
  let detailContent = $state<HTMLDivElement>()
  const contextMenu = createContextMenu<{ path: string; directory: boolean }>()
  const fileMenu = $derived(contextMenu.current)

  function fileMenuActions(path: string, directory: boolean, onError: (error: unknown) => void) {
    const items = filePathActions(path, onError, copyText, !directory)
    if (onsearchpath && !directory) {
      items.push({
        label: 'このファイルの変更履歴を検索', icon: 'search', divider: true,
        action: () => onsearchpath?.(path),
      })
    }
    return items
  }

  function toggleFileMenu(event: MouseEvent | KeyboardEvent, path: string, directory = false) {
    if (fileMenu?.anchor === event.currentTarget) {
      event.preventDefault()
      contextMenu.close(true)
    } else contextMenu.open(event, { path, directory }, false)
  }
  const crossfade = createViewCrossfade()
  const crossfadeDetail = createViewCrossfade()

  const source: DiffSource | null = $derived(comparison
    ? { kind: 'compare', before: comparison[0], after: comparison[1] }
    : historyRange ? { kind: 'history_range', ...historyRange }
    : oid ? { kind: 'commit', oid, parent } : null)
  const sourceKey = $derived(JSON.stringify([source, comparisonVersion]))
  const shownSource = $derived(presented?.source ?? null)
  const shownComparison = $derived(shownSource?.kind === 'compare' ? [shownSource.before, shownSource.after] as const : null)
  const details = $derived(presented?.details ?? null)
  const changes = $derived(presented?.changes ?? [])
  const presentedRangeCount = $derived(presented?.count ?? 0)
  const selectedFile = $derived(presented?.file?.path ?? '')
  const author = $derived(details && /^(.*) <([^<>]*)>$/.exec(details.author))
  const sourcePending = $derived(loading && presented?.key !== sourceKey)

  async function readPart<T>(read: Promise<T>, empty: T) {
    try { return { value: await read, error: '' } }
    catch (error) { return { value: empty, error: String(error) } }
  }

  $effect(() => {
    if (!visible) { contextMenu.close(); return }
    const key = sourceKey
    const current = source
    const request = fileRequest
    const count = selectionCount
    const previous = untrack(() => presented)
    const requested = previous?.key === key && request?.key === key ? request.path : undefined
    if (previous?.key === key && previous.count === count &&
      (requested === undefined || requested === (previous.file?.path ?? ''))) {
      loading = false
      return
    }
    let active = true
    if (previous?.key !== key) contextMenu.close()
    loading = Boolean(current)

    async function inspect(): Promise<Inspection> {
      const commit = current?.kind === 'commit' ? current.oid : null
      const loaded = previous?.key === key ? previous : null
      const [metadata, list] = await Promise.all([
        commit && commit !== previous?.details?.oid
          ? readPart(api.commit(commit), null)
          : { value: commit ? previous?.details ?? null : null, error: '' },
        current && !loaded
          ? readPart(api.files(current), [])
          : { value: loaded?.changes ?? [], error: loaded?.filesError ?? '' },
      ])
      const retained = commit && previous?.source?.kind === 'commit' && previous.source.oid === commit ? previous.file?.path : undefined
      const path = requested ?? retained ?? (!splitFiles || current?.kind === 'history_range' ? list.value[0]?.path : undefined)
      const file = list.value.find(file => file.path === path) ??
        ((!splitFiles || current?.kind === 'history_range') ? list.value[0] : undefined)
      const diff = current && file && active
        ? await readPart(api.diff(current, file), '')
        : { value: '', error: '' }
      return { key, count, source: current, details: metadata.value, detailsError: metadata.error,
        changes: list.value, filesError: list.error, file, patch: diff.value, diffError: diff.error }
    }

    void inspect().then(next => {
      if (!active) return
      const show = () => { presented = next; loading = false }
      if (previous?.key !== key) crossfade(region, content, show)
      else if (splitFiles && Boolean(previous.file) !== Boolean(next.file)) crossfadeDetail(detailRegion, detailContent, show)
      else show()
    })
    return () => { active = false }
  })

  $effect(() => {
    const parents = visible ? details?.parents : undefined
    if (!parents || parents.length < 2) return
    let active = true
    api.graphLabels(parents).then(labels => {
      if (active) parentTitles = new Map([...parentTitles, ...labels.map(label => [label.oid, label.title] as const)])
    }).catch(() => { /* Keep the commit IDs visible if subjects are unavailable. */ })
    return () => { active = false }
  })

  function selectFile(path: string) {
    if (!sourcePending) fileRequest = { key: sourceKey, path }
  }

  function dateLabel(value: string) {
    const date = /^(\d{4})-(\d{2})-(\d{2})/.exec(value)
    return date ? Number(date[1]) + '年' + Number(date[2]) + '月' + Number(date[3]) + '日' : value
  }
</script>

<div class="inspection-region motion-region loading-region" bind:this={region} aria-busy={loading || waiting}>
  <LoadingSpinner pending={loading || waiting} label="詳細を読み込み中" />
  <div class="inspection-content" bind:this={content} inert={sourcePending}>
{#if splitFiles}<div class="history-inspection">
  <aside class="side changed-files" aria-labelledby="history-files-title">
    <header class="panel-title">
      <h2 id="history-files-title">変更されたファイル</h2>
    </header>
    {#if shownSource?.kind === 'history_range'}
      <div class="history-parent range-label">{presentedRangeCount} 件のコミットの差分</div>
    {:else if details && details.parents.length > 1}
      <div class="history-parent">{@render compareParent(details)}</div>
    {/if}
    <div class="file-list loading-region" bind:this={fileList} onscroll={() => contextMenu.close()}>
      {#if presented?.filesError}<div class="empty compact" role="alert">{presented.filesError}</div>
      {:else if presented && !shownSource && !waiting}
        <div class="empty compact appear">コミットを選択</div>
      {:else if shownSource}
        <div>
          {#if changes.length}
            <FileTree scroller={fileList} files={changes} pathFor={file => file.path}
              ondirectorymenu={(event, path) => toggleFileMenu(event, path, true)}>
              {#snippet row(file, label)}
                {@const pathCopy = copyFilePath(file.path, copyText)}
                <button class="history-file quiet" class:active={file.path === selectedFile}
                  aria-pressed={file.path === selectedFile} title={file.path}
                  data-copy-value={pathCopy['data-copy-value']} data-copy-label={pathCopy['data-copy-label']}
                  onclick={event => {
                    event.currentTarget.focus({ preventScroll: true })
                    selectFile(selectedFile === file.path && shownSource?.kind !== 'history_range' ? '' : file.path)
                  }}
                  oncontextmenu={event => toggleFileMenu(event, file.path)}
                  oncopy={pathCopy.oncopy}
                  onkeydown={event => {
                    if (!pathCopy.keydown(event) && isContextMenuKey(event)) toggleFileMenu(event, file.path)
                  }}>
                  <span class="history-file-path truncate">{label}</span>
                  <FileStatus kind={file.kind} />
                </button>
              {/snippet}
            </FileTree>
          {:else}<div class="empty compact">変更ファイルはありません</div>{/if}
        </div>
      {/if}
    </div>
  </aside>
  <section class="inspection motion-region" bind:this={detailRegion} aria-label={selectedFile ? 'ファイルの差分' : 'コミットの詳細'}>
    <div class="inspection-content" bind:this={detailContent}>
      {#if selectedFile}
        <header class="panel-title inspect-files">
          <Icon name="file" /><h2 class="copyable" title={selectedFile}>{selectedFile}</h2>
          <DiffExpandButton view={diffView} />
        </header>
        {@render diffBody()}
      {:else if presented?.detailsError}
        <div class="empty compact" role="alert">{presented.detailsError}</div>
      {:else if details}
        <div class="commit-overview">{@render summary()}</div>
      {:else if presented && !waiting}
        {@render diffBody()}
      {/if}
    </div>
  </section>
</div>
{:else}
<section class="inspection" aria-label={shownComparison ? '2 点の比較結果' : 'コミットの詳細'}>
  {#if close}
    <header class="inspector-bar">
      <strong><Icon name={shownComparison ? 'compare' : 'commit'} />{shownComparison ? '変更を比較' : 'コミット'}</strong>
      <button class="icon quiet" aria-label="詳細を閉じる" onclick={close}><Icon name="close" /></button>
    </header>
  {/if}
  {@render summary()}
  {#if shownSource && changes.length}
    <div class="panel-title inspect-files">
      <SelectMenu label="変更ファイル" icon="file" bind:value={() => selectedFile, selectFile} options={changes.map(file => ({ value: file.path, label: file.path }))} />
      <span>{changes.length} ファイル</span>
      <DiffExpandButton view={diffView} />
    </div>
  {/if}
  {@render diffBody()}
</section>
{/if}
  </div>
</div>

{#if fileMenu && report}
  {@const { path, directory } = fileMenu.item}
  {#key fileMenu}
    <MenuPanel items={fileMenuActions(path, directory, report)} title={path}
      anchor={fileMenu.anchor} anchorEdge="right" close={contextMenu.close} />
  {/key}
{/if}

{#snippet summary()}
  {#if shownComparison}
    <div class="inspect-title">
      <div class="comparison-direction">
        <div><span>変更前</span><strong title={label?.(shownComparison[0])}>{label?.(shownComparison[0])}</strong></div>
        <button class="icon quiet" title="比較方向を反転" aria-label="比較方向を反転" onclick={swap}><Icon name="compare" /></button>
        <div><span>変更後</span><strong title={label?.(shownComparison[1])}>{label?.(shownComparison[1])}</strong></div>
      </div>
      <button class="quiet" onclick={clear}>比較を解除</button>
    </div>
  {:else if details}
    <div class="inspect-title">
      <h2 class="copyable">{details.title || 'メッセージなし'}</h2>
      <dl class="metadata">
        <div>
          <dt>作成者</dt>
          <dd class="copyable">
            <strong>{(author?.[1] ?? details.author) || '不明'}</strong>
            {#if author?.[2]}<span class="author-email">{author[2]}</span>{/if}
          </dd>
        </div>
        <div>
          <dt>作成日</dt>
          <dd><time class="copyable" datetime={details.date} title={details.date}>{dateLabel(details.date)}</time></dd>
        </div>
        <div>
          <dt>コミットID</dt>
          <dd>
            {#if copyText}
              <button type="button" class="quiet copy-id" title={'完全なIDをコピー · ' + details.oid}
                aria-label="完全なコミットIDをコピー" data-copy-value={details.oid} data-copy-label="コミットID"
                aria-keyshortcuts={copyCommand.aria}
                onkeydown={event => {
                  if (!copyShortcut(event)) return
                  event.preventDefault()
                  copyText?.(details.oid, 'コミットID')
                }}
                onclick={() => details && copyText(details.oid, 'コミットID')}>
                <code>{api.shortOid(details.oid)}</code><Icon name="copy" size={13} /><kbd class="shortcut" aria-hidden="true">{copyCommand.label}</kbd>
              </button>
            {:else}
              <code class="copyable" title={details.oid}>{api.shortOid(details.oid)}</code>
            {/if}
          </dd>
        </div>
      </dl>
      {#if !splitFiles && details.parents.length > 1}{@render compareParent(details)}{/if}
      {#if details.body}
        <div class="commit-description">
          {#if splitFiles}<CommitMarkdown body={details.body} />
          {:else}<pre class="description copyable">{details.body}</pre>{/if}
        </div>
      {/if}
      {#if !splitFiles && actions}
        <div class="button-row">
          {@render actions(details)}
        </div>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet compareParent(commit: Commit)}
  <fieldset class="merge-comparison" aria-describedby={inspectorId + '-merge-hint'}>
    <legend><Icon name="merge" size={14} />マージ差分の比較基準</legend>
    <p id={inspectorId + '-merge-hint'}>選んだ側のマージ直前と、マージ結果を比較します</p>
    <div class="merge-parents">
      {#each commit.parents as oid, index (oid)}
        {@const role = index === 0 ? '取り込み先' : commit.parents.length === 2 ? '取り込み元' : '取り込み元 ' + index}
        {@const subject = parentTitles.get(oid)}
        <label class="merge-parent" class:chosen={parent === index} title={subject ? subject + ' · ' + oid : oid}>
          <input type="radio" name={inspectorId + '-merge-parent'} value={index} bind:group={parent} />
          <span class="merge-parent-text">
            <strong>{role}</strong>
            <span class="truncate">{subject || api.shortOid(oid)}</span>
          </span>
        </label>
      {/each}
    </div>
  </fieldset>
{/snippet}

{#snippet diffBody()}
  <div class="loading-body loading-region">
    {#if presented}
      {@const error = presented.diffError || presented.filesError || (!splitFiles && presented.detailsError)}
      {#if error}
        <div class="empty compact" role="alert">{error}</div>
      {:else if presented.file && shownSource}
        {@const file = presented.file}
        {@const current = shownSource}
        <DiffView bind:this={diffView} patch={presented.patch} fileKey={JSON.stringify([current, file.path])}
          busy={loading} loadContext={() => api.diffContext(current, file.path, file.kind === 'D')} />
      {:else if shownSource}
        <div class="empty compact">変更ファイルはありません</div>
      {:else}
        <div class="empty"><Icon name="commit" size={28} /><h2>コミットを選択</h2></div>
      {/if}
    {/if}
  </div>
{/snippet}

<style>
  .inspection-region, .inspection-content, .inspection { display: flex; flex-direction: column; flex: 1; min-height: 0; min-width: 0; }
  .history-inspection { flex: 1; display: grid; grid-template-columns: clamp(155px, 31%, 270px) minmax(0, 1fr); min-width: 0; min-height: 0; }
  .changed-files .file-list { scrollbar-gutter: stable; }
  .history-parent { padding: 9px 12px; border-bottom: 1px solid var(--line); }
  .range-label { color: var(--muted); padding-inline: 13px; font-size: 11px; }
  .commit-overview { min-height: 0; overflow: auto; }
  .history-file { width: 100%; height: 28px; min-height: 28px; border-radius: 0; padding: 0 10px 0 14px; gap: 7px; text-align: left; font-weight: 400; }
  .history-file.active:hover { background: var(--selection-strong); }
  .history-file-path { flex: 1; }
  .inspector-bar { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 8px 14px; border-bottom: 1px solid var(--line); }
  .inspector-bar strong { display: flex; align-items: center; gap: 8px; }
  .inspect-files { justify-content: flex-start; }
  .inspect-files > :global(svg), .inspect-files > span { flex: none; }
  .inspect-files > :global(.dropdown-trigger) { min-width: 0; }
  .inspect-files > span { white-space: nowrap; font-size: 11px; color: var(--muted); }
  .inspect-title { padding: 20px 17px 14px; }
  .inspect-title h2 { margin: 0; font-size: 18px; line-height: 1.4; overflow-wrap: anywhere; }
  .metadata { display: flex; flex-wrap: wrap; gap: 9px 18px; margin: 12px 0; font-size: 12px; overflow-wrap: anywhere; }
  .metadata > div { min-width: 0; }
  .metadata dt { color: var(--muted); font-size: 11px; margin-bottom: 3px; }
  .metadata dd { margin: 0; line-height: 1.45; }
  .author-email { color: var(--muted); display: block; font-size: 11px; }
  .copy-id { min-height: 22px; padding: 2px 5px; margin: -2px 0 0 -5px; gap: 5px; }
  .copy-id :global(svg) { color: var(--muted); }
  .merge-comparison { min-width: 0; margin: 0; padding: 0; border: 0; }
  .merge-comparison legend { display: flex; align-items: center; gap: 5px; padding: 0; font-weight: 650; font-size: 11px; }
  .merge-comparison p { margin: 4px 0 7px; color: var(--muted); font-size: 11px; line-height: 1.45; }
  .merge-parents { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 142px), 1fr)); gap: 4px; max-height: 150px; overflow: auto; }
  .merge-parent { display: flex; align-items: center; gap: 7px; min-width: 0; padding: 5px 7px; cursor: pointer; background: var(--surface); border: 1px solid var(--line); border-radius: 4px; }
  .merge-parent:hover { background: var(--elevated); }
  .merge-parent.chosen { background: var(--selection); border-color: var(--accent); }
  .merge-parent input { appearance: auto; flex: none; width: 14px; height: 14px; margin: 0; padding: 0; background: transparent; box-shadow: none; accent-color: var(--accent); }
  .merge-parent input:focus-visible { outline: 1px solid var(--accent-hover); outline-offset: 2px; }
  .merge-parent-text { display: grid; gap: 2px; min-width: 0; font-size: 11px; line-height: 1.2; }
  .merge-parent-text .truncate { color: var(--muted); }
  .inspect-title .merge-comparison { margin: 10px 0 6px; }
  .commit-description { border-top: 1px solid var(--line); margin-top: 12px; padding-top: 10px; }
  .description { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 115px; overflow: auto; margin: 0 0 10px; color: #ddd; font: 12px/1.6 var(--mono); }
  .comparison-direction { display: grid; grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr); align-items: center; gap: 6px; }
  .comparison-direction > div { display: grid; gap: 4px; background: #191919; padding: 9px; border-radius: 2px; }
  .comparison-direction span { color: var(--muted); font-size: 10px; }
  .comparison-direction strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 12px var(--mono); }
  .comparison-direction + .quiet { margin-top: 7px; }
</style>
