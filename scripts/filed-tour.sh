#!/usr/bin/env bash
# filed-tour.sh — launch against a throwaway copy of the filed.fyi repo.
#
# The tour workspace is a copy because the app writes `.cv/` beside the
# workspace. When the source is a git checkout, the copy starts from its
# tracked HEAD tree: local build artifacts, ignored files, and the `.git`
# directory are not copied. The launcher then adds a tour-only Boris
# publication profile when the source has none. Set CV_FILED_SOURCE to use
# a checkout anywhere; otherwise a sibling checkout is preferred, then a
# cached clone under XDG cache.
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

profile_note="source boris.json"
if [ ! -f "$tmp/boris.json" ]; then
  # filed.fyi's production build is scripted rather than profile-driven.
  # Capture Vector manages workspaces through a root profile, so the tour
  # materializes a close approximation inside the disposable copy. It keeps
  # the canonical input and Cantilever layout rules, while using Capture
  # Vector's default dist/ output root. It does not run filed's Python
  # staging transforms; docs/filed-tour.md keeps that boundary explicit.
  cat >"$tmp/boris.json" <<'JSON'
{
  "format": "boris-publication-profile",
  "schema_version": 1,
  "input": "content",
  "site": {
    "title": "Filed & Forgotten",
    "url": "https://filed.fyi"
  },
  "targets": [
    {
      "name": "default",
      "output": "dist",
      "public": true,
      "theme": "themes/cantilever",
      "static": { "dir": "themes/cantilever/hosting" },
      "sitemap": { "path": "sitemap.xml" },
      "layout_rules": [
        { "selector": "id:index", "layout": "themes/cantilever/layouts/frontpage.html" },
        { "selector": "glob:aphorisms/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:changelog/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:guides/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:haikus/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:limericks/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:lorelog/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:mascots/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:posts/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:releases/*", "layout": "themes/cantilever/layouts/compact.html" },
        { "selector": "glob:reference/*", "layout": "themes/cantilever/layouts/compact.html" }
      ]
    }
  ]
}
JSON
  profile_note="tour-generated boris.json (Cantilever profile approximation)"
fi

findbin=find
if [ -x /usr/bin/find ]; then
  findbin=/usr/bin/find
fi
pages="$("$findbin" "$tmp/content" -type f -name '*.md' | wc -l | tr -d ' ')"

echo "filed-tour source: $source_dir ($copy_mode)" >&2
echo "filed-tour workspace: $tmp ($pages Markdown pages)" >&2
echo "filed-tour profile: $profile_note" >&2
./scripts/dev.sh --project "$tmp" "$@"
