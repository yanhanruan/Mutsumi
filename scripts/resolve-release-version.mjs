#!/usr/bin/env node
/**
 * Resolve the single version a staging run builds, names and verifies.
 *
 * - No override: the committed `src-tauri/tauri.conf.json` version.
 * - Override: plain `X.Y.Z` only — no `v` prefix, prerelease or build suffix,
 *   no leading zeros, and each part at most 65535 so it stays valid for the
 *   Windows NSIS version resource and macOS bundle versions.
 *
 * CLI (used by staging-release.yml):
 *   RELEASE_VERSION_OVERRIDE='1.6.0' node scripts/resolve-release-version.mjs \
 *     [--config-out <path>]
 * The override arrives through the environment, never interpolated into a
 * shell command. Prints `version=X.Y.Z` (also appended to $GITHUB_OUTPUT when
 * set) and, with --config-out, writes a Tauri config overlay {"version": ...}
 * for `tauri build --config`.
 */

import { readFileSync, writeFileSync, appendFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

export class ReleaseVersionError extends Error {
  constructor(message) {
    super(message)
    this.name = 'ReleaseVersionError'
  }
}

const PART = '(0|[1-9][0-9]{0,4})'
const PLAIN_VERSION = new RegExp(`^${PART}\\.${PART}\\.${PART}$`)
const MAX_PART = 65535

/** Validate one plain `X.Y.Z` version; `label` names it in errors. */
export function parseReleaseVersion(value, label = 'version') {
  if (typeof value !== 'string') {
    throw new ReleaseVersionError(`${label} must be a string`)
  }
  const match = PLAIN_VERSION.exec(value)
  if (!match) {
    throw new ReleaseVersionError(
      `${label} "${value}" must be plain X.Y.Z digits (no "v" prefix, suffix, spaces or leading zeros)`,
    )
  }
  if (match.slice(1).some((part) => Number(part) > MAX_PART)) {
    throw new ReleaseVersionError(`${label} "${value}" has a part above ${MAX_PART}`)
  }
  return value
}

/**
 * The effective version: the override when one was given (an empty string
 * means none), otherwise the committed version. Both are validated.
 */
export function resolveReleaseVersion({ override, committed }) {
  if (override === undefined || override === null || override === '') {
    return { version: parseReleaseVersion(committed, 'committed version'), source: 'committed' }
  }
  return { version: parseReleaseVersion(override, 'version override'), source: 'override' }
}

function parseArgs(argv) {
  const options = {}
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index]
    if (arg !== '--config-out') throw new ReleaseVersionError(`unknown argument: "${arg}"`)
    const value = argv[index + 1]
    if (!value || value.startsWith('--')) throw new ReleaseVersionError('--config-out requires a path')
    if (options.configOut) throw new ReleaseVersionError('duplicate argument: "--config-out"')
    options.configOut = value
    index += 1
  }
  return options
}

function main() {
  try {
    const { configOut } = parseArgs(process.argv.slice(2))
    const configUrl = new URL('../src-tauri/tauri.conf.json', import.meta.url)
    const committed = JSON.parse(readFileSync(configUrl, 'utf8')).version
    const { version, source } = resolveReleaseVersion({
      override: process.env.RELEASE_VERSION_OVERRIDE,
      committed,
    })
    if (configOut) writeFileSync(configOut, `${JSON.stringify({ version })}\n`)
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `version=${version}\n`)
    console.log(`version=${version}`)
    console.error(`version source: ${source}`)
  } catch (error) {
    if (error instanceof ReleaseVersionError) {
      console.error(`::error::${error.message}`)
      process.exit(1)
    }
    throw error
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main()
