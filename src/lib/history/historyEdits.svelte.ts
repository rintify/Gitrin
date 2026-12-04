import { checkHistoryRewrite, shortRef, type Commit, type Draft, type HistoryTarget, type RunAction, type Snapshot } from '../api'
import { remoteTipKey } from '../repositoryRefs'
import { askConfirm, commitDialog } from '../ui/dialog'
import type { MenuItem } from '../ui/MenuPanel.svelte'
import { reasonOf, reasons } from '../ui/unavailable'

export type HistoryContext = { root: string; expected: HistoryTarget }

export function createHistoryEdits(
  current: () => { snapshot: Snapshot; draft: Draft; busy: boolean },
  rewriteOid: () => string | null | undefined,
  run: RunAction,
  report: (error: unknown) => void,
) {
  let permission = $state.raw<{ oid: string; reason: string } | null>(null)
  const root = $derived(current().snapshot.root)
  const branch = $derived(current().snapshot.branch)
  const remoteTips = $derived(remoteTipKey(current().snapshot.branches))
  $effect(() => {
    const oid = rewriteOid()
    void root
    void remoteTips
    permission = null
    if (!oid || !branch) return
    let active = true
    checkHistoryRewrite(oid).then(
      () => { if (active) permission = { oid, reason: '' } },
      error => { if (active) permission = { oid, reason: String(error) } },
    )
    return () => { active = false }
  })

  function target(): HistoryContext | null {
    const { root, branch, head } = current().snapshot
    return head && branch ? { root, expected: { head, branch } } : null
  }

  function matches({ root, expected }: HistoryContext) {
    const { snapshot } = current()
    return snapshot.root === root && snapshot.head === expected.head && snapshot.branch === expected.branch
  }

  function validate(context: HistoryContext) {
    if (matches(context)) return true
    report('作業ブランチの履歴が変わりました\n対象のコミットを選び直してください')
    return false
  }

  /** Why the commit's history cannot be rewritten now, or undefined when it can. */
  function editBlocked(oid: string) {
    const { snapshot, busy } = current()
    return reasonOf(busy && reasons.busy, !!snapshot.operation && reasons.operation(snapshot.operation),
      permission?.oid !== oid && '履歴を変更できるか確認中です', permission?.reason)
  }

  function canEdit(oid: string) {
    return !editBlocked(oid)
  }

  function undoItem(oid: string, load: (oid: string) => Commit | Promise<Commit>): MenuItem {
    // The menu closes before its action runs, so keep the permission used to enable this item.
    const context = target()
    const blocked = reasonOf(oid !== context?.expected.head && '取り消せるのは最新のコミットだけです', editBlocked(oid))
    const allowed = !blocked
    return {
      label: '直前のコミットを取り消す', term: 'Undo', icon: 'undo', tone: 'change',
      disabled: blocked,
      action: async () => {
        if (!allowed || !context || !validate(context)) return
        try {
          const commit = await load(oid)
          if (!validate(context)) return
          const { draft } = current()
          const notes = []
          if (commit.parents.length > 1) notes.push('マージコミットを取り消すと、ブランチは第 1 親に戻ります')
          if ((draft.title || draft.body) && (draft.title !== commit.title || draft.body !== commit.body)) {
            notes.push('Changes のコミットメッセージの下書きが上書きされます')
          }
          if (notes.length && !await askConfirm(['直前のコミットを取り消しますか？', ...notes].join('\n'))) return
          if (validate(context)) await run({ kind: 'undo', expected: context.expected })
        } catch (error) { report(error) }
      },
    }
  }

  function squash(context: HistoryContext, commits: string[], messages: Draft[], complete?: () => void) {
    if (!validate(context)) return
    commitDialog.set({
      title: 'コミットをまとめる',
      subtitle: shortRef(context.expected.branch) + ' の ' + commits.length + ' 件を 1 件にまとめます',
      label: 'まとめる',
      tone: 'change',
      initial: {
        title: messages[0]?.title ?? '',
        body: messages.map(commit => commit.body).filter(Boolean).join('\n\n'),
      },
      submit: async draft => {
        const success = validate(context) && await run({ kind: 'squash', expected: context.expected, commits, ...draft })
        if (success) complete?.()
        return success
      },
    })
  }

  return { target, matches, validate, canEdit, editBlocked, undoItem, squash }
}
