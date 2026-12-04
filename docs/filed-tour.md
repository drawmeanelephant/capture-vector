# filed.fyi scale tour

The filed.fyi repository is the largest practical Boris corpus currently
available for a Capture Vector walkthrough: a production archive with
thousands of Markdown records, 11 collection trunks, and a deep satellite
graph. At the time this tour was written the repository described itself as
2,614 pages: 11 trunks and 2,603 satellites.

This tour uses that real repository shape to show what Capture Vector does
at scale. It is not a production certification of filed.fyi; see
[What this tour does not prove](#what-this-tour-does-not-prove).

## Start the tour

From a Capture Vector checkout:

```sh
./scripts/filed-tour.sh
```

The launcher resolves the filed.fyi source in this order:

1. `CV_FILED_SOURCE=/path/to/filed.fyi`;
2. a sibling checkout named `../filed.fyi` or `../filed-fyi`;
3. a cached shallow clone under the user cache directory
   (`CV_FILED_CACHE` overrides that location).

The app never opens that source checkout directly. Capture Vector persists
research, audit, journal, and import evidence under a workspace's `.cv/`
sidecar, so the launcher copies filed.fyi's tracked `HEAD` tree to a
throwaway directory, adds the tour-only profile described below, and opens
the copy. Local ignored output such as
`dist/` is not copied. The source checkout is therefore left untouched;
closing the app deletes the tour copy.

The source repository has no root `boris.json`; its production build passes
Cantilever options through shell scripts instead. Because Capture Vector's
managed engine contract centers a workspace profile, the launcher writes a
tour-only `boris.json` into the disposable copy. That profile keeps the real
`content/` input, Cantilever theme and layout rules, static hosting directory,
site URL, and sitemap choice, while using Capture Vector's normal `dist/`
output root. It is never written back to the source checkout.

The launcher prints the source commit, copy location, Markdown page count,
and profile provenance before starting the app. Pass normal `cv-app`
arguments after the script name, or set the usual environment such as
`CV_BORIS_BIN` or `CV_EDIT`.

## A practical walkthrough

### 1. Opening and scanning a real corpus

Watch the status line while the workspace opens. The initial scan is real
workspace I/O, not a fixture replay: Capture Vector walks `content/`,
reads bounded Markdown sources, guesses display metadata from frontmatter,
and marks those fields as source-derived until Boris IR covers them.

At filed.fyi scale this exposes the basic product contract immediately:
the shell should stay responsive while thousands of rows are prepared
outside the frame path, and opening a workspace must not require the
compiler to exist.

### 2. Pages as the graph mailbox

Start in **Pages**. The navigation column should include:

- **All pages** with thousands of rows;
- **Trunks** with the collection roots;
- nested mailboxes for trunk pages that have satellites;
- **Missing parent** and **With diagnostics** as evidence mailboxes.

Open **Trunks** first. Filed's collection roots make the trunk/satellite
model legible in a way the small happy corpus cannot: `mascots`,
`reference`, `changelog`, `posts`, `guides`, `releases`, and the poetry
collections are operational mailboxes rather than a flat export list.

Then open a collection mailbox and move through its satellites with
`Up`/`Down` or `k`/`j`. This is the scale interaction to evaluate: rows
are virtualized, selection changes update the reading pane and inspector,
and the app does not reread the corpus per frame.

### 3. Reading real records

Select a satellite and read the record in the reading pane. The inspector
shows the page path, id, title, parent, tags, relations, and frontmatter
fields. Before a successful IR projection, some values are explicitly
source-derived guesses rather than compiler-authoritative graph facts.

Filed is useful here because it is heterogeneous. It mixes collection
conventions, explicit ids, path-derived ids, long frontmatter, wikilinks,
archival prose, reference entries, poetry, and release records. That is a
much better product probe than a hand-sized demo tree.

### 4. Companion editing without risking the source repo

Press `Enter` on a page to open its source in a companion editor. Because
the workspace is disposable, make a small edit and press `mod+S` without
worrying about the real filed.fyi checkout.

This demonstrates the editing contract rather than merely the browser:

- saves are contained to the workspace;
- writes are fingerprint-checked against the bytes originally read;
- dirty companion editors participate in lifecycle conflict policy;
- `.cv/` sidecar state stays out of Boris frontmatter.

Alternatively launch directly into an editor, for example:

```sh
CV_EDIT=content/index.md ./scripts/filed-tour.sh
```

### 5. Doctor and the engine boundary

Open the command palette with `mod+K` and run **Open Doctor**.

Filed currently pins its own Boris build from Boris `main`; Capture Vector
pins Boris 2026.12.0. Do not treat a version mismatch here as a bug in the
shell. The Doctor is doing the intended product work: identifying which
binary was found, how it was found, what the pin requires, and whether the
workspace can use watch/build/publish capabilities.

Without a compatible engine, browsing still works and the status line
discloses `engine absent`. With a compatible `CV_BORIS_BIN`, use the
palette to try **Boris: Validate**, **Boris: Check (findings to Audit)**,
and **Boris: Build site**. The generated profile lets Boris 2026.12.0 validate
the real `content/` tree with the Cantilever theme instead of failing on
the missing default `themes/boris` layout. Activity should carry the
command evidence; Audit receives check findings; Outputs reflects compiler
output evidence.

### 6. Research and audit on real material

Use **Research** to capture notes about records you inspect. Research is
workspace-local evidence under `.cv/research/`; it never rewrites the
archive's Markdown metadata.

Use **Audit** after a Boris check run. On a corpus this size, the useful
product behavior is not the presence or absence of one finding; it is
whether findings remain traceable to their engine evidence, page location,
severity, and lifecycle state.

### 7. Activity as evidence, not a spinner log

After any engine verb, open **Activity**. The important tour point is the
shape of the evidence: command, exit class, duration, diagnostics, stderr
where relevant, and stale/degraded states. Capture Vector should disclose
a dead watch or mismatched engine rather than hiding it behind a generic
failure.

## What this tour does not prove

Filed.fyi is not yet a Capture Vector production-parity workspace.

The filed.fyi production build is orchestrated by repository scripts. It
stages content, performs publication transformations, supplies Cantilever
layout rules on the Boris command line, writes to `dist/cantilever/`, and
pins a Boris commit from `main`. Capture Vector's managed engine contract
instead pins Boris 2026.12.0 and centers profile/workspace-owned verbs.

In particular:

- the filed.fyi source repository has no root `boris.json`; the profile in
  the tour copy is generated by Capture Vector's launcher;
- Capture Vector does not execute filed.fyi's
  [filed-build.sh][filed-build-script] or its Python staging transforms;
- generated verse routing, recipe transformation, redirect, residue, and
  certification artifacts are therefore absent from the tour build;
- the tour writes the approximation to `dist/`, not production's
  `dist/cantilever/`;
- the app's build is not the production Cantilever build;
- a successful tour does not certify the bytes deployed to
  `https://filed.fyi`;
- a failed Capture Vector build of filed.fyi is evidence about product
  compatibility, not automatically a filed.fyi content defect.

Those boundaries are the reason this is a practical product tour: it
exposes where the general-purpose workbench already handles a large real
corpus, and where CLI-shaped production sites still fall outside the
managed workspace model.

## What to look for

A good tour should answer these questions with evidence:

- Does opening thousands of pages remain responsive?
- Does the Pages tree preserve the trunk/satellite shape?
- Do source-derived fields remain visually distinct from Boris IR facts?
- Does the inspector stay useful on long frontmatter values?
- Do virtualized lists and nested mailboxes remain navigable?
- Are absent or mismatched engines disclosed precisely in Doctor?
- Do engine verbs produce auditable Activity rows?
- Does editing protect the source bytes through fingerprint conflicts?
- Does the source repository remain untouched?

When one of those answers is no, capture the Doctor support bundle and a
headless element tree if possible, then file a Capture Vector issue with
the filed.fyi source commit printed by the launcher.

[filed-build-script]: https://github.com/drawmeanelephant/filed.fyi/blob/main/scripts/filed-build.sh
