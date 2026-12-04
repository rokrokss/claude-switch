import '@testing-library/jest-dom/vitest'

import { Storage } from 'happy-dom'

// Node 25+ has its own localStorage and sessionStorage globals, undefined
// unless node runs with --localstorage-file, and vitest keeps them over
// happy-dom's. Put happy-dom's in place of any that are missing.
for (const name of ['localStorage', 'sessionStorage'] as const) {
  if (globalThis[name] === undefined) {
    Object.defineProperty(globalThis, name, { value: new Storage(), configurable: true, writable: true })
  }
}

// The app's primary platform is macOS. Pin happy-dom's userAgent so
// shortcut chips render the Mac symbol form (⌘, ⌥, ⌫) in component
// tests. Individual tests can override via Object.defineProperty.
Object.defineProperty(globalThis.navigator, 'userAgent', {
  value: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) AppleWebKit/605.1.15',
  configurable: true,
})
