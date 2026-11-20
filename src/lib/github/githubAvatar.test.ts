import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { githubNoreplyAvatar } from './githubAvatar.ts'

test('local commits can display an avatar using the GitHub noreply author', () => {
  assert.equal(githubNoreplyAvatar('作者 <1234+sample@users.noreply.github.com>'),
    'https://avatars.githubusercontent.com/u/1234?s=48&v=4')
  assert.equal(githubNoreplyAvatar('Older author <Old-Name@users.noreply.github.com>'),
    'https://avatars.githubusercontent.com/old-name?s=48&v=4')
  assert.equal(githubNoreplyAvatar('Bot <5678+sample[bot]@users.noreply.github.com>'),
    'https://avatars.githubusercontent.com/u/5678?s=48&v=4')
})

test('ordinary and misleading author addresses keep the local fallback', () => {
  assert.equal(githubNoreplyAvatar('User <1234+sample@example.com>'), undefined)
  assert.equal(githubNoreplyAvatar('User <sample@users.noreply.github.com.example.com>'), undefined)
  assert.equal(githubNoreplyAvatar('User <../sample@users.noreply.github.com>'), undefined)
})
