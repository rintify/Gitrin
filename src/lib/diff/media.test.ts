import assert from 'node:assert/strict'
import test from 'node:test'
import { byteSize, duration, mediaPreview, mediaType } from './media.ts'

test('media type is chosen by file extension', () => {
  assert.equal(mediaType('assets/Logo.PNG')?.mime, 'image/png')
  assert.equal(mediaType('icon.svg')?.kind, 'image')
  assert.equal(mediaType('sound/hit.mp3')?.kind, 'audio')
  assert.equal(mediaType('dir.png/readme'), undefined)
  assert.equal(mediaType('.png'), undefined)
  assert.equal(mediaType('main.rs'), undefined)
})

test('preview is offered only for media files', () => {
  const load = async () => null
  assert.equal(mediaPreview('a.txt', load), undefined)
  assert.equal(mediaPreview('a.wav', load)?.type.kind, 'audio')
})

test('sizes and durations are short labels', () => {
  assert.equal(byteSize(512), '512 B')
  assert.equal(byteSize(1536), '1.5 KB')
  assert.equal(byteSize(50 * 1024 * 1024), '50 MB')
  assert.equal(duration(65.25), '1:05.3')
  assert.equal(duration(Infinity), '')
})
