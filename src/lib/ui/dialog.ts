import { writable } from 'svelte/store'
import type { Draft } from '../api'
import type { RegenerationTarget } from '../ai/messageRegeneration'

interface DialogRequest {
  title: string
  initial?: string
  executeWithShortcut?: boolean
  resolve: (value: string | null) => void
}

export const dialog = writable<DialogRequest | null>(null)

export interface CommitDialogRequest {
  title: string
  subtitle?: string
  label: string
  executeWithShortcut?: boolean
  tone: 'add' | 'change'
  initial: Draft
  cancel?: (draft: Draft) => void
  newBranch?: boolean
  allowEmptyTitle?: boolean
  regenerationTarget?: RegenerationTarget
  submit: (draft: Draft, branchName?: string) => Promise<boolean>
}

export const commitDialog = writable<CommitDialogRequest | null>(null)

export function askText(title: string, initial = '') {
  return new Promise<string | null>(resolve => dialog.set({ title, initial, resolve }))
}

export async function askConfirm(title: string, executeWithShortcut = false) {
  return new Promise<boolean>(resolve => dialog.set({ title, executeWithShortcut, resolve: value => resolve(value !== null) }))
}
