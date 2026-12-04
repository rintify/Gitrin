import assert from 'node:assert/strict'
import test from 'node:test'
import { pendingUnavailable, reasonOf, unavailable } from './unavailable.ts'

test('the first applicable reason wins', () => {
  assert.equal(reasonOf(false, undefined, '', 'second', 'third'), 'second')
  assert.equal(reasonOf(false, null, 0), undefined)
})

test('a natively disabled control carries its reason', () => {
  assert.deepEqual(unavailable(false, '処理中です'), { disabled: true, 'data-disabled-reason': '処理中です' })
  assert.deepEqual(unavailable(false), { disabled: false, 'data-disabled-reason': undefined })
})

test('a waiting control stays focusable and explains the wait', () => {
  assert.deepEqual(pendingUnavailable('反映中です'), { 'aria-disabled': true, 'data-disabled-reason': '反映中です' })
  assert.deepEqual(pendingUnavailable(false), { 'aria-disabled': undefined, 'data-disabled-reason': undefined })
})
