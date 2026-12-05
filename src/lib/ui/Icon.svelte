<script lang="ts">
  let { name, size = 16 }: { name: string; size?: number } = $props()
  const paths: Record<string, string> = {
    ai: 'M11 2c0 6-3 9-9 9 6 0 9 3 9 9 0-6 3-9 9-9-6 0-9-3-9-9Zm8 12v6m-3-3h6',
    logo: 'M5 3h14l3 9-10 9L2 12z M12 6v5m0 0-4 4m4-4 4 4',
    folder: 'M3 7V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v11H3z',
    repository: 'M6 3h14v18H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm-2 16a2 2 0 0 1 2-2h14M8 7h8m-8 4h5',
    local: 'M12 19V5m-5 5 5-5 5 5',
    worktree: 'M3 6h6l2 3h10v11H3zM8 13h8m-8 3h5',
    trash: 'M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7',
    branch: 'M6 6v12m12-12v3a5 5 0 0 1-5 5H6 M6 6a2 2 0 1 0 0-4 2 2 0 0 0 0 4Zm0 16a2 2 0 1 0 0-4 2 2 0 0 0 0 4ZM18 6a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z',
    changes: 'M3 5h18M5 5v14h14V5M9 12h6m-3-3v6',
    history: 'M3 12a9 9 0 1 1 2.7 6.4M3 4v8h7m2-5v5l3 2',
    graph: 'M6 4v16m0-8h6a5 5 0 0 0 5-5V4 M4 2h4v4H4Zm0 16h4v4H4ZM15 2h4v4h-4Z',
    fetch: 'M20 7a9 9 0 0 0-15-2L3 8m0-5v5h5m-4 9a9 9 0 0 0 15 2l2-3m0 5v-5h-5',
    pull: 'M12 3v12m-5-5 5 5 5-5M4 16v5h16v-5',
    push: 'M12 16V4m-5 5 5-5 5 5M4 16v5h16v-5',
    external: 'M13 4h7v7m0-7-9 9m6 0v7H4V7h7',
    chevron: 'm6 9 6 6 6-6', right: 'm9 6 6 6-6 6',
    left: 'm15 6-6 6 6 6', up: 'm6 15 6-6 6 6',
    plus: 'M12 5v14M5 12h14', minus: 'M5 12h14',
    expand: 'M8 3H3v5m13-5h5v5M3 16v5h5m13-5v5h-5',
    wrapText: 'M3 5h18M3 11h14a4 4 0 0 1 0 8h-4m3-3-3 3 3 3M3 19h6',
    collapse: 'M3 8h5V3m13 5h-5V3M8 21v-5H3m13 5v-5h5',
    close: 'm6 6 12 12M6 18 18 6',
    undo: 'M9 4 4 9l5 5M4 9h10a6 6 0 0 1 0 12h-2',
    amend: 'M5 11a7 7 0 0 1 12-5l2 2m0-5v5h-5M19 13a7 7 0 0 1-12 5l-2-2m0 5v-5h5',
    edit: 'm13 6 5 5M4 20l.9-4.9L16.5 3.5a2.1 2.1 0 0 1 3 0l1 1a2.1 2.1 0 0 1 0 3L8.9 19.1z',
    copy: 'M8 8h12v12H8zM16 8V4H4v12h4',
    revert: 'M3 12a9 9 0 1 1 3 6.7M3 5v7h7m5-3-3 3 3 3',
    cherry: 'M12 4v8m-4-4h8M4 17h5m6 0h5m-5 0a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z',
    login: 'M13 4h7v16h-7M3 12h12m-4-4 4 4-4 4',
    enter: 'M20 5v6a4 4 0 0 1-4 4H4m5-5-5 5 5 5',
    noNewline: 'M20 5v6a4 4 0 0 1-4 4H5m4-4-4 4 4 4M4 21 21 4',
    check: 'm5 12 4 4L19 6', commit: 'M3 12h5m8 0h5m-5 0a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z',
    file: 'M5 3h9l5 5v13H5zm9 0v6h5',
    image: 'M3 4h18v16H3zm0 12 5-5 4 4 3-3 6 6M16 9.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Z',
    audio: 'M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0Zm11-2a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z',
    code: 'm8 7-5 5 5 5m8-10 5 5-5 5',
    search: 'M20 20l-4-4m2-5a7 7 0 1 1-14 0 7 7 0 0 1 14 0Z',
    user: 'M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm-7 8v-1a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v1',
    settings: 'M4 6h7m4 0h5M4 12h3m4 0h9M4 18h11m4 0h1M11 4v4m-4 2v4m8 2v4',
    target: 'M12 2v4m0 12v4M2 12h4m12 0h4m-3 0a7 7 0 1 1-14 0 7 7 0 0 1 14 0Z',
    compare: 'M4 8h16m-4-4 4 4-4 4M20 16H4m4-4-4 4 4 4',
    move: 'M4 12h15m-6-6 6 6-6 6',
    alert: 'M12 8v5m0 3h.01M3 20h18L12 3Z',
    terminal: 'm5 7 5 5-5 5m7 0h6',
    home: 'm3 10 9-7 9 7v11h-6v-7H9v7H3Z',
    back: 'M20 12H4m6-6-6 6 6 6',
    mail: 'M3 5h18v14H3zM3 6l9 7 9-7',
    merge: 'M6 3v3a7 7 0 0 0 7 7h5m-4-4 4 4-4 4M6 6v15',
  }
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#if name === 'more'}
    <g stroke="none" fill="currentColor">
      <circle cx="12" cy="5" r="1.7" />
      <circle cx="12" cy="12" r="1.7" />
      <circle cx="12" cy="19" r="1.7" />
    </g>
  {:else}
    <path d={paths[name] ?? paths.file} />
  {/if}
</svg>
