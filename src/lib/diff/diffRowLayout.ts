export function diffRowLayout(total: number, rowHeight: number) {
  const extras = new Map<number, number>()
  // A sparse Fenwick tree tracks only the extra height of measured rows.
  const sums = new Map<number, number>()

  function measure(index: number, height: number) {
    const extra = height - rowHeight
    const delta = extra - (extras.get(index) ?? 0)
    if (!delta) return false
    if (extra) extras.set(index, extra)
    else extras.delete(index)
    for (let i = index + 1; i <= total; i += i & -i) {
      const sum = (sums.get(i) ?? 0) + delta
      if (sum) sums.set(i, sum)
      else sums.delete(i)
    }
    return true
  }

  function offsetAt(index: number) {
    let offset = index * rowHeight
    for (let i = index; i > 0; i -= i & -i) offset += sums.get(i) ?? 0
    return offset
  }

  function rowAt(offset: number) {
    let index = 0
    let height = 0
    for (let step = 2 ** Math.floor(Math.log2(total)); step >= 1; step /= 2) {
      const end = index + step
      if (end > total) continue
      const next = height + step * rowHeight + (sums.get(end) ?? 0)
      if (next <= offset) {
        height = next
        index = end
      }
    }
    return Math.min(index, Math.max(0, total - 1))
  }

  function heightAt(index: number) { return rowHeight + (extras.get(index) ?? 0) }

  return { measure, offsetAt, rowAt, heightAt }
}
