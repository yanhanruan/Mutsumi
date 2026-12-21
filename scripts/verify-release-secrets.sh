#!/bin/bash

# Fail before either workflow creates or mutates a GitHub Release when required
# release credentials are missing/malformed. Values are consumed from the
# environment and never printed.
#
# MACOS_SIGNING (the Actions variable of the same name) selects the macOS
# signing path:
#   unset / "adhoc"  ad-hoc signed release; needs only the updater signing key
#   "developer-id"   Developer ID signing + notarization; also needs the Apple
#                    distribution secrets below
# Anything else fails closed, so a typo can never fall back to ad-hoc silently.
# The resolved mode is written to $GITHUB_OUTPUT as `macos_signing`.

set -euo pipefail

macos_signing="${MACOS_SIGNING:-adhoc}"
case "$macos_signing" in
  adhoc | developer-id) ;;
  *)
    echo "::error::MACOS_SIGNING must be unset, \"adhoc\" or \"developer-id\" (found \"$macos_signing\")"
    exit 1
    ;;
esac

required=(
  TAURI_SIGNING_PRIVATE_KEY
)

apple_required=(
  APPLE_CERTIFICATE
  APPLE_CERTIFICATE_PASSWORD
  KEYCHAIN_PASSWORD
  APPLE_API_ISSUER
  APPLE_API_KEY
  APPLE_API_KEY_BASE64
)

if [ "$macos_signing" = developer-id ]; then
  required+=("${apple_required[@]}")
fi

for name in "${required[@]}"; do
  if [ -z "${!name:-}" ]; then
    echo "::error::Required release secret is missing: $name"
    exit 1
  fi
done

if [ "$macos_signing" = developer-id ]; then
  if [[ ! "$APPLE_API_KEY" =~ ^[A-Z0-9]{10}$ ]]; then
    echo "::error::APPLE_API_KEY must be a 10-character App Store Connect key ID"
    exit 1
  fi

  if [[ ! "$APPLE_API_ISSUER" =~ ^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$ ]]; then
    echo "::error::APPLE_API_ISSUER must be an App Store Connect issuer UUID"
    exit 1
  fi

  if ! printf '%s' "$APPLE_CERTIFICATE" | base64 --decode >/dev/null 2>&1; then
    echo "::error::APPLE_CERTIFICATE is not valid base64"
    exit 1
  fi

  if ! printf '%s' "$APPLE_API_KEY_BASE64" |
    base64 --decode 2>/dev/null |
    grep -q -- 'BEGIN PRIVATE KEY'; then
    echo "::error::APPLE_API_KEY_BASE64 is not a base64-encoded PEM private key"
    exit 1
  fi
fi

if [ -n "${GITHUB_OUTPUT:-}" ]; then
  echo "macos_signing=$macos_signing" >> "$GITHUB_OUTPUT"
fi

echo "macOS signing mode \"$macos_signing\": required release secrets passed structural preflight."
