#!/usr/bin/env bash
# Creates "Accio Local Signing", a self-signed code-signing certificate, in the login
# keychain. scripts/package-macos.sh signs with it when it exists.
#
# Why: an ad-hoc signature identifies a build by the hash of its binary, so macOS treats
# every build as a new app and forgets the permissions it was given (Accessibility,
# microphone, folders). A build signed with this certificate is identified by the
# certificate, so the permissions carry over from one build to the next.
#
# The certificate is for builds on this Mac only. It is not trusted by any other Mac and
# does not replace notarization. The first signature asks once for the login password;
# choose "Always Allow". The private key is stored so that it cannot be exported.
#
# Anything that can sign with this certificate under Accio's identifier gets the
# permissions granted to Accio. Remove it with Keychain Access when it is no longer needed.
set -euo pipefail

name="Accio Local Signing"
keychain="$HOME/Library/Keychains/login.keychain-db"

if security find-certificate -c "$name" "$keychain" >/dev/null 2>&1; then
  echo "\"$name\" already exists in the login keychain"
  exit 0
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
chmod 700 "$work"

cat >"$work/certificate.conf" <<EOF
[req]
distinguished_name = subject
x509_extensions = extensions
prompt = no
[subject]
CN = $name
[extensions]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF

# The system's openssl writes the PKCS#12 format the keychain reads.
openssl=/usr/bin/openssl
"$openssl" req -x509 -newkey rsa:2048 -nodes -days 3650 -config "$work/certificate.conf" \
  -keyout "$work/key.pem" -out "$work/certificate.pem" 2>/dev/null
# Only protects the file for the seconds it exists.
passphrase=$("$openssl" rand -hex 16)
"$openssl" pkcs12 -export -inkey "$work/key.pem" -in "$work/certificate.pem" -name "$name" \
  -out "$work/identity.p12" -passout "pass:$passphrase"
# -x: the key cannot be exported again. -T: codesign may use it.
security import "$work/identity.p12" -k "$keychain" -P "$passphrase" -x -T /usr/bin/codesign >/dev/null

echo "created \"$name\" in the login keychain"
