import assert from 'node:assert/strict'
import { test } from 'node:test'
import { githubAuthorAvatar, githubProfileAvatar } from './githubAvatar.ts'

test('author and profile data reuse the same small image URL for the same GitHub ID', () => {
  const avatar = 'https://avatars.githubusercontent.com/u/1234?s=48&v=4'
  assert.equal(githubAuthorAvatar('Author <1234+example@users.noreply.github.com>'), avatar)
  assert.equal(githubProfileAvatar('https://avatars.githubusercontent.com/u/1234?v=4&s=96'), avatar)
  assert.equal(githubAuthorAvatar('Bot <1234+example[bot]@users.noreply.github.com>'), avatar)
  assert.equal(githubAuthorAvatar('Author <Example@users.noreply.github.com>'),
    'https://avatars.githubusercontent.com/example?s=48&v=4')
})

test('unsupported addresses and image URLs fall back to initials', () => {
  assert.equal(githubAuthorAvatar('Author <1234+example@example.test>'), undefined)
  assert.equal(githubAuthorAvatar('Author <../example@users.noreply.github.com>'), undefined)
  assert.equal(githubProfileAvatar('https://avatars.githubusercontent.com.example.test/u/1234'), undefined)
  assert.equal(githubProfileAvatar('https://avatars.githubusercontent.com/other?path=/u/1234'), undefined)
})
