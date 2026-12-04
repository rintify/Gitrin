export class MinHeap<T> {
  private readonly values: T[] = []
  private readonly priority: (item: T) => number

  constructor(priority: (item: T) => number) {
    this.priority = priority
  }

  peek() { return this.values[0] }

  push(item: T) {
    const values = this.values
    let index = values.length
    values.push(item)
    while (index > 0) {
      const parent = (index - 1) >>> 1
      if (this.priority(values[parent]) <= this.priority(item)) break
      values[index] = values[parent]
      index = parent
    }
    values[index] = item
  }

  pop() {
    const values = this.values
    const first = values[0]
    const last = values.pop()
    if (last === undefined || !values.length) return first
    let index = 0
    while (index * 2 + 1 < values.length) {
      let next = index * 2 + 1
      if (next + 1 < values.length && this.priority(values[next + 1]) < this.priority(values[next])) next++
      if (this.priority(values[next]) >= this.priority(last)) break
      values[index] = values[next]
      index = next
    }
    values[index] = last
    return first
  }
}
