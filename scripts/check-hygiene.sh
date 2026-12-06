#!/usr/bin/env bash
# check-hygiene.sh — repository-wide documentation and file hygiene.
set -euo pipefail
cd "$(dirname "$0")/.."

python3 scripts/check-agents-docs.py
python3 scripts/check-version-drift.py
python3 scripts/check-duplicates.py
python3 scripts/test-agent-claim.py
python3 scripts/test-crate-boundaries.py
python3 scripts/test-manifest-tables.py
python3 scripts/test-fetch-migration-lab.py
python3 scripts/test-fetch-content-audit.py
python3 scripts/test-rune-pin.py
python3 scripts/test-windows-ui-evidence.py
scripts/check-large-files.sh
scripts/check-todos.sh
scripts/check-secrets.sh

echo "hygiene: ok"
