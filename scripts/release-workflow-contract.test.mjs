import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const root = new URL('../', import.meta.url)
const production = readFileSync(new URL('.github/workflows/release.yml', root), 'utf8')
const staging = readFileSync(new URL('.github/workflows/staging-release.yml', root), 'utf8')
const readiness = readFileSync(
  new URL('.github/workflows/release-credential-readiness.yml', root),
  'utf8',
)
const desktop = readFileSync(new URL('.github/workflows/desktop-ci.yml', root), 'utf8')
const secretPreflight = readFileSync(new URL('scripts/verify-release-secrets.sh', root), 'utf8')
const setupSigning = readFileSync(new URL('scripts/setup-macos-signing.sh', root), 'utf8')
const cleanupSigning = readFileSync(new URL('scripts/cleanup-macos-signing.sh', root), 'utf8')
const updaterReadiness = readFileSync(
  new URL('scripts/verify-updater-signing-key.sh', root),
  'utf8',
)
const macosReadiness = readFileSync(
  new URL('scripts/verify-macos-release-credentials.sh', root),
  'utf8',
)

function occurrences(text, value) {
  return text.split(value).length - 1
}

function job(workflow, name, nextName) {
  const start = workflow.indexOf(`\n  ${name}:\n`)
  assert.notEqual(start, -1, `job ${name} must exist`)
  const end = nextName ? workflow.indexOf(`\n  ${nextName}:\n`, start + 1) : workflow.length
  assert.notEqual(end, -1, `job ${nextName} must exist after ${name}`)
  return workflow.slice(start, end)
}

/** The step blocks of one job, in order (each starts at "      - "). */
function steps(jobText) {
  return jobText.split(/\n(?=      - )/).slice(1)
}

const DEVELOPER_ID_IF = /\n        if: env\.MACOS_SIGNING == 'developer-id'\n/
const ADHOC_IF = /\n        if: env\.MACOS_SIGNING == 'adhoc'\n/
const APPLE_SECRETS = [
  'APPLE_CERTIFICATE',
  'APPLE_CERTIFICATE_PASSWORD',
  'KEYCHAIN_PASSWORD',
  'APPLE_API_ISSUER',
  'APPLE_API_KEY',
  'APPLE_API_KEY_BASE64',
]

function developerIdSteps(macos) {
  return steps(macos).filter((step) => DEVELOPER_ID_IF.test(step))
}

function adhocSteps(macos) {
  return steps(macos).filter((step) => ADHOC_IF.test(step))
}

test('uses tauri-action v1 and its current updater input in both release workflows', () => {
  for (const workflow of [production, staging]) {
    // Windows, plus one macOS build per signing mode (only one runs).
    assert.equal(occurrences(workflow, 'tauri-apps/tauri-action@v1'), 3)
    assert.equal(occurrences(workflow, 'uploadUpdaterJson: true'), 3)
    assert.doesNotMatch(workflow, /tauri-action@v0|includeUpdaterJson/)
  }
})

test('serializes release creation, macOS upload and final cross-platform verification', () => {
  for (const workflow of [production, staging]) {
    const windows = job(workflow, 'windows', 'macos')
    const macos = job(workflow, 'macos', 'verify')
    const verify = job(workflow, 'verify')

    assert.match(windows, /needs: preflight/)
    assert.match(windows, /release_id: \$\{\{ steps\.tauri\.outputs\.releaseId \}\}/)
    assert.match(macos, /needs: \[preflight, windows\]/)
    assert.match(macos, /releaseId: \$\{\{ needs\.windows\.outputs\.release_id \}\}/)
    assert.match(macos, /releaseBody:/)
    assert.match(verify, /needs: \[windows, macos\]/)
    assert.match(verify, /--require-macos-universal/)
    const normalizeIndex = verify.indexOf('node scripts/normalize-release-manifest.mjs')
    const verifyIndex = verify.indexOf('node scripts/verify-release-assets.mjs')
    assert.ok(normalizeIndex !== -1 && verifyIndex > normalizeIndex)
    assert.match(verify, /--release-id "\$\{\{ needs\.windows\.outputs\.release_id \}\}"/)
    assert.match(verify, /--channel (?:production|staging)/)
  }
})

test('runs Rust tests on both platforms before a signed release can complete', () => {
  for (const workflow of [production, staging]) {
    const windows = job(workflow, 'windows', 'macos')
    const macos = job(workflow, 'macos', 'verify')

    assert.match(windows, /cargo test --manifest-path src-tauri\/Cargo\.toml/)
    assert.match(macos, /cargo test --manifest-path src-tauri\/Cargo\.toml/)
  }
})

test('keeps credential readiness manual, read-only and isolated from release mutation', () => {
  assert.match(readiness, /\non:\n  workflow_dispatch:\n/)
  assert.match(readiness, /permissions:\n  contents: read/)
  assert.doesNotMatch(
    readiness,
    /contents: write|tauri-action|gh release|gh api|git push|notarytool submit|upload-artifact/,
  )

  const preflight = job(readiness, 'preflight', 'macos')
  const macos = job(readiness, 'macos')
  assert.match(preflight, /bash scripts\/verify-release-secrets\.sh/)
  assert.match(macos, /needs: preflight/)
  assert.match(macos, /bash scripts\/verify-updater-signing-key\.sh/)
  assert.match(macos, /bash scripts\/setup-macos-signing\.sh/)
  assert.match(macos, /bash scripts\/verify-macos-release-credentials\.sh/)
  assert.match(macos, /if: always\(\)[\s\S]*bash scripts\/cleanup-macos-signing\.sh/)
})

test('proves updater, Developer ID and notary credentials using disposable probes', () => {
  assert.match(updaterReadiness, /set -euo pipefail/)
  assert.match(updaterReadiness, /npx --no-install tauri signer sign/)
  assert.match(updaterReadiness, /node scripts\/verify-updater-signature\.mjs/)
  assert.match(updaterReadiness, /trap cleanup EXIT/)
  assert.doesNotMatch(updaterReadiness, /echo "\$TAURI_|set -x/)

  assert.match(macosReadiness, /codesign[\s\S]*--options runtime[\s\S]*--timestamp/)
  assert.match(macosReadiness, /notarytool history/)
  assert.match(macosReadiness, /trap cleanup EXIT/)
  assert.doesNotMatch(macosReadiness, /notarytool submit|echo "\$APPLE_|set -x/)
})

test('runs a native Intel macOS build and lifecycle gate without release credentials', () => {
  const intel = job(desktop, 'intel-native')

  assert.match(intel, /runs-on: macos-15-intel/)
  assert.match(intel, /test "\$\(uname -m\)" = "x86_64"/)
  assert.match(
    intel,
    /rustc -vV > "\$RUNNER_TEMP\/rustc-version\.txt"\n\s+grep -Fx 'host: x86_64-apple-darwin' "\$RUNNER_TEMP\/rustc-version\.txt"/,
  )
  assert.doesNotMatch(intel, /rustc -vV\s*\|\s*grep\b/)
  assert.match(intel, /cargo test --manifest-path src-tauri\/Cargo\.toml/)
  assert.match(intel, /--target x86_64-apple-darwin --bundles app --ci --no-sign/)
  assert.match(intel, /test:macos-lifecycle-smoke/)
  assert.match(intel, /--arch x86_64/)
  assert.match(intel, /--initial-launch finder/)
  assert.doesNotMatch(intel, /secrets\.|APPLE_|TAURI_SIGNING_PRIVATE_KEY|upload-artifact/)
})

test('runs Finder-launched lifecycle smoke on both native macOS architectures', () => {
  const universal = job(desktop, 'universal-bundle', 'intel-native')
  const intel = job(desktop, 'intel-native')

  assert.match(universal, /test:macos-lifecycle-smoke/)
  assert.match(universal, /--arch arm64/)
  assert.match(universal, /--initial-launch finder/)
  assert.match(intel, /--arch x86_64/)
  assert.match(intel, /--initial-launch finder/)
})

test('desktop CI ad-hoc signs the universal bundle without any release secret', () => {
  const universal = job(desktop, 'universal-bundle', 'intel-native')
  const ciConfig = JSON.parse(readFileSync(new URL('src-tauri/tauri.ci.conf.json', root), 'utf8'))
  const macosConfig = JSON.parse(readFileSync(new URL('src-tauri/tauri.macos.conf.json', root), 'utf8'))

  // `--no-sign` skips the ad-hoc code signature too (Tauri CLI 2.11.2), so the
  // CI overlay disables the updater artifacts that would need the private key.
  assert.doesNotMatch(universal, /--no-sign/)
  assert.match(universal, /--config src-tauri\/tauri\.ci\.conf\.json/)
  assert.deepEqual(ciConfig, { bundle: { createUpdaterArtifacts: false } })
  assert.equal(macosConfig.bundle.macOS.signingIdentity, '-')
  assert.equal(macosConfig.bundle.macOS.hardenedRuntime, true)
  assert.match(universal, /--mode adhoc/)
  assert.match(universal, /--expected-identifier io\.github\.yanhanruan\.mutsumi/)
  assert.doesNotMatch(universal, /secrets\.|APPLE_|TAURI_SIGNING_PRIVATE_KEY/)
})

test('checks every required release secret before a workflow can mutate a release', () => {
  for (const workflow of [production, staging]) {
    const preflight = job(workflow, 'preflight', 'windows')
    const windows = job(workflow, 'windows', 'macos')

    assert.match(preflight, /bash scripts\/verify-release-secrets\.sh/)
    assert.match(windows, /needs: preflight/)
    assert.doesNotMatch(preflight, /tauri-action|gh release delete|git push/)
  }

  for (const secret of ['TAURI_SIGNING_PRIVATE_KEY', ...APPLE_SECRETS]) {
    assert.match(secretPreflight, new RegExp(`\\n  ${secret}\\n`))
  }
  assert.match(secretPreflight, /base64 --decode/)
  assert.match(secretPreflight, /BEGIN PRIVATE KEY/)
  assert.match(secretPreflight, /\[0-9A-Fa-f\]\{8\}.*\[0-9A-Fa-f\]\{12\}/)
  assert.doesNotMatch(secretPreflight, /echo "\$APPLE_|set -x/)
})

test('preserves updater notes when the macOS action rewrites the merged manifest', () => {
  const productionMacos = job(production, 'macos', 'verify')
  const stagingMacos = job(staging, 'macos', 'verify')

  assert.match(productionMacos, /fetch-depth: 0/)
  assert.match(productionMacos, /docs\/release-notes\/\$\{GITHUB_REF_NAME\}\.md/)
  assert.match(productionMacos, /releaseBody: \$\{\{ steps\.notes\.outputs\.notes \}\}/)
  assert.match(stagingMacos, /Version: v\$\{\{ needs\.windows\.outputs\.version \}\}/)
  assert.match(stagingMacos, /Source: `\$\{\{ github\.ref_name \}\}` @ \$\{\{ github\.sha \}\}/)
})

test('recomposes the production release body without duplicating changelog on reruns', () => {
  const verify = job(production, 'verify')

  assert.match(verify, /docs\/release-notes\/\$\{GITHUB_REF_NAME\}\.md/)
  assert.match(verify, /cat "\$notes_file" > body\.md/)
  assert.match(verify, /cat generated-notes\.md >> body\.md/)
  assert.doesNotMatch(verify, /--jq \.body > body\.md/)
})

test('builds one universal macOS bundle per signing mode behind its exact bundle gate', () => {
  for (const workflow of [production, staging]) {
    const macos = job(workflow, 'macos', 'verify')
    const developerId = developerIdSteps(macos).join('\n')
    const adhoc = adhocSteps(macos)

    assert.match(macos, /targets: aarch64-apple-darwin,x86_64-apple-darwin/)
    assert.match(developerId, /bash scripts\/setup-macos-signing\.sh/)
    assert.match(developerId, /--mode signed/)
    assert.match(macos, /if: always\(\)[\s\S]*bash scripts\/cleanup-macos-signing\.sh/)

    assert.equal(adhoc.length, 2, 'ad-hoc mode builds once and verifies once')
    const [adhocBuild, adhocVerify] = adhoc
    assert.match(adhocBuild, /uses: tauri-apps\/tauri-action@v1/)
    assert.match(adhocBuild, /--target universal-apple-darwin/)
    assert.match(adhocVerify, /--mode adhoc/)

    for (const step of [...developerIdSteps(macos), adhocVerify]) {
      if (!/verify-macos-bundle\.mjs/.test(step)) continue
      assert.match(step, /--expected-identifier io\.github\.yanhanruan\.mutsumi/)
      assert.match(step, /--expected-minimum-system-version 13\.0/)
    }
  }
})

test('runs every Apple-credentialed step only in developer-id mode', () => {
  for (const workflow of [production, staging]) {
    const macos = job(workflow, 'macos', 'verify')
    for (const step of steps(macos)) {
      const touchesApple = /APPLE_|setup-macos-signing|finalize-macos-dmg|--mode signed/.test(step)
      if (touchesApple) {
        assert.match(step, DEVELOPER_ID_IF, `Apple step must be developer-id only:\n${step}`)
      }
    }
    for (const step of adhocSteps(macos)) {
      assert.doesNotMatch(step, /APPLE_|secrets\.APPLE|setup-macos-signing|finalize-macos-dmg|notarize/)
    }
  }
})

test('resolves the macOS signing mode once in preflight and fails closed on unknown values', () => {
  for (const workflow of [production, staging]) {
    const preflight = job(workflow, 'preflight', 'windows')
    const macos = job(workflow, 'macos', 'verify')

    assert.match(preflight, /macos_signing: \$\{\{ steps\.secrets\.outputs\.macos_signing \}\}/)
    assert.match(preflight, /id: secrets[\s\S]*MACOS_SIGNING: \$\{\{ vars\.MACOS_SIGNING \}\}[\s\S]*bash scripts\/verify-release-secrets\.sh/)
    assert.match(macos, /\n    env:\n      MACOS_SIGNING: \$\{\{ needs\.preflight\.outputs\.macos_signing \}\}\n/)
    assert.match(macos, /case "\$MACOS_SIGNING" in\n\s+adhoc \| developer-id\)[\s\S]*exit 1/)
    // Exact matches only: no "!=" fallback that would build ad-hoc by accident.
    assert.doesNotMatch(macos, /MACOS_SIGNING != /)
  }

  // Credential readiness proves Developer ID readiness only, so it pins the
  // mode and keeps every Apple secret required.
  assert.match(job(readiness, 'preflight', 'macos'), /MACOS_SIGNING: developer-id\n/)
})

function assertDeveloperIdDmgOrder(developerId) {
  const build = developerId.indexOf('uses: tauri-apps/tauri-action@v1')
  const notarize = developerId.indexOf('node scripts/finalize-macos-dmg.mjs notarize')
  const verify = developerId.indexOf('node scripts/verify-macos-bundle.mjs')
  const upload = developerId.indexOf('node scripts/finalize-macos-dmg.mjs upload')
  assert.ok(build !== -1 && notarize > build && verify > notarize && upload > verify,
    'must build, notarize/staple DMG, verify signed bundle, then upload final DMG')
}

function assertDmgFinalizationOrder(macos) {
  assertDeveloperIdDmgOrder(developerIdSteps(macos).join('\n'))
  assert.doesNotMatch(macos, /continue-on-error: true/)
}

test('both workflows finalize and verify the Developer ID DMG before replacing its upload', () => {
  for (const workflow of [production, staging]) {
    const macos = job(workflow, 'macos', 'verify')
    assertDmgFinalizationOrder(macos)
    assert.match(macos, /RELEASE_ID: \$\{\{ needs\.windows\.outputs\.release_id \}\}/)
    assert.match(macos, /--release-id "\$RELEASE_ID"/)
  }
  assert.match(job(production, 'macos', 'verify'), /--tag "\$GITHUB_REF_NAME" --channel production/)
  assert.match(job(staging, 'macos', 'verify'), /--tag staging --channel staging/)
})

test('regression guard rejects missing DMG notarization or upload before signed validation', () => {
  const developerId = developerIdSteps(job(production, 'macos', 'verify')).join('\n')
  assert.throws(() => assertDeveloperIdDmgOrder(developerId.replace(
    'node scripts/finalize-macos-dmg.mjs notarize', 'node scripts/missing-step.mjs',
  )))
  assert.throws(() => assertDeveloperIdDmgOrder(developerId.replace(
    'node scripts/verify-macos-bundle.mjs', 'node scripts/finalize-macos-dmg.mjs upload',
  )))
})

test('keeps Apple credentials out of Windows jobs and preserves channel safety', () => {
  const productionWindows = job(production, 'windows', 'macos')
  const productionMacos = job(production, 'macos', 'verify')
  const stagingWindows = job(staging, 'windows', 'macos')
  const stagingMacos = job(staging, 'macos', 'verify')

  for (const windows of [productionWindows, stagingWindows]) {
    assert.doesNotMatch(windows, /APPLE_CERTIFICATE|APPLE_API_ISSUER|KEYCHAIN_PASSWORD/)
    assert.match(windows, /updaterJsonPreferNsis: true/)
  }
  for (const macos of [productionMacos, stagingMacos]) {
    const developerId = developerIdSteps(macos).join('\n')
    for (const secret of APPLE_SECRETS) {
      assert.match(developerId, new RegExp(`secrets\\.${secret}`))
    }
  }

  // Windows plus both macOS signing-mode builds.
  assert.equal(occurrences(production, 'releaseDraft: true'), 3)
  assert.equal(occurrences(production, 'prerelease: false'), 3)
  assert.equal(occurrences(staging, 'releaseDraft: false'), 3)
  assert.equal(occurrences(staging, 'prerelease: true'), 3)
})

test('resets staging without swallowing deletion failures and verifies tag provenance', () => {
  const stagingWindows = job(staging, 'windows', 'macos')
  const stagingVerify = job(staging, 'verify')

  assert.doesNotMatch(stagingWindows, /gh release delete[^\n]*\|\| true|git push[^\n]*\|\| true/)
  assert.match(stagingWindows, /gh api -X DELETE/)
  assert.match(stagingWindows, /remaining_release=/)
  assert.match(stagingWindows, /remaining_tag=/)
  assert.match(stagingVerify, /git\/ref\/tags\/staging/)
  assert.match(stagingVerify, /tag_sha.*GITHUB_SHA/s)
  assert.ok(
    stagingVerify.indexOf('git/ref/tags/staging') <
      stagingVerify.indexOf('node scripts/normalize-release-manifest.mjs'),
  )
})

test('materializes secrets privately, selects one Developer ID identity and constrains cleanup', () => {
  assert.match(setupSigning, /set -euo pipefail/)
  assert.match(setupSigning, /umask 077/)
  assert.match(setupSigning, /\^\[A-Z0-9\]\{10\}\$/)
  assert.match(setupSigning, /\[0-9A-Fa-f\]\{8\}.*\[0-9A-Fa-f\]\{12\}/)
  assert.match(setupSigning, /security import/)
  assert.match(setupSigning, /security set-key-partition-list/)
  assert.match(setupSigning, /\^Developer ID Application:/)
  assert.match(setupSigning, /identity_count" -ne 1/)
  assert.match(setupSigning, /::add-mask::\$identity/)
  assert.doesNotMatch(setupSigning, /echo "\$APPLE_|set -x/)

  assert.match(cleanupSigning, /"\$runner_temp"\/\*/)
  assert.match(cleanupSigning, /security delete-keychain/)
  assert.match(cleanupSigning, /\/bin\/rm -f -- "\$path"/)
})

test('staging resolves one version and uses it for every build, name and final check', () => {
  const preflight = job(staging, 'preflight', 'windows')
  const windows = job(staging, 'windows', 'macos')
  const macos = job(staging, 'macos', 'verify')
  const verify = job(staging, 'verify')

  assert.match(staging, /\n  workflow_dispatch:\n    inputs:\n      version:\n/)
  // The raw input is read exactly once, through the environment of the
  // preflight resolver, and never interpolated into a shell command.
  assert.equal(occurrences(staging, '${{ inputs.version }}'), 1)
  assert.match(preflight, /RELEASE_VERSION_OVERRIDE: \$\{\{ inputs\.version \}\}\n        run: node scripts\/resolve-release-version\.mjs\n/)
  assert.match(preflight, /version: \$\{\{ steps\.version\.outputs\.version \}\}/)

  assert.match(windows, /version: \$\{\{ steps\.ver\.outputs\.version \}\}/)
  assert.match(windows, /id: ver\n[\s\S]*RELEASE_VERSION_OVERRIDE: \$\{\{ needs\.preflight\.outputs\.version \}\}/)
  assert.match(macos, /RELEASE_VERSION_OVERRIDE: \$\{\{ needs\.windows\.outputs\.version \}\}/)
  for (const jobText of [windows, macos]) {
    assert.match(jobText, /--config-out src-tauri\/tauri\.staging-version\.conf\.json/)
  }
  assert.match(windows, /releaseName: 'Staging v\$\{\{ steps\.ver\.outputs\.version \}\}/)
  assert.match(verify, /--expect-version "\$\{\{ needs\.windows\.outputs\.version \}\}"/)
  // No second, independent version source.
  assert.doesNotMatch(staging, /tauri\.conf\.json'\)\.version/)

  // The version overlay must reach every staging build, and the staging
  // version step must run before the rolling release is reset.
  const builds = [...steps(windows), ...steps(macos)].filter((step) => step.includes('tauri-apps/tauri-action@v1'))
  assert.equal(builds.length, 3)
  for (const build of builds) {
    assert.match(build, /--config src-tauri\/tauri\.staging-version\.conf\.json/)
  }
  assert.ok(windows.indexOf('id: ver') < windows.indexOf('Reset the rolling staging release'))
})

test('staging clients update from the staging channel, production never does', () => {
  const stagingBuilds = steps(staging).filter((step) => step.includes('tauri-apps/tauri-action@v1'))
  assert.equal(stagingBuilds.length, 3)
  for (const build of stagingBuilds) {
    assert.match(build, /--config src-tauri\/tauri\.github-staging\.conf\.json/)
  }
  assert.doesNotMatch(production, /tauri\.github-staging\.conf\.json|tauri\.staging-version\.conf\.json/)

  const stagingConfig = JSON.parse(readFileSync(new URL('src-tauri/tauri.github-staging.conf.json', root), 'utf8'))
  assert.deepEqual(stagingConfig.plugins.updater.endpoints, [
    'https://github.com/yanhanruan/Mutsumi/releases/download/staging/latest.json',
  ])
  assert.match(readFileSync(new URL('.gitignore', root), 'utf8'), /^src-tauri\/tauri\.staging-version\.conf\.json$/m)
})

const preflightScript = fileURLToPath(new URL('scripts/verify-release-secrets.sh', root))

// Structurally valid, obviously fake values: the preflight only checks shape.
const FAKE_DEVELOPER_ID_SECRETS = {
  APPLE_CERTIFICATE: Buffer.from('not a real certificate').toString('base64'),
  APPLE_CERTIFICATE_PASSWORD: 'fake-certificate-password',
  KEYCHAIN_PASSWORD: 'fake-keychain-password',
  APPLE_API_ISSUER: '00000000-0000-4000-8000-000000000000',
  APPLE_API_KEY: 'FAKEKEY123',
  APPLE_API_KEY_BASE64: Buffer.from(
    '-----BEGIN PRIVATE KEY-----\nnot-a-key\n-----END PRIVATE KEY-----\n',
  ).toString('base64'),
}

function runPreflight(env) {
  const dir = mkdtempSync(join(tmpdir(), 'release-preflight-'))
  try {
    const output = join(dir, 'github-output')
    const result = spawnSync('bash', [preflightScript], {
      encoding: 'utf8',
      env: { PATH: process.env.PATH, GITHUB_OUTPUT: output, ...env },
    })
    let githubOutput = ''
    try {
      githubOutput = readFileSync(output, 'utf8')
    } catch {
      githubOutput = ''
    }
    return { ...result, githubOutput }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const posixOnly = process.platform === 'win32' && 'the bash preflight is exercised on POSIX runners'

test('preflight requires only the updater key in the default ad-hoc mode', { skip: posixOnly }, () => {
  for (const mode of [undefined, '', 'adhoc']) {
    const env = { TAURI_SIGNING_PRIVATE_KEY: 'fake-updater-key' }
    if (mode !== undefined) env.MACOS_SIGNING = mode
    const result = runPreflight(env)
    assert.equal(result.status, 0, result.stdout + result.stderr)
    assert.equal(result.githubOutput, 'macos_signing=adhoc\n')
    assert.doesNotMatch(result.stdout + result.stderr, /fake-updater-key/)
  }

  const missing = runPreflight({})
  assert.equal(missing.status, 1)
  assert.match(missing.stdout, /Required release secret is missing: TAURI_SIGNING_PRIVATE_KEY/)
  assert.equal(missing.githubOutput, '')
})

test('preflight requires every Apple secret in developer-id mode', { skip: posixOnly }, () => {
  const updaterOnly = runPreflight({ MACOS_SIGNING: 'developer-id', TAURI_SIGNING_PRIVATE_KEY: 'fake-updater-key' })
  assert.equal(updaterOnly.status, 1)
  assert.match(updaterOnly.stdout, /Required release secret is missing: APPLE_CERTIFICATE/)
  assert.equal(updaterOnly.githubOutput, '')

  const complete = runPreflight({
    MACOS_SIGNING: 'developer-id',
    TAURI_SIGNING_PRIVATE_KEY: 'fake-updater-key',
    ...FAKE_DEVELOPER_ID_SECRETS,
  })
  assert.equal(complete.status, 0, complete.stdout + complete.stderr)
  assert.equal(complete.githubOutput, 'macos_signing=developer-id\n')
  for (const value of Object.values(FAKE_DEVELOPER_ID_SECRETS)) {
    assert.ok(!(complete.stdout + complete.stderr).includes(value), 'secret values are never printed')
  }

  const badKeyId = runPreflight({
    MACOS_SIGNING: 'developer-id',
    TAURI_SIGNING_PRIVATE_KEY: 'fake-updater-key',
    ...FAKE_DEVELOPER_ID_SECRETS,
    APPLE_API_KEY: 'short',
  })
  assert.equal(badKeyId.status, 1)
  assert.match(badKeyId.stdout, /APPLE_API_KEY must be a 10-character/)
})

test('preflight rejects an unknown signing mode instead of falling back to ad-hoc', { skip: posixOnly }, () => {
  for (const mode of ['developer_id', 'Developer-ID', 'notarized', ' adhoc']) {
    const result = runPreflight({ MACOS_SIGNING: mode, TAURI_SIGNING_PRIVATE_KEY: 'fake-updater-key' })
    assert.equal(result.status, 1, mode)
    assert.match(result.stdout, /MACOS_SIGNING must be unset, "adhoc" or "developer-id"/)
    assert.equal(result.githubOutput, '')
  }
})
