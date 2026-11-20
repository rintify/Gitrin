import type { Change } from '../api'

export function sameChangePath(left: string, right: string) {
  return left === right || left + '/' === right || left === right + '/'
}

export function changeInDirectory(file: Change, directory: string, checkOldPath: boolean) {
  return file.path.startsWith(directory) &&
    (!checkOldPath || !file.oldPath || file.oldPath.startsWith(directory))
}
