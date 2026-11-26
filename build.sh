#!/bin/bash
set -euo pipefail

fail() {
  printf '%s\n' "$*" >&2
  exit 1
}

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

[[ "$(uname -s)" == Darwin ]] || fail 'このスクリプトは macOS 用です。'
xcrun --sdk macosx --show-sdk-path >/dev/null &&
  xcrun --find swift >/dev/null ||
  fail 'Xcode Command Line Tools をセットアップしてください。案内は xcode-select --install で開けます。'

command -v npm >/dev/null || fail 'Node.js 22.18 以上と npm をインストールしてください。'

rust_version="$(rustc --version 2>/dev/null || true)"
if ! [[ "$rust_version" =~ ^rustc\ ([0-9]+)\.([0-9]+)\. &&
        ( "${BASH_REMATCH[1]}" -gt 1 || "${BASH_REMATCH[2]}" -ge 91 ) ]]; then
  rustup="$(command -v rustup || printf '%s/bin/rustup\n' "${CARGO_HOME:-$HOME/.cargo}")"
  cargo_path="$("$rustup" which --toolchain stable cargo 2>/dev/null)" ||
    fail 'Rust 1.91 以上をインストールしてください。rustup をお使いの場合は rustup update stable を実行してください。'
  export PATH="${cargo_path%/*}:$PATH"
fi
command -v cargo >/dev/null || fail 'Rust と Cargo をインストールしてください。'

npm ci --include=dev
npm run build:qa

app="$PWD/target/release/bundle/macos/Gitrin.app"
app_alias="$PWD/Gitrin.appのエイリアス"

# Foundation で Finder エイリアスを作成する。
xcrun swift - "$app" "$app_alias" <<'SWIFT'
import Foundation

let app = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let alias = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: false)

do {
    if let values = try? alias.resourceValues(forKeys: [.isAliasFileKey, .isSymbolicLinkKey]),
       values.isAliasFile != true || values.isSymbolicLink == true {
        throw CocoaError(.fileWriteFileExists, userInfo: [NSFilePathErrorKey: alias.path])
    }
    let bookmark = try app.bookmarkData(options: .suitableForBookmarkFile)
    try URL.writeBookmarkData(bookmark, to: alias)
} catch {
    FileHandle.standardError.write(Data("Finder エイリアスを作成できません: \(error.localizedDescription)\n".utf8))
    exit(1)
}
SWIFT

printf 'Finder エイリアスを作成しました。\n%s\n' "$app_alias"
