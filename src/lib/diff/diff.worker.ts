import { diffModel, type DiffRequest, type DiffResponse } from './diffModel'

let current = 0
let model: ReturnType<typeof diffModel> | undefined
const send = (response: DiffResponse) => self.postMessage(response)

self.onmessage = ({ data }: MessageEvent<DiffRequest>) => {
  const { id } = data
  if (data.kind === 'prepare') {
    const anchor = current === data.previous ? model?.anchor(data.top) : undefined
    const next = diffModel(data.input)
    const top = Math.max(0, Math.min(anchor ? next.indexOf(anchor) : data.top, next.summary.total - data.visible))
    current = id
    model = next
    send({ kind: 'ready', id, summary: next.summary, top, previousTop: data.top, slice: next.slice(top, data.visible) })
  } else if (model && current === id) {
    if (data.kind === 'view') {
      send({ kind: 'view', id, slice: model.slice(data.top, data.visible) })
    } else {
      const action = model.checks.get(data.key)
      if (action) send({ kind: 'hunk', id, action })
    }
  }
}
