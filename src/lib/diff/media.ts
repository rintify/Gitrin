export type MediaKind = 'image' | 'audio'
export interface MediaType { kind: MediaKind; mime: string }

/** Loads one side of a change: false for before, true for after. Null means the file is absent there. */
export type MediaLoader = (after: boolean) => Promise<Uint8Array | null>

/** A before/after preview of a media file. `version` changes when the files must be read again. */
export interface MediaPreview { type: MediaType; load: MediaLoader; version: unknown }

// Formats the macOS WebView can show without plugins.
const mediaTypes: Record<string, MediaType> = {
  png: { kind: 'image', mime: 'image/png' },
  apng: { kind: 'image', mime: 'image/apng' },
  jpg: { kind: 'image', mime: 'image/jpeg' },
  jpeg: { kind: 'image', mime: 'image/jpeg' },
  gif: { kind: 'image', mime: 'image/gif' },
  webp: { kind: 'image', mime: 'image/webp' },
  avif: { kind: 'image', mime: 'image/avif' },
  bmp: { kind: 'image', mime: 'image/bmp' },
  ico: { kind: 'image', mime: 'image/x-icon' },
  cur: { kind: 'image', mime: 'image/x-icon' },
  svg: { kind: 'image', mime: 'image/svg+xml' },
  tif: { kind: 'image', mime: 'image/tiff' },
  tiff: { kind: 'image', mime: 'image/tiff' },
  heic: { kind: 'image', mime: 'image/heic' },
  heif: { kind: 'image', mime: 'image/heif' },
  mp3: { kind: 'audio', mime: 'audio/mpeg' },
  wav: { kind: 'audio', mime: 'audio/wav' },
  m4a: { kind: 'audio', mime: 'audio/mp4' },
  aac: { kind: 'audio', mime: 'audio/aac' },
  flac: { kind: 'audio', mime: 'audio/flac' },
  ogg: { kind: 'audio', mime: 'audio/ogg' },
  oga: { kind: 'audio', mime: 'audio/ogg' },
  opus: { kind: 'audio', mime: 'audio/ogg' },
  aif: { kind: 'audio', mime: 'audio/aiff' },
  aiff: { kind: 'audio', mime: 'audio/aiff' },
  caf: { kind: 'audio', mime: 'audio/x-caf' },
}

export function mediaType(path: string): MediaType | undefined {
  const name = path.slice(path.lastIndexOf('/') + 1)
  const dot = name.lastIndexOf('.')
  return dot > 0 ? mediaTypes[name.slice(dot + 1).toLowerCase()] : undefined
}

export function mediaPreview(path: string, load: MediaLoader, version: unknown = null): MediaPreview | undefined {
  const type = mediaType(path)
  return type && { type, load, version }
}

export function byteSize(bytes: number) {
  if (bytes < 1024) return bytes + ' B'
  const units = ['KB', 'MB', 'GB']
  let value = bytes / 1024
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit++
  }
  return (value < 10 ? value.toFixed(1) : Math.round(value)) + ' ' + units[unit]
}

export function duration(seconds: number) {
  if (!Number.isFinite(seconds)) return ''
  const total = Math.round(seconds * 10) / 10
  const minutes = Math.floor(total / 60)
  const rest = total - minutes * 60
  return minutes + ':' + rest.toFixed(1).padStart(4, '0')
}
