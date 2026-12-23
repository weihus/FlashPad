#!/usr/bin/env bash
# Exercises the official updater against a loopback server, without installing.
set -euo pipefail
cd "$(dirname "$0")/.."

umask 077
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
printf 'FlashPad updater test bytes\n' > "$fixture/payload"
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD
npm run tauri -- signer generate --ci -w "$fixture/test.key" >/dev/null
npm run tauri -- signer sign -f "$fixture/test.key" -p '' --app-version 9.0.0 "$fixture/payload" >/dev/null
FLASHPAD_UPDATE_FIXTURE="$fixture" cargo test --locked --manifest-path src-tauri/Cargo.toml \
  signed_feed_checks_and_downloads_without_installing -- --ignored
