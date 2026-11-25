<script lang="ts">
  import DOMPurify from 'dompurify'
  import { Marked } from 'marked'
  import { on } from 'svelte/events'
  import { openWebLink } from '../api'

  let { body, onbodyclick }: { body: string; onbodyclick?: () => void } = $props()
  let content: HTMLDivElement
  const markdown = new Marked({
    renderer: { html: ({ text }) => {
      const literal = document.createElement('span')
      literal.textContent = text
      return literal.innerHTML
    } },
  })
  const html = $derived(DOMPurify.sanitize(markdown.parse(body, { async: false }), {
    ALLOWED_TAGS: ['a', 'blockquote', 'br', 'code', 'del', 'em', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6',
      'hr', 'li', 'ol', 'p', 'pre', 'strong', 'table', 'tbody', 'td', 'th', 'thead', 'tr', 'ul'],
    ALLOWED_ATTR: ['href', 'start', 'title'],
    ALLOWED_URI_REGEXP: /^https?:\/\//i,
    ALLOW_DATA_ATTR: false,
    ALLOW_ARIA_ATTR: false,
  }))

  $effect(() => on(content, 'click', event => {
    const link = event.target instanceof Element && event.target.closest('a[href]')
    if (!link) {
      if (!window.getSelection()?.toString()) onbodyclick?.()
      return
    }
    event.preventDefault()
    void openWebLink(link.getAttribute('href') ?? '').catch(console.error)
  }))
</script>

<div class="markdown copyable" bind:this={content}>{@html html}</div>

<style>
  .markdown { color: var(--text); line-height: 1.6; overflow-wrap: anywhere; }
  .markdown :global(p) { margin: 0 0 10px; }
  .markdown :global(a) { color: var(--accent-hover); }
  .markdown :global(pre), .markdown :global(code) { background: var(--surface); border-radius: 3px; }
  .markdown :global(pre) { padding: 9px; overflow: auto; }
  .markdown :global(pre code) { overflow-wrap: normal; }
  .markdown :global(blockquote) { margin: 10px 0; padding-left: 12px; border-left: 2px solid var(--line); }
  .markdown :global(table) { border-collapse: collapse; }
  .markdown :global(th), .markdown :global(td) { border: 1px solid var(--line); padding: 4px 8px; }
</style>
