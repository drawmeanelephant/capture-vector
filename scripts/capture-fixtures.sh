#!/usr/bin/env bash
# capture-fixtures.sh — capture REAL Boris outputs into fixtures/.
# Spec rule: hand-authored Boris JSON is banned. Everything in fixtures/captures/
# comes from running the pinned binary over fixtures/corpus-src/.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
source "$ROOT/scripts/fixture-sha256.sh"
BORIS="${CV_BORIS_BIN:-boris}"
CORPUS_SRC="${1:?usage: capture-fixtures.sh <corpora-dir> — e.g. a solipsist Stunts/ or Tests/Fixtures checkout}"
FIX="$ROOT/fixtures"
# captures/lab/ belongs to capture-lab-fixtures.sh and captures/content-audit/
# belongs to capture-content-audit-fixtures.sh: keep them and their tables.
# corpus-src/content-audit-* inputs are checked-in capture inputs, not copies
# from the external Boris corpora, so they survive this rewrite too.
# Corpora with a boris.json build as projects; the rest pass their root
# via --input. content-only is a bare content/ tree with no profile or
# theme, whose first build fails ELAYOUT. happy-assets is happy plus an
# .html content asset (kind content-asset, not a page). happy-broken-fragment
# is happy plus a published-output fragment link that does not exist: build
# exits 0 but rendered-html records a deploy-blocking HTML_FRAGMENT_MISSING.
ALL_CORPORA="happy happy-assets happy-broken-fragment happy-textile cook-one dogfood broken-duplicate-id broken-frontmatter broken-parent broken-textile broken-wikilink content-only nostr"
# `init` is not a corpus: it captures `boris init` itself (see below).
# `verbs` is not one either: one-shot palette verbs over corpus-src copies.
# CV_CAPTURE_ONLY="<name> …" recaptures only those and keeps every other
# capture byte-for-byte; the manifest still pins every file.
CAPTURE="${CV_CAPTURE_ONLY:-$ALL_CORPORA init verbs}"
mkdir -p "$FIX/corpus-src" "$FIX/captures"
if [ -n "${CV_CAPTURE_ONLY:-}" ]; then
  for c in $CAPTURE; do
    case " $ALL_CORPORA init verbs " in
      *" $c "*) rm -rf "$FIX/corpus-src/$c" "$FIX/captures/$c" ;;
      *) echo "capture-fixtures: unknown capture '$c'" >&2; exit 2 ;;
    esac
  done
else
  find "$FIX/corpus-src" -mindepth 1 -maxdepth 1 ! -name 'content-audit-*' -exec rm -rf {} +
  find "$FIX/captures" -mindepth 1 -maxdepth 1 ! -name lab ! -name content-audit -exec rm -rf {} +
fi

# one line of build-info JSON (version + vcs revision) is the pinned identity
"$BORIS" --build-info > "$FIX/engine-version.txt" 2>&1 || "$BORIS" --version > "$FIX/engine-version.txt" 2>&1
for c in $CAPTURE; do
  case "$c" in init|verbs) continue ;; esac
  src="$CORPUS_SRC/$c"
  [ -d "$src" ] || { echo "skip $c (no corpus at $src)"; continue; }
  echo "== $c =="
  mkdir -p "$FIX/corpus-src/$c"
  cp -R "$src/." "$FIX/corpus-src/$c/"
  run="$FIX/corpus-src/$c"
  cap="$FIX/captures/$c"; mkdir -p "$cap"

  # project roots (boris.json, or a content/ tree Boris defaults to) build
  # from the root as an author's folder would; bare page roots (the broken
  # stunts) are passed via --input
  if [ -f "$run/boris.json" ] || [ -d "$run/content" ]; then
    for verb in build validate check; do
      mkdir -p "$cap/$verb"
      if [ "$c" = nostr ] && [ "$verb" = build ]; then
        ( cd "$run" && "$BORIS" build --input content --target public=dist --theme themes/boris ) > "$cap/$verb/stdout.txt" 2> "$cap/$verb/stderr.txt"
      else
        ( cd "$run" && "$BORIS" "$verb" ) > "$cap/$verb/stdout.txt" 2> "$cap/$verb/stderr.txt"
      fi
      echo $? > "$cap/$verb/exit-code.txt"
    done
    RUNV() { ( cd "$run" && "$BORIS" "$@" ); }
  else
    for verb in build validate check; do
      mkdir -p "$cap/$verb"
      "$BORIS" "$verb" --input "$run" > "$cap/$verb/stdout.txt" 2> "$cap/$verb/stderr.txt"
      echo $? > "$cap/$verb/exit-code.txt"
    done
    RUNV() { "$BORIS" "$@" --input "$run"; }
  fi

  # harvest emitted machine artifacts from the build, if any
  if [ -d "$run/dist" ]; then
    ( cd "$run" && find dist -name '*.json' -type f ) | while read -r f; do
      mkdir -p "$cap/dist/$(dirname "$f")"
      cp "$run/$f" "$cap/dist/$f"
    done
    # ...plus every artifact the build's own index commits (pages, assets):
    # the audit lane evaluates rendered HTML, and the index's sha256 pins it
    idx="$run/dist/_boris/proof/artifacts.json"
    [ -f "$idx" ] && sed -n 's/^ *"path": "\(.*\)",$/\1/p' "$idx" | while read -r f; do
      [ -f "$run/dist/$f" ] || continue
      mkdir -p "$cap/dist/dist/$(dirname "$f")"
      cp "$run/dist/$f" "$cap/dist/dist/$f"
    done
  fi

  # the mode pass starts from a clean output tree so dist/ and
  # dist-modeflag/ each hold only their own pass's artifacts
  rm -rf "$run/dist" "$run/.boris-cache"

  # format-flagged corpora get a second pass with their declared mode
  EXTRA=""
  case "$c" in
    happy-textile|broken-textile) EXTRA="--textile" ;;
    cook-one) EXTRA="--cooklang" ;;
  esac
  if [ -n "$EXTRA" ]; then
    for verb in build validate; do
      mkdir -p "$cap/$verb-modeflag"
      if [ -f "$run/boris.json" ]; then
        ( cd "$run" && "$BORIS" "$verb" $EXTRA ) > "$cap/$verb-modeflag/stdout.txt" 2> "$cap/$verb-modeflag/stderr.txt"
      else
        "$BORIS" "$verb" $EXTRA --input "$run" > "$cap/$verb-modeflag/stdout.txt" 2> "$cap/$verb-modeflag/stderr.txt"
      fi
      echo $? > "$cap/$verb-modeflag/exit-code.txt"
    done
    if [ -d "$run/dist" ]; then
      ( cd "$run" && find dist -name '*.json' -type f ) | while read -r f; do
        mkdir -p "$cap/dist-modeflag/$(dirname "$f")"
        cp "$run/$f" "$cap/dist-modeflag/$f"
      done
    fi
  fi

  # watch session: NDJSON on stderr; touch a page to force one rebuild event
  mkdir -p "$cap/watch"
  # exec so the kill below reaches boris itself (it then emits watch-stopped)
  # instead of orphaning it behind a subshell
  ( cd "$run" && exec "$BORIS" watch --watch-json ) > "$cap/watch/stdout.txt" 2> "$cap/watch/session.ndjson" &
  WPID=$!
  sleep 2
  page=$(find "$run/content" -name '*.md' | head -1)
  [ -n "$page" ] && { sleep 1; printf '\n' >> "$page"; sleep 2; }
  kill $WPID 2>/dev/null; wait $WPID 2>/dev/null
  [ -n "$page" ] && cp "$src/${page#"$run"/}" "$page"
  # The Nostr lane's artifacts are real pinned-Boris outputs, never
  # hand-authored JSON. `plan` and the normalized publication plan are
  # read-only; `sign` receives the public BIP-340 test-vector key only on
  # stdin; `publish` targets the corpus's loopback-only ws endpoint, so the
  # failed relay report is offline conformance evidence rather than network
  # smoke.
  if [ "$c" = nostr ]; then
    ( cd "$run" && "$BORIS" nostr plan --profile boris.json ) > "$cap/plan.json" 2> "$cap/plan.stderr.txt"
    echo $? > "$cap/plan.exit-code.txt"
    ( cd "$run" && "$BORIS" plan --profile boris.json --html-dir .cv/publish/run-1/site ) > "$cap/publication-plan.json" 2> "$cap/publication-plan.stderr.txt"
    echo $? > "$cap/publication-plan.exit-code.txt"
    printf '%s\n' 'b7e151628aed2a6abf7158809cf4f3c762e7160f38b4da56a784d9045190cfef' \
      | "$BORIS" nostr sign --plan "$cap/plan.json" --key-stdin --out "$cap/signed-bundle.json" \
        > "$cap/sign.stdout.txt" 2> "$cap/sign.stderr.txt"
    echo $? > "$cap/sign.exit-code.txt"
    ( cd "$run" && "$BORIS" nostr publish --plan "$cap/plan.json" --bundle "$cap/signed-bundle.json" --out "$cap/publish-report.json" ) \
      > "$cap/publish.stdout.txt" 2> "$cap/publish.stderr.txt"
    echo $? > "$cap/publish.exit-code.txt"
  fi

  # keep corpus-src pristine: drop build artifacts the runs produced
  rm -rf "$run/dist" "$run/.boris-cache" "$run/content/../.boris-cache" "$run/.cv"
done

# boris init: the archetype list (`init --help`), each INIT_TYPES starter
# with the tree it writes, and the refusal over a target that is not empty.
INIT_TYPES="docs"
case " $CAPTURE " in *" init "*)
  echo "== init =="
  cap="$FIX/captures/init"
  mkdir -p "$cap/help"
  "$BORIS" init --help > "$cap/help/stdout.txt" 2> "$cap/help/stderr.txt"
  echo $? > "$cap/help/exit-code.txt"
  scratch=$(mktemp -d)
  for t in $INIT_TYPES; do
    mkdir -p "$cap/$t/tree" "$scratch/$t"
    ( cd "$scratch/$t" && "$BORIS" init site --type "$t" ) > "$cap/$t/stdout.txt" 2> "$cap/$t/stderr.txt"
    echo $? > "$cap/$t/exit-code.txt"
    [ -d "$scratch/$t/site" ] && cp -R "$scratch/$t/site/." "$cap/$t/tree/"
  done
  first=${INIT_TYPES%% *}
  mkdir -p "$cap/refuse"
  ( cd "$scratch/$first" && "$BORIS" init site --type "$first" ) > "$cap/refuse/stdout.txt" 2> "$cap/refuse/stderr.txt"
  echo $? > "$cap/refuse/exit-code.txt"
  rm -rf "$scratch"
  ;;
esac

# Palette verbs: `verbs/<corpus>/<key>/` holds the argv (one argument per
# line, as cv-engine spells the verb), stdout, stderr and exit code of one
# run from the corpus root. Each run gets a fresh copy of the corpus, so
# no verb sees another's outputs.
case " $CAPTURE " in *" verbs "*)
  echo "== verbs =="
  cap="$FIX/captures/verbs"
  verb_capture() {
    corpus=$1; key=$2; shift 2
    out="$cap/$corpus/$key"
    mkdir -p "$out"
    scratch=$(mktemp -d)
    cp -R "$FIX/corpus-src/$corpus/." "$scratch/"
    printf '%s\n' "$@" > "$out/argv.txt"
    ( cd "$scratch" && "$BORIS" "$@" ) > "$out/stdout.txt" 2> "$out/stderr.txt"
    echo $? > "$out/exit-code.txt"
    rm -rf "$scratch"
  }
  verb_capture happy build build
  verb_capture happy validate validate
  verb_capture happy check check --format json
  verb_capture happy plan plan --profile boris.json
  verb_capture happy plan-html-dir plan --profile boris.json --html-dir .cv/publish/run-1/site
  verb_capture happy graph graph
  verb_capture happy impact/index impact index --format json
  verb_capture happy impact/guides/getting-started impact guides/getting-started --format json
  verb_capture happy impact/missing impact missing --format json
  verb_capture happy export-out build --out .boris
  verb_capture happy export-rag build --rag
  verb_capture happy export-context build --context
  verb_capture happy export-llms build --llms
  verb_capture happy export-rss build --rss
  verb_capture happy export-sitemap build --sitemap
  # Textile sources built without --textile: a content failure.
  verb_capture happy-textile build build
  verb_capture happy-textile validate validate
  verb_capture happy-textile check check --format json
  ;;
esac

# manifest: sha256 of every captured artifact + engine version + commands
# Quote one Bash argument for replay, then escape it for a TOML basic string.
printf -v capture_command 'scripts/capture-fixtures.sh %q' "$CORPUS_SRC"
[ -n "${CV_CAPTURE_ONLY:-}" ] && printf -v capture_command 'CV_CAPTURE_ONLY=%q %s' "$CV_CAPTURE_ONLY" "$capture_command"
capture_command=${capture_command//\\/\\\\}
capture_command=${capture_command//\"/\\\"}
# Carry the named tables this script does not own forward verbatim, wherever
# they appeared in the old manifest: tool pins and capture-lane provenance in
# [lab_captures] and [content_audit_captures]. Read them before the redirect
# below truncates the manifest.
preserved_tables=""
if [ -f "$FIX/MANIFEST.toml" ]; then
  preserved_tables=$(python3 "$ROOT/scripts/manifest-tables.py" extract "$FIX/MANIFEST.toml" migration_lab content_audit lab_captures content_audit_captures) || exit 1
fi
( cd "$FIX" && {
  echo 'schema_version = 1'
  # engine-version.txt is JSON — a TOML literal string keeps it valid
  echo "engine_version = '$(head -1 engine-version.txt)'"
  printf 'capture_command = "%s"\n' "$capture_command"
  echo "captured = \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\""
  echo ""
  find corpus-src captures \( -path captures/lab -o -path captures/content-audit -o -path 'corpus-src/content-audit-*' \) -prune -o -type f -print | sort | while IFS= read -r f; do
    h=$(fixture_sha256 "$f") || exit 1
    echo "\"$f\" = \"$h\""
  done || exit 1
  [ -z "$preserved_tables" ] || printf '\n%s\n' "$preserved_tables"
} > MANIFEST.toml ) || exit 1
echo "done -> $FIX"
