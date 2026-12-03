# Link audit

Scanned **14** HTML files. Found **3** local-link findings.

| Source | Line | Target | Kind | Reason |
|---|---:|---|---|---|
| `_boris/proof/index.html` | 679 | `/missing` | `missing_route` | local href did not resolve to a generated file |
| `_boris/proof/index.html` | 679 | `/_boris/proof/index.html#absent` | `missing_fragment` | target exists but fragment id was not found |
| `assets/search.html` | 19 | `../index.html` | `missing_route` | local href did not resolve to a generated file |
