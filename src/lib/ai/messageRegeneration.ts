import { get, writable } from 'svelte/store'
import type { Draft } from '../api'
import { regenerateMessage } from './api'

export interface RegenerationTarget {
  root: string
  branch: string
  oid: string
}

interface Regeneration {
  pending: boolean
  draft?: Draft
  error?: string
}

export const messageRegenerations = writable(new Map<string, Regeneration>())

export function regenerationKey({ root, branch, oid }: RegenerationTarget) {
  return JSON.stringify([root, branch, oid])
}

export async function startRegeneration(target: RegenerationTarget, onStarted: () => void) {
  const key = regenerationKey(target)
  const previous = get(messageRegenerations).get(key)
  if (previous?.pending) return

  messageRegenerations.update(tasks => tasks.set(key, { pending: true, draft: previous?.draft }))
  const result: Regeneration = { pending: false, draft: previous?.draft }
  try {
    const draft = await regenerateMessage(target.root, target.branch, target.oid, onStarted)
    if (draft) result.draft = draft
  } catch (reason) {
    result.error = String(reason)
  }
  messageRegenerations.update(tasks => tasks.set(key, result))
}

export function clearRegeneration(target: RegenerationTarget) {
  messageRegenerations.update(tasks => {
    const key = regenerationKey(target)
    if (!tasks.get(key)?.pending) tasks.delete(key)
    return tasks
  })
}
