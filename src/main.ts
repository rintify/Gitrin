import { mount } from 'svelte'
import App from './App.svelte'
import AiStatus from './lib/ai/AiStatus.svelte'
import AiSettings from './lib/ai/AiSettings.svelte'
import HistorySearch from './lib/history/HistorySearch.svelte'
import IdeSettings from './lib/ide/IdeSettings.svelte'
import type { Search } from './lib/api'
import { motionDuration } from './lib/ui/motion'
import { installTooltips } from './lib/ui/tooltip'
import './style.css'

const implicitSubmitInputs = new Set([
  'text', 'search', 'tel', 'url', 'email', 'password', 'date', 'month', 'week', 'time', 'datetime-local', 'number',
])

document.addEventListener('keydown', event => {
  if (event.key !== 'Enter' || event.isComposing || event.keyCode === 229 ||
      event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return
  const input = event.target
  if (input instanceof HTMLInputElement && input.form && implicitSubmitInputs.has(input.type)) {
    event.preventDefault()
  }
})

document.documentElement.style.setProperty('--motion-duration', motionDuration + 'ms')
installTooltips()
const target = document.getElementById('app')!
const page = new URLSearchParams(location.search)
if (page.has('ai-settings')) {
  mount(AiSettings, { target })
} else if (page.has('ai-status')) {
  mount(AiStatus, { target })
} else if (page.has('ide-settings')) {
  mount(IdeSettings, { target })
} else if (page.has('history-search')) {
  const initial = (window as Window & { __GITRIN_HISTORY_SEARCH__?: Search }).__GITRIN_HISTORY_SEARCH__
  mount(HistorySearch, { target, props: { initial: initial ?? { kind: 'text', query: '' } } })
} else {
  mount(App, { target })
}
