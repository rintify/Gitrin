// A control that cannot be used carries the reason instead of a bare boolean,
// so hovering the grayed-out control can explain what blocks it.
// Give reasons in priority order: the first one that applies is shown.
export type Reason = string | false | null | undefined | 0

export const disabledReasonAttribute = 'data-disabled-reason'

/** The first reason that applies, or undefined when the control is usable. */
export function reasonOf(...reasons: Reason[]): string | undefined {
  for (const reason of reasons) if (reason) return reason
  return undefined
}

/** Attributes for a natively disabled element: spread onto it with {...unavailable(...)}. */
export function unavailable(...reasons: Reason[]) {
  const reason = reasonOf(...reasons)
  return { disabled: !!reason, [disabledReasonAttribute]: reason }
}

/** Attributes for a control that stays focusable while it waits (aria-disabled). */
export function pendingUnavailable(...reasons: Reason[]) {
  const reason = reasonOf(...reasons)
  return { 'aria-disabled': reason ? true : undefined, [disabledReasonAttribute]: reason }
}

/** Shared wording, so the same cause reads the same everywhere. */
export const reasons = {
  busy: 'Git の操作を実行中です',
  staging: 'ステージの変更を反映中です',
  offline: '外部通信がオフです。メニューバーの通信設定からオンにしてください',
  saving: '保存中です',
  working: '処理中です',
  picking: 'フォルダを選択中です',
  loading: '読み込み中です',
  diff: '差分を読み込み中です',
  conflicts: '未解決のコンフリクトがあります',
  noRemote: 'リモートが登録されていません',
  noCommit: '最初のコミットを作成してください',
  detached: 'ブランチにチェックアウトしていません',
  deleting: 'ブランチの削除を確認中です',
  operation: (name?: string | null) => (name ? name + ' ' : 'マージなどの操作') + 'が進行中です',
  graphOperation: 'グラフ上の操作を選択中です',
  required: (label: string) => label + 'を入力してください',
} as const
