#!/bin/bash
# Makes Jnana's own code-signing certificate and stores it in the GitHub
# repository's secrets, so every release is signed with the same identity and
# macOS keeps "Always Allow" and folder access across updates.
#
# Run once, on a Mac:  bash make-signing-cert.sh
# The private key is made on this Mac and sent only to GitHub's secrets (by
# `gh`, or pasted by you). A backup stays in ~/.jnana-signing: move it to a
# password manager. Anyone holding it can sign an app your Mac takes for Jnana.
set -euo pipefail

REPO=ravikirankalal/Jnana
NAME="Jnana Signing"
DIR="$HOME/.jnana-signing"
# macOS's own openssl: its .p12 files are ones `security import` can read.
OPENSSL=/usr/bin/openssl

[ -e "$DIR/jnana-signing.p12" ] && { echo "$DIR/jnana-signing.p12 already exists; a second certificate would bring the prompts back. Nothing changed." >&2; exit 1; }
umask 077
mkdir -p "$DIR"
work=$(mktemp -d)
trap 'rm -f "$work/key.pem" "$work/cert.pem" "$work/req.cnf"; rmdir "$work"' EXIT

cat > "$work/req.cnf" <<CNF
[req]
distinguished_name = name
x509_extensions = signing
prompt = no
[name]
CN = $NAME
[signing]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CNF

"$OPENSSL" req -x509 -newkey rsa:3072 -nodes -days 7300 -config "$work/req.cnf" \
  -keyout "$work/key.pem" -out "$work/cert.pem"
"$OPENSSL" rand -hex 24 > "$DIR/password.txt"
"$OPENSSL" pkcs12 -export -name "$NAME" -inkey "$work/key.pem" -in "$work/cert.pem" \
  -out "$DIR/jnana-signing.p12" -passout "file:$DIR/password.txt"

if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
  base64 -i "$DIR/jnana-signing.p12" | gh secret set MACOS_CERT_P12 --repo "$REPO"
  tr -d '\n' < "$DIR/password.txt" | gh secret set MACOS_CERT_PASSWORD --repo "$REPO"
  echo "Both secrets are set on $REPO."
else
  page="https://github.com/$REPO/settings/secrets/actions/new"
  base64 -i "$DIR/jnana-signing.p12" | tr -d '\n' | pbcopy
  open "$page"
  read -r -p "Copied. Add a secret named MACOS_CERT_P12, paste, save. Then press Return."
  tr -d '\n' < "$DIR/password.txt" | pbcopy
  open "$page"
  read -r -p "Copied. Add a secret named MACOS_CERT_PASSWORD, paste, save. Then press Return."
  printf '' | pbcopy
fi

echo "Backup: $DIR (keep it in a password manager, then you may delete the folder)."
