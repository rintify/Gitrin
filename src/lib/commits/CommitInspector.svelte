<script lang="ts">
  import { untrack } from 'svelte'
  import * as api from '../api'
  import type { Commit, DiffSource, FileDiff, Selection } from '../api'
  import { copyFilePath, type CopyText } from '../clipboard'
  import { createContextMenu, isContextMenuKey } from '../ui/contextMenu.svelte'
  import DiffView from '../diff/DiffView.svelte'
  import DiffViewButtons from '../diff/DiffViewButtons.svelte'
  import { mediaPreview } from '../diff/media'
  import FileStatus from '../files/FileStatus.svelte'
  import FileTree from '../files/FileTree.svelte'
  import { filePathActions } from '../files/fileActions'
  import Icon from '../ui/Icon.svelte'
  import CopyButton from '../ui/CopyButton.svelte'
  import GitHubLink from '../github/GitHubLink.svelte'
  import InspectorHeader from '../ui/InspectorHeader.svelte'
  import RevisionPair from './RevisionPair.svelte'
  import CommitMarkdown from './CommitMarkdown.svelte'
  import LoadingSpinner from '../ui/LoadingSpinner.svelte'
  import { createViewCrossfade } from '../ui/motion'
  import MenuPanel from '../ui/MenuPanel.svelte'
  import { reasons } from '../ui/unavailable'

  let { visible, oid, comparison = null, comparisonVersion, historyRange = null, selectionCount = 0, parent = $bindable(0),
    waiting = false, subject, githubCommunication, commitTitle, swap, clear, graphLayout = false, compact = false, onexpand, copyText, report, onsearchpath }: {
    visible: boolean; oid: string | null; comparison?: [Selection, Selection] | null; comparisonVersion?: string; parent?: number
    historyRange?: { oldest: string; newest: string } | null; selectionCount?: number; copyText?: CopyText
    subject?: string; githubCommunication?: boolean; waiting?: boolean; report?: (error: unknown) => void
    onsearchpath?: (path: string) => void
    commitTitle?: (oid: string) => string | undefined; swap?: () => void; clear?: () => void; graphLayout?: boolean; compact?: boolean; onexpand?: () => void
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
  let filesRegion = $state<HTMLDivElement>()
  let filesBody = $state<HTMLDivElement>()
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
    contextMenu.toggle(event, { path, directory }, { atPointer: false })
  }
  const crossfadeFiles = createViewCrossfade({ reveal: true })
  const crossfadeDetail = createViewCrossfade()

  const source: DiffSource | null = $derived(comparison
    ? { kind: 'compare', before: comparison[0], after: comparison[1] }
    : historyRange ? { kind: 'history_range', ...historyRange }
    : oid ? { kind: 'commit', oid, parent } : null)
  const sourceKey = $derived(JSON.stringify([source, comparisonVersion]))
  const shownSource = $derived(presented?.source ?? null)
  const shownComparison = $derived(shownSource?.kind === 'compare' ? [shownSource.before, shownSource.after] as const : null)
  const details = $derived(presented?.details ?? null)
  const headerOid = $derived(shownSource?.kind === 'commit' ? shownSource.oid : !presented && !comparison ? oid : null)
  const headerSubject = $derived(shownComparison || (!presented && comparison) ? '変更を比較'
    : details?.title || (headerOid === oid && subject) || 'メッセージなし')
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
      const firstFile = current?.kind === 'history_range' || current?.kind === 'compare' ? list.value[0] : undefined
      const file = list.value.find(file => file.path === (requested ?? retained)) ?? firstFile
      const diff = current && file && active
        ? await readPart(api.diff(current, file), '')
        : { value: '', error: '' }
      return { key, count, source: current, details: metadata.value, detailsError: metadata.error,
        changes: list.value, filesError: list.error, file, patch: diff.value, diffError: diff.error }
    }

    void inspect().then(next => {
      if (!active) return
      const show = () => { presented = next; loading = false }
      const showDetail = () => crossfadeDetail(detailRegion, detailContent, show, true)
      if (previous?.key !== key) crossfadeFiles(filesRegion, filesBody, showDetail, !previous)
      else if (Boolean(previous.file) !== Boolean(next.file)) showDetail()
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

<div class="inspection-region loading-region" aria-busy={loading || waiting}>
  <LoadingSpinner pending={loading || waiting} label="詳細を読み込み中" />
  {#if graphLayout}
    <InspectorHeader kind={headerOid ? 'commit' : 'compare'} subject={headerSubject}>
      {#snippet action()}
        {#if headerOid && githubCommunication !== undefined && report}
          <GitHubLink kind="commit" value={headerOid} communication={githubCommunication} {report} />
        {/if}
      {/snippet}
    </InspectorHeader>
  {/if}
  <div class="inspection-content" inert={sourcePending}>
  {#if shownComparison}
    <div class="comparison-summary">
      <RevisionPair kind="compare" source={shownComparison[0]} target={shownComparison[1]} {commitTitle} {swap} {copyText} />
      <button class="quiet" onclick={clear}><Icon name="close" size={12} />比較を解除</button>
    </div>
  {/if}
<div class="history-inspection" class:graph-layout={graphLayout} class:compact-layout={compact}>
  <aside class="side changed-files" aria-labelledby={inspectorId + '-files'}>
    <header class="panel-title">
      <h2 id={inspectorId + '-files'}>変更されたファイル</h2>
    </header>
    <div class="files-region motion-region" bind:this={filesRegion}>
      <div class="files-body" bind:this={filesBody}>
        {#if shownSource?.kind === 'history_range'}
          <div class="history-parent range-label">{presentedRangeCount} 件のコミットの差分</div>
        {:else if details && details.parents.length > 1}
          <div class="history-parent">{@render compareParent(details)}</div>
        {/if}
        {#key presented?.key}
          <div class="file-list loading-region" bind:this={fileList} onscroll={() => contextMenu.close()}>
            {#if presented?.filesError}<div class="empty compact" role="alert">{presented.filesError}</div>
            {:else if presented && !shownSource && !waiting}
              <div class="empty compact">コミットを選択</div>
            {:else if shownSource}
              <div>
                {#if changes.length}
                  <FileTree scroller={fileList} files={changes} pathFor={file => file.path}
                    ondirectorymenu={(event, path) => toggleFileMenu(event, path, true)}>
                    {#snippet row(file, label)}
                      {@const pathCopy = copyFilePath(file.path, copyText)}
                      <button class="history-file quiet" class:active={file.path === selectedFile}
                        aria-pressed={file.path === selectedFile} data-tooltip={file.path}
                        data-copy-value={pathCopy['data-copy-value']} data-copy-label={pathCopy['data-copy-label']}
                        onclick={event => {
                          event.currentTarget.focus({ preventScroll: true })
                          if (compact) onexpand?.()
                          selectFile(!compact && selectedFile === file.path && shownSource?.kind === 'commit' ? '' : file.path)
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
        {/key}
      </div>
    </div>
  </aside>
  <section class="inspection motion-region" bind:this={detailRegion} aria-label={selectedFile ? 'ファイルの差分' : 'コミットの詳細'}>
    {#if selectedFile && !compact}
      <header class="panel-title inspect-files">
        <Icon name="file" /><h2 class="copyable" data-tooltip={selectedFile}>{selectedFile}</h2>
        <DiffViewButtons view={diffView} />
        <CopyButton value={selectedFile} label="相対パス" {copyText} />
      </header>
    {/if}
    <div class="inspection-content" bind:this={detailContent}>
      {#if selectedFile && !compact}
        {@render diffBody()}
      {:else if presented?.detailsError}
        <div class="empty compact" role="alert">{presented.detailsError}</div>
      {:else if details}
        <div class="commit-overview">{@render summary()}</div>
      {:else if presented && !waiting && !compact}
        {@render diffBody()}
      {/if}
    </div>
  </section>
</div>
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
  {#if details}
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
          <dd><time class="copyable" datetime={details.date} data-tooltip={details.date}>{dateLabel(details.date)}</time></dd>
        </div>
        <div class="commit-id">
          <dt>コミットID</dt>
          <dd class="copy-value">
            <code class="copyable" data-tooltip={details.oid}>{api.shortOid(details.oid)}</code>
            <CopyButton value={details.oid} label="コミットID" {copyText} showShortcut />
          </dd>
        </div>
      </dl>
      {#if details.body}
        <div class="commit-description">
          <CommitMarkdown body={details.body} onbodyclick={compact ? () => {
            if (selectedFile) selectFile('')
            onexpand?.()
          } : undefined} />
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
        <label class="merge-parent" class:chosen={parent === index} data-tooltip={subject ? subject + ' · ' + oid : oid}>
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
      {@const error = presented.diffError || presented.filesError}
      {#if error}
        <div class="empty compact" role="alert">{error}</div>
      {:else if presented.file && shownSource}
        {@const file = presented.file}
        {@const current = shownSource}
        <DiffView bind:this={diffView} patch={presented.patch} fileKey={JSON.stringify([current, file.path])}
          media={mediaPreview(file.path, api.fileVersions(current, file.path, file.oldPath), presented.patch)}
          busy={loading && reasons.diff} loadContext={() => api.diffContext(current, file.path, file.kind === 'D')} />
      {:else if shownSource}
        <div class="empty compact">変更ファイルはありません</div>
      {:else}
        <div class="empty"><Icon name="commit" size={28} /><h2>コミットを選択</h2></div>
      {/if}
    {/if}
  </div>
{/snippet}

<style>
  .inspection-region, .inspection-content, .inspection, .files-region, .files-body { display: flex; flex-direction: column; flex: 1; min-height: 0; min-width: 0; }
  .history-inspection { flex: 1; display: grid; grid-template-columns: clamp(155px, 31%, 270px) minmax(0, 1fr); min-width: 0; min-height: 0; }
  .graph-layout { grid-template-columns: minmax(0, 1fr) clamp(155px, 31%, 270px); }
  .graph-layout .changed-files { grid-column: 2; grid-row: 1; border-right: 0; border-left: 1px solid var(--line); }
  .graph-layout .inspection { grid-column: 1; grid-row: 1; }
  .compact-layout { display: flex; flex-direction: column; }
  .compact-layout .inspection { order: -1; flex: 0 1 auto; max-height: 48%; overflow: auto; }
  .compact-layout .changed-files { flex: 1; border-left: 0; border-top: 1px solid var(--line); }
  .compact-layout .inspect-title { padding: 10px 12px; }
  .compact-layout .commit-description { cursor: pointer; max-height: 9rem; overflow: auto; }
  .changed-files .file-list { scrollbar-gutter: stable; }
  .history-parent { padding: 9px 12px; border-bottom: 1px solid var(--line); }
  .range-label { color: var(--muted); padding-inline: 13px; font-size: 11px; }
  .commit-overview { min-height: 0; overflow: auto; }
  .history-file { width: 100%; height: 28px; min-height: 28px; border-radius: 0; padding: 0 10px 0 14px; gap: 7px; text-align: left; font-weight: 400; }
  .history-file.active:hover { background: var(--selection-strong); }
  .history-file-path { flex: 1; }
  .inspect-files { justify-content: flex-start; }
  .inspect-files h2 { flex: 1; }
  .inspect-files > :global(svg) { flex: none; }
  .inspect-title { padding: 20px 17px 14px; }
  .inspect-title h2 { margin: 0; font-size: 18px; line-height: 1.4; overflow-wrap: anywhere; }
  .metadata { display: flex; flex-wrap: wrap; gap: 9px 18px; margin: 12px 0; font-size: 12px; overflow-wrap: anywhere; }
  .metadata > div { min-width: 0; }
  .metadata dt { color: var(--muted); font-size: 11px; margin-bottom: 3px; }
  .metadata dd { margin: 0; line-height: 1.45; }
  .author-email { color: var(--muted); display: block; font-size: 11px; }
  .commit-id { flex: 1 1 150px; }
  .merge-comparison { min-width: 0; margin: 0; padding: 0; border: 0; }
  .merge-comparison legend { display: flex; align-items: center; gap: 5px; padding: 0; font-weight: 650; font-size: 11px; }
  .merge-comparison p { margin: 4px 0 7px; color: var(--muted); font-size: 11px; line-height: 1.45; }
  .merge-parents { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 142px), 1fr)); gap: 4px; max-height: 150px; overflow: auto; }
  .merge-parent { display: flex; align-items: center; gap: 7px; min-width: 0; padding: 5px 7px; cursor: pointer; background: var(--surface); border: 1px solid var(--line); border-radius: 4px; }
  .merge-parent:hover { background: var(--elevated); }
  .merge-parent.chosen { background: var(--selection); border-color: var(--accent); }
  .merge-parent input { appearance: auto; flex: none; width: 14px; height: 14px; margin: 0; padding: 0; background: transparent; box-shadow: none; accent-color: var(--accent); }
  .merge-parent-text { display: grid; gap: 2px; min-width: 0; font-size: 11px; line-height: 1.2; }
  .merge-parent-text .truncate { color: var(--muted); }
  .inspect-title .merge-comparison { margin: 10px 0 6px; }
  .commit-description { border-top: 1px solid var(--line); margin-top: 12px; padding-top: 10px; }
  .comparison-summary { padding: 10px 12px 6px; border-bottom: 1px solid var(--line); background: #101113; }
  .comparison-summary > button { display: flex; margin: 4px 0 0 auto; min-height: 24px; font-size: 11px; color: var(--muted); }
</style>
