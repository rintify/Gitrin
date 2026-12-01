import { Channel, invoke } from '@tauri-apps/api/core'
import type { Draft } from '../api'

export type Harness = 'codex' | 'claude'
export interface Settings {
  enabled: boolean
  harness: Harness
  worktree_harness: Harness
  model: string
  effort: string
}
export interface Model { id: string; label: string; harness: Harness; efforts: string[] }
export interface Preferences { settings: Settings; models: Model[]; last_error: string | null; repositories: Record<string, boolean> }
export type PromptKind = 'repository' | 'secrets'
export type Decision = 'allow' | 'deny' | 'skip'

export interface Job {
  id: number
  root: string
  branch: string
  oid: string
  harness: Harness
  model: string
  phase: 'queued' | 'running' | 'confirming' | 'cancelling' | 'applying'
  manual: boolean
  prompt: { kind: PromptKind; findings: { kind: string; location: string; parts: { text: string; matched: boolean }[] }[] } | null
}

export const harnessNames = { codex: 'Codex', claude: 'Claude Code' }
export const preferences = () => invoke<Preferences>('ai_preferences')
export const saveSettings = (settings: Settings) => invoke<void>('save_ai_settings', { settings })
export const openHarness = (path: string) => invoke<void>('open_worktree_harness', { path })
export const jobs = () => invoke<Job[]>('ai_jobs')
export const cancelJob = (id: number) => invoke<void>('cancel_ai_job', { id })

export function regenerateMessage(root: string, branch: string, oid: string, signal: AbortSignal) {
  let id: number | undefined
  const cancel = () => {
    if (id !== undefined) void cancelJob(id).catch(console.error)
  }
  const started = new Channel<number>(jobId => {
    id = jobId
    if (signal.aborted) cancel()
  })
  signal.addEventListener('abort', cancel, { once: true })
  return invoke<Draft | null>('regenerate_message', { root, branch, oid, started })
    .finally(() => signal.removeEventListener('abort', cancel))
}

export const answerPrompt = (id: number, kind: PromptKind, decision: Decision) =>
  invoke<void>('answer_ai_prompt', { id, kind, decision })
export const forgetRepository = (common: string) => invoke<void>('forget_ai_repository', { common })
