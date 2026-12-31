#!/bin/sh
# Signs target/Offcut.app with a Developer ID, has Apple notarise it, and makes the zip again.
# Run scripts/release_mac.sh first. It needs these variables:
#   DEVELOPER_ID_P12_BASE64, DEVELOPER_ID_P12_PASSWORD  the certificate and its private key
#   APPLE_TEAM_ID                                       the team of that certificate
#   ASC_KEY_P8, ASC_KEY_ID, ASC_ISSUER_ID               the App Store Connect API key
set -eu
cd "$(dirname "$0")/.."

: "${DEVELOPER_ID_P12_BASE64:?}" "${DEVELOPER_ID_P12_PASSWORD:?}" "${APPLE_TEAM_ID:?}"
: "${ASC_KEY_P8:?}" "${ASC_KEY_ID:?}" "${ASC_ISSUER_ID:?}"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml)
app=target/Offcut.app
zip=target/Offcut-$version-mac-arm64.zip

umask 077
tmp=$(mktemp -d)
keychain=$tmp/sign.keychain-db
# The list has one quoted path per line.
old_keychains=$(security list-keychains -d user | sed 's/^ *"//; s/"$//')
restore_keychains() {
  # Split the list on line ends only, because a path can have spaces.
  (IFS='
'; set -f; security list-keychains -d user -s "$@" $old_keychains)
}
cleanup() {
  restore_keychains || true
  security delete-keychain "$keychain" 2>/dev/null || true
  rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 1' INT TERM

printf '%s' "$DEVELOPER_ID_P12_BASE64" | base64 -D > "$tmp/id.p12"
# The API key can be the text of the .p8 file or the base64 of it.
case "$ASC_KEY_P8" in
  *"BEGIN PRIVATE KEY"*) printf '%s\n' "$ASC_KEY_P8" > "$tmp/key.p8" ;;
  *) printf '%s' "$ASC_KEY_P8" | base64 -D > "$tmp/key.p8" ;;
esac

password=$(uuidgen)
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -t 21600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$tmp/id.p12" -f pkcs12 -k "$keychain" \
  -P "$DEVELOPER_ID_P12_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
restore_keychains "$keychain"

identity=$(security find-identity -v -p codesigning "$keychain" |
  grep "Developer ID Application: .*($APPLE_TEAM_ID)" | awk 'NR == 1 { print $2 }')
if [ -z "$identity" ]; then
  echo "the certificate is not a valid Developer ID Application certificate of this team" >&2
  exit 1
fi

codesign --force --options runtime --timestamp --sign "$identity" --keychain "$keychain" "$app"
codesign --verify --strict --verbose=2 "$app"

notary() {
  command=$1
  shift
  xcrun notarytool "$command" "$@" \
    --key "$tmp/key.p8" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID"
}
ditto -c -k --keepParent "$app" "$tmp/upload.zip"
notary submit "$tmp/upload.zip" --wait --timeout 90m --output-format json > "$tmp/result.json" || {
  cat "$tmp/result.json" >&2
  exit 1
}
# A refused app does not make notarytool fail.
status=$(plutil -extract status raw -o - "$tmp/result.json")
if [ "$status" != Accepted ]; then
  echo "notarisation: $status" >&2
  notary log "$(plutil -extract id raw -o - "$tmp/result.json")" >&2
  exit 1
fi

xcrun stapler staple "$app"
spctl --assess --type execute --verbose=2 "$app"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
echo "$zip"
