import type { Branch } from './api'

export function remoteTipKey(branches: Branch[]) {
  return branches.filter(branch => branch.remote).map(branch => branch.reference + ' ' + branch.oid).join('\n')
}
