import { invoke } from '@tauri-apps/api/core'

type Editor = string | { application: string }

interface Preferences {
  editor: Editor | null
  editors: { value: string; label: string }[]
}

export const preferences = () => invoke<Preferences>('ide_preferences')
export const pickApplication = () => invoke<string | null>('pick_ide_application')
export const saveSettings = (editor: Editor | null) => invoke<void>('save_ide_settings', { editor })
export const openWorktree = (path: string) => invoke<void>('open_worktree_ide', { path })
