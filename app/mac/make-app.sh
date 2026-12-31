#!/bin/sh
# Builds Segue and wraps it up as a Mac app, Segue.app, in Cargo's target
# folder. It uses only Cargo, macOS and Apple's command line tools.
set -eu
cd "$(dirname "$0")/../.."

cargo build --release --locked -p segue

# Such as "path+file:///code/segue/app#segue@0.0.1".
version=$(cargo pkgid --locked -p segue)
version=${version##*[#@]}
target=$(cargo metadata --locked --no-deps --format-version 1 |
    plutil -extract target_directory raw -)

# What .cargo/config.toml asked for, as the program itself has it.
oldest=$(otool -l "$target/release/segue" | awk '$1 == "minos" { print $2 }')

app=$target/Segue.app
plist=$app/Contents/Info.plist
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/segue" "$app/Contents/MacOS/"
cp app/icon/segue.icns LICENSE "$app/Contents/Resources/"
cp app/mac/Info.plist "$plist"
plutil -insert CFBundleShortVersionString -string "$version" "$plist"
plutil -insert CFBundleVersion -string "$version" "$plist"
plutil -insert LSMinimumSystemVersion -string "$oldest" "$plist"

# "-" signs without an identity. It lets macOS notice damage, but doesn't say
# who made the app.
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "Made $app"
