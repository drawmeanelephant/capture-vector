#!/usr/bin/env bash
# filed-tour.sh — launch against a throwaway copy of the filed.fyi repo.
#
# The tour workspace is a copy because the app writes `.cv/` beside the
# workspace. When the source is a git checkout, the copy is its tracked
# HEAD tree: local build artifacts, ignored files, and the `.git` directory
# are not copied. Set CV_FILED_SOURCE to use a checkout anywhere; otherwise
# a sibling checkout is preferred, then a cached clone under XDG cache.
set -euo pipefail
cd "$(dirname "$0")/.."
./scripts/check-toolchain.sh

repo_url="https://github.com/drawmeanelephant/filed.fyi.git"
source_dir="${CV_FILED_SOURCE:-}"

if [ -z "$source_dir" ]; then
  for candidate in ../filed.fyi ../filed-fyi; do
    if [ -f "$candidate/content/index.md" ]; then
      source_dir="$candidate"
      break
    fi
  done
fi

if [ -z "$source_dir" ]; then
  cache="${CV_FILED_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/capture-vector/filed.fyi}"
  if [ ! -d "$cache/.git" ]; then
    mkdir -p "$(dirname "$cache")"
    echo "filed-tour: cloning $repo_url to $cache" >&2
    git clone --depth 1 "$repo_url" "$cache"
  fi
  source_dir="$cache"
fi

if [ ! -f "$source_dir/content/index.md" ]; then
  echo "filed-tour: $source_dir does not look like the filed.fyi repo" >&2
  echo "filed-tour: set CV_FILED_SOURCE=/path/to/filed.fyi" >&2
  exit 2
fi

tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT

copy_mode="directory copy"
if git -C "$source_dir" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  tarbin=tar
  if [ -x /usr/bin/tar ]; then
    tarbin=/usr/bin/tar
  fi
  commit="$(git -C "$source_dir" rev-parse --short HEAD)"
  git -C "$source_dir" archive HEAD | "$tarbin" -x -C "$tmp"
  copy_mode="tracked HEAD tree at $commit"
else
  cp -R "$source_dir"/. "$tmp/"
  rm -rf "$tmp/.git" "$tmp/.cv" "$tmp/dist" "$tmp/publish" "$tmp/site" \
    "$tmp/out" "$tmp/outputs" "$tmp/exports"
fi

findbin=find
if [ -x /usr/bin/find ]; then
  findbin=/usr/bin/find
fi
pages="$("$findbin" "$tmp/content" -type f -name '*.md' | wc -l | tr -d ' ')"

echo "filed-tour source: $source_dir ($copy_mode)" >&2
echo "filed-tour workspace: $tmp ($pages Markdown pages)" >&2
./scripts/dev.sh --project "$tmp" "$@"
