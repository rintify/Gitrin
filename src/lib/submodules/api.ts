import { invoke } from '@tauri-apps/api/core'
import type { OperationOutcome, OperationPlan } from '../api'

export interface Submodule {
  owner: string
  root: string
  path: string
  name: string
  url: string | null
  localUrl: string | null
  recorded: string | null
  indexed: string | null
  head: string | null
  dirty: boolean
  conflict: boolean
  currentSide: string | null
  incomingSide: string | null
}

export interface Family { root: string; current: string; entries: Submodule[] }
export interface SubmoduleCommit { oid: string; subject: string; added: boolean }
export interface SubmoduleUpdate { module: Submodule; plan: OperationPlan }
export type SubmoduleAction =
  | { kind: 'add'; path: string; url: string; existing: boolean }
  | { kind: 'align'; module: Submodule; plan: OperationPlan }
  | { kind: 'initialize' | 'remove' | 'deinitialize' | 'sync_url' | 'use_checkout'; module: Submodule }

export const family = (expected: string) => invoke<Family | null>('submodule_family', { expected })
export const switchSubmodule = (path: string, expected: string) => invoke<void>('switch_submodule', { path, expected })
export const compareSubmodule = (expected: string, path: string) =>
  invoke<SubmoduleCommit[]>('submodule_compare', { expected, path })
export const previewSubmodule = (owner: string, path: string) =>
  invoke<SubmoduleUpdate>('submodule_preview', { owner, path })
export const submoduleUpdates = (expected: string, before: string) =>
  invoke<SubmoduleUpdate[]>('submodule_updates', { expected, before })
export const submoduleOperation = (owner: string, action: SubmoduleAction) =>
  invoke<{ outcome: OperationOutcome; saved: string | null }>('submodule_operation', { owner, action })
export type SubmoduleResult = Awaited<ReturnType<typeof submoduleOperation>>

export function submoduleStates(module: Submodule) {
  const states = []
  if (module.conflict) states.push({ icon: 'alert', label: '参照が競合', tone: 'conflict' })
  if (!module.indexed && !module.conflict) states.push({ icon: 'minus', label: '登録の削除をステージ済み', tone: 'remove' })
  else if (!module.head) states.push({ icon: 'pull', label: '未取得', tone: '' })
  if (module.dirty) states.push({ icon: 'edit', label: '子に未コミットの変更あり', tone: 'change' })
  if (module.indexed && module.head && module.head !== module.indexed) states.push({ icon: 'compare', label: '親の指定と異なるコミット', tone: 'change' })
  else if (module.indexed && module.indexed !== module.recorded) states.push({ icon: 'check', label: '参照の更新をステージ済み', tone: 'add' })
  return states
}

export function withinCheckout(root: string, parent: string) {
  return root === parent || root.startsWith(parent + '/') || root.startsWith(parent + '\\')
}

export function displaySubmoduleUrl(value: string) {
  try {
    const url = new URL(value)
    url.username = ''
    url.password = ''
    url.search = ''
    url.hash = ''
    return url.toString()
  } catch { return value }
}
