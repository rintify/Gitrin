#!/bin/bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

downloads="$HOME/Downloads"
mkdir -p -- "$downloads"
zip_path="$downloads/Gitrin-$(date '+%Y%m%d-%H%M%S').zip"
temp_dir="$(mktemp -d "$downloads/.gitrin-zip.XXXXXXXX")"
trap 'rm -f -- "$temp_dir/Gitrin.zip"; rmdir -- "$temp_dir"' EXIT

# 作業ツリーの内容を使い、削除済みのファイルと未追跡の無視対象を除く。
git ls-files --cached --others --exclude-standard --deduplicate -z |
  while IFS= read -r -d '' path; do
    if [[ -f "$path" || -L "$path" ]]; then
      printf '%s\0' "$path"
    fi
  done |
  bsdtar -c --format zip --no-mac-metadata -f "$temp_dir/Gitrin.zip" \
    -s '|^|Gitrin/|' --null -T -

# 完成した ZIP を公開し、同名ファイルがあれば上書きせずエラーにする。
ln -h -- "$temp_dir/Gitrin.zip" "$zip_path"
printf '%s\n' "$zip_path"
