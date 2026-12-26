#!/bin/sh
# Builds dist/MacStart.app and signs it.
#
# macOS ties the Accessibility permission to the code signature. With a
# certificate the permission survives a rebuild, so the first code signing
# certificate in the keychain is used. Without one the signature is ad hoc, and
# the permission has to be granted again after every build.
#
# Set SIGN_IDENTITY to choose another certificate, or to "-" for ad hoc.
# `security find-identity -v -p codesigning` lists the ones you have.
set -eu
cd "$(dirname "$0")/.."
PATH="$PATH:$HOME/.cargo/bin"

export MACOSX_DEPLOYMENT_TARGET=27.0
cargo build --release

if [ -z "${SIGN_IDENTITY:-}" ]; then
	SIGN_IDENTITY=$(security find-identity -v -p codesigning | awk '$1 == "1)" { print $2 }')
fi

app=dist/MacStart.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp resources/Info.plist "$app/Contents/"
cp resources/MacStart.icns "$app/Contents/Resources/"
cp target/release/macstart "$app/Contents/MacOS/"
codesign --force --sign "${SIGN_IDENTITY:--}" "$app"
if [ "${SIGN_IDENTITY:--}" = - ]; then
	echo "Built $app, signed ad hoc"
else
	echo "Built $app, signed with a certificate"
fi
