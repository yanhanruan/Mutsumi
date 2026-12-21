import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

import {
  parseReleaseVersion,
  ReleaseVersionError,
  resolveReleaseVersion,
} from './resolve-release-version.mjs'

const script = fileURLToPath(new URL('./resolve-release-version.mjs', import.meta.url))
const committed = JSON.parse(readFileSync(
  new URL('../src-tauri/tauri.conf.json', import.meta.url),
  'utf8',
)).version

function runCli({ override, args = [] } = {}) {
  const env = { ...process.env }
  delete env.GITHUB_OUTPUT
  if (override === undefined) delete env.RELEASE_VERSION_OVERRIDE
  else env.RELEASE_VERSION_OVERRIDE = override
  return spawnSync(process.execPath, [script, ...args], { encoding: 'utf8', env })
}

test('uses the committed version when no override is given', () => {
  for (const override of [undefined, null, '']) {
    assert.deepEqual(
      resolveReleaseVersion({ override, committed: '1.5.3' }),
      { version: '1.5.3', source: 'committed' },
    )
  }
})

test('accepts a plain X.Y.Z override', () => {
  assert.deepEqual(
    resolveReleaseVersion({ override: '1.6.0', committed: '1.5.3' }),
    { version: '1.6.0', source: 'override' },
  )
  assert.equal(parseReleaseVersion('0.0.0'), '0.0.0')
  assert.equal(parseReleaseVersion('65535.65535.65535'), '65535.65535.65535')
})

test('rejects overrides that would not be a valid installer version', () => {
  const invalid = [
    'v1.6.0',          // tag-style prefix
    '1.6.0-staging.1', // prerelease suffix
    '1.6.0+build.5',   // build metadata
    '1.6',             // too few parts
    '1.6.0.1',         // too many parts
    ' 1.6.0',          // leading space
    '1.6.0 ',          // trailing space
    '1.06.0',          // leading zero
    '65536.0.0',       // above the 16-bit version word
    '1.6.0;rm -rf ~',  // shell metacharacters
    '$(id)',
    '1.6.0\n2.0.0',
    ' ',
  ]
  for (const override of invalid) {
    assert.throws(
      () => resolveReleaseVersion({ override, committed: '1.5.3' }),
      ReleaseVersionError,
      JSON.stringify(override),
    )
  }
})

test('also validates the committed version', () => {
  assert.throws(
    () => resolveReleaseVersion({ override: '', committed: '1.6.0-beta' }),
    /committed version "1\.6\.0-beta"/,
  )
  assert.throws(() => resolveReleaseVersion({ committed: undefined }), ReleaseVersionError)
})

test('CLI prints the committed version and writes the config overlay', () => {
  const dir = mkdtempSync(join(tmpdir(), 'resolve-version-'))
  try {
    const configOut = join(dir, 'version.conf.json')
    const result = runCli({ args: ['--config-out', configOut] })
    assert.equal(result.status, 0, result.stderr)
    assert.equal(result.stdout, `version=${committed}\n`)
    assert.deepEqual(JSON.parse(readFileSync(configOut, 'utf8')), { version: committed })
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('CLI takes the override from the environment and fails closed on bad input', () => {
  const ok = runCli({ override: '9.9.9' })
  assert.equal(ok.status, 0, ok.stderr)
  assert.equal(ok.stdout, 'version=9.9.9\n')
  assert.match(ok.stderr, /version source: override/)

  const bad = runCli({ override: 'v9.9.9' })
  assert.equal(bad.status, 1)
  assert.equal(bad.stdout, '')
  assert.match(bad.stderr, /::error::version override "v9\.9\.9"/)

  const typo = runCli({ args: ['--config', 'x'] })
  assert.equal(typo.status, 1)
  assert.match(typo.stderr, /unknown argument/)
})
