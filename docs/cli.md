# Command-line reference

The `plume` command works on the same projects as the desktop app. It is made for scripts, for checks and for connecting other programs. Writers do not need it.

```sh
cargo build --release --locked -p plume-cli
target/release/plume --help
```

The examples use the synthetic manuscript in [fixtures](../fixtures). None of them contacts a model unless the text says so.

- [Run the synthetic demo](#run-the-synthetic-demo)
- [Review worldbuilding candidates](#review-worldbuilding-candidates)
- [Record and review worldbuilding decisions](#record-and-review-worldbuilding-decisions)
- [Review claims, events and revelations](#review-claims-events-and-revelations)
- [Review portable knowledge offline](#review-portable-knowledge-offline)
- [Preview change impact](#preview-change-impact)
- [Configure a translation track and approve its source](#configure-a-translation-track-and-approve-its-source)
- [Review and approve translation terms](#review-and-approve-translation-terms)
- [Align a translation draft and curate an example](#align-a-translation-draft-and-curate-an-example)
- [Audit, repair and publish a translation](#audit-repair-and-publish-a-translation)
- [Preview a bounded translation request](#preview-a-bounded-translation-request)
- [Stage and accept a translation response](#stage-and-accept-a-translation-response)
- [Refine a target-language selection](#refine-a-target-language-selection)
- [Search published translation memory](#search-published-translation-memory)
- [Preview context for an editorial task](#preview-context-for-an-editorial-task)
- [Preview a specialist review offline](#preview-a-specialist-review-offline)
- [Preview context for interactive authoring](#preview-context-for-interactive-authoring)
- [Run a reviewed request with OpenAI](#run-a-reviewed-request-with-openai)
- [Connect a local AI client](#connect-a-local-ai-client)
- [Compare the synthetic editorial baselines](#compare-the-synthetic-editorial-baselines)
- [Extract scene candidates offline](#extract-scene-candidates-offline)
- [Bootstrap a candidate story bible offline](#bootstrap-a-candidate-story-bible-offline)
- [Review extraction evidence](#review-extraction-evidence)
- [Save and resume a scene review](#save-and-resume-a-scene-review)
- [Stage a proofreading or rewrite patch](#stage-a-proofreading-or-rewrite-patch)
- [Rename or reorder chapters](#rename-or-reorder-chapters)
- [Stage a new chapter or scene](#stage-a-new-chapter-or-scene)
- [Split or join scenes](#split-or-join-scenes)
- [Review a manuscript patch](#review-a-manuscript-patch)
- [Save, restore or undo a chapter](#save-restore-or-undo-a-chapter)

## Run the synthetic demo

Use an unused directory for `target/demo-book`. From the workspace root, run these commands in order.

```sh
cargo build --locked -p plume-cli
cargo run --locked -q -p plume-cli -- init target/demo-book --source fr-FR
cargo run --locked -q -p plume-cli -- --project target/demo-book import fixtures/manuscript/01-le-quai.md fixtures/manuscript/02-la-consigne.md fixtures/manuscript/03-la-serre.md fixtures/manuscript/04-le-signal.md
cargo run --locked -q -p plume-cli -- --project target/demo-book inspect
cargo run --locked -q -p plume-cli -- --project target/demo-book search "ecoutez plutot" --json
cargo run --locked -q -p plume-cli -- --project target/demo-book context build --chapter 1 --scene 2 --budget 6000
cargo run --locked -q -p plume-cli -- --project target/demo-book translation intake --chapter 1 --target en-GB
```

The demo imports four chapters with two, one, two and three scenes respectively. The context command prints a JSON packet containing the selected scene, exact source references and the mock estimate. Intake prints and saves a chapter packet under `translations/en-GB/packets/`. Its blockers show which track references are missing and which checks still require verification.

Run the import with `--dry-run` to review the projected chapter positions, scene byte ranges and block counts, and each file's source approval status. Pass the reported `preview_sha256` to `--approve-preview` with the same files in the same order to import the reviewed selection. [Import preview contract](design-notes.md#manuscript-import-preview)

```sh
plume --project target/demo-book import fixtures/manuscript/01-le-quai.md fixtures/manuscript/02-la-consigne.md --dry-run
plume --project target/demo-book import fixtures/manuscript/01-le-quai.md fixtures/manuscript/02-la-consigne.md --approve-preview <preview-sha256>
```

## Review worldbuilding candidates

The catalog works in any Plume project, including one with no imported chapters. Propose a Markdown file with TOML front matter. The command returns a candidate ID, revision UUID, SHA-256, and the text to review. After reviewing it, pass the candidate's `id`, `revision.id`, and `revision.sha256` to `catalog approve`.

```sh
plume --project target/demo-book catalog propose fixtures/worldbuilding/maelle.md
plume --project target/demo-book catalog candidates
plume --project target/demo-book catalog approve <candidate-id> --revision <revision-id> --sha256 <revision-sha256> --accept
plume --project target/demo-book catalog list --query Maëlle
plume --project target/demo-book catalog resolve "The traveller" --locale en-GB
```

To propose a revision of an existing entry, add `--entity <entity-id> --base-revision <approved-revision-id> --base-sha256 <approved-sha256>`. Use `catalog revise`, `defer`, or `reject` with the current candidate revision and SHA-256. `catalog show <entity-id> --revision <revision-id>` opens a historical approved version. Exact lookup reports all matching entity IDs when a name or alias is shared. [Catalog and evidence format](design-notes.md#worldbuilding-catalog-and-candidates)

## Record and review worldbuilding decisions

Use a portable JSON definition for the decision text, rationale, scope, constraints, alternatives, and optional explicit evidence and dependencies. `decision propose` returns the decision `id` and `version.revision` to review. Pass that revision UUID and SHA-256 to preview or approve the candidate.

```sh
plume --project target/demo-book decision propose fixtures/worldbuilding/station-signal.json --actor Author
plume --project target/demo-book decision impact <decision-id> --revision <candidate-revision-id> --sha256 <candidate-sha256>
plume --project target/demo-book decision approve <decision-id> --revision <candidate-revision-id> --sha256 <candidate-sha256> --accept --actor Author
```

Use `decision reopen` with the current approved revision UUID and SHA-256 to start a new candidate. Use `decision revise` with a replacement definition and the open candidate's revision UUID and SHA-256. `decision show <decision-id>` shows the active approval, with a pending candidate listed separately. `decision show <decision-id> --revision <revision-id>` inspects an exact historical or proposed revision. The impact preview reports pinned manuscript references and dependent decisions for review. [Decision and reference format](design-notes.md#decision-registry-and-explicit-impact-preview)

## Review claims, events and revelations

Use `canon propose <definition.json>` to propose an evidence-linked claim or event. The definition has `schema_version: 1`, `entry`, `authority`, `story_time`, `visibility` and a list of exact manuscript `evidence` references. Optional `dependencies` carry typed relations, a revision-bound target and their own evidence. A claim's `assertion` distinguishes facts, statements, beliefs and rumours. Story time uses author-defined integer ticks. A `precedes` dependency can state a delay in ticks with `gap`, for example `{"at_least": 3, "at_most": 3}` for "three days later" when a tick is a day. [Canon record format and visibility rules](design-notes.md#claims-events-and-revelation-scope)

```sh
plume --project <book> canon list
plume --project <book> canon show <record-id>
plume --project <book> canon approve <record-id> --revision <revision-id> --sha256 <revision-sha256> --accept
plume --project <book> canon query --chapter 1 --scene 2 --audience reader
plume --project <book> canon query --chapter 1 --scene 2 --audience character --character <entity-id> --from 10 --through 10
plume --project <book> canon audit <record-id> --revision <revision-id> --sha256 <revision-sha256> --allow-private
plume --project <book> canon audit-show <audit-sha256> --allow-private
```

The audit command returns a spoiler-safe receipt. The separate `audit-show` command opens the restricted evidence and competing values. Use `canon reject` with the exact revision UUID and SHA-256 to close a candidate. For a successor to an approved record, pass `--id`, `--base-revision` and `--base-sha256` to `canon propose`.

## Review portable knowledge offline

Save a complete version 1 records document as a draft. To append records, keep the saved records in order and supply the SHA-256 of the current `bible/knowledge.json` with `--expected`. Use `review-binding` to pin the exact record and `review` to record the author's decision. Run the same review workflow with `--usage <usage-id>` to review a literary usage. [Portable format](design-notes.md#portable-knowledge-contracts)

```sh
plume --project <book> knowledge draft --file records.json
plume --project <book> knowledge review-binding --assertion-revision <revision-id> > binding.json
plume --project <book> knowledge review --binding binding.json --disposition approve --actor Author
```

Query by `--property <uuid>`, `--assertion <assertion-ref.json>` or `--passage <source-ref.json>`. You can reuse the `assertion` or `source` objects from reference results as exact inputs. The local author view supports `--history` and `--branch <uuid>`. For a reader preview that includes draft labels, generate an exact scene binding and pass it with `--at-scene`.

```sh
plume --project <book> knowledge scene --chapter 1 --scene 2 > scene.json
plume --project <book> knowledge references --property <property-id> --at-scene scene.json
plume --project <book> knowledge references --property <property-id> --grant grant.json --limit 20
```

To test approved disclosure, prepare `grant.json` with the book's `project_id`, the complete `scene.json` object under `at`, and an `approval_ids` array containing only the receipt IDs you intend to disclose. A usage linked to an assertion requires both approval IDs. Results contain reference metadata and exact source spans. An edit that changes the scene binding requires a new grant. After you approve a corrected fact, `plume --project <book> knowledge outdated` lists the unchanged passages that rest on its earlier value. [Review and disclosure rules](design-notes.md#knowledge-review-and-scoped-reads)

### Read events and character state

```sh
plume --project <book> knowledge events --character <character-id>
plume --project <book> knowledge chronology --between <event-id> <event-id>
plume --project <book> knowledge scene --chapter 2 --scene 1 > scene.json
plume --project <book> knowledge state --character <character-id> --at-scene scene.json --event <event-id> --history
```

Use `--boundary start` or `--boundary end` instead of `--event` for a scene boundary. Add `--later-passages` to count what later chapters reveal, and `--proposed`, `--proposal <revision-id>` or `--alternative <id>` for a preview. Event grants use `--allow-event <id>@<revision-id>@<sha256>`. [Scoped timeline and state reads](ai-connections.md#scoped-timeline-and-character-state)

### Share facts with an MCP client

Local MCP clients can read scoped references with `mcp serve-knowledge`. Supply the exact document, revision, revision hash, and scene from `knowledge scene`, then repeat `--allow-review <receipt-id>` for each approval to disclose. [Knowledge reference grants](ai-connections.md#scoped-knowledge-references)

## Keep documents beside the book

Keep Markdown, text, PDF and Word files about the subject of the book. They are never part of its text, its exports or its story bible.

```sh
plume --project <book> library add lighthouses.pdf
plume --project <book> library list
plume --project <book> library show <document-id>
plume --project <book> library find "Who repaired the lamp?"
plume --project <book> library renew <document-id> lighthouses-2.pdf
plume --project <book> library locate <document-id>
plume --project <book> library remove <document-id> --accept
```

`find` calls no model. `remove` deletes the copies that Plume keeps, not your own file. [Format](design-notes.md#authors-documents)

## Preview change impact

Use `catalog propose --entity …`, `decision propose --decision …`, or `canon propose --id …` to create a successor to an approved record. Leave it pending. Put the candidate IDs and their exact revision UUIDs and SHA-256 hashes in a request file. For an entity, use the candidate inbox ID. For decisions and canon records, use the stable record ID and its pending revision. For a fact, use `{"kind": "fact", "assertion_id": …, "revision": …}` with the correction proposed in the desktop fact inspector or a saved successor revision.

```json
{
  "schema_version": 1,
  "candidates": [
    {"kind": "entity", "candidate_id": "<candidate UUID>",
     "revision": {"id": "<revision UUID>", "sha256": "<revision SHA-256>"}},
    {"kind": "decision", "decision_id": "<decision UUID>",
     "revision": {"id": "<revision UUID>", "sha256": "<revision SHA-256>"}},
    {"kind": "canon", "record_id": "<canon record UUID>",
     "revision": {"id": "<revision UUID>", "sha256": "<revision SHA-256>"}}
  ]
}
```

```sh
plume --project <book> change-impact preview change.json --allow-private
plume --project <book> change-impact show <change-sha256> --allow-private
```

The preview returns a report hash. The report shows the frozen before and after definitions, exact dependency paths, candidate name mentions, and coverage gaps. A matching name is a lead for author review. Homonyms list the possible catalog identities. Set `scan_documents` to a list of document UUIDs to restrict the mention scan. The optional `limits` object controls `dependency_depth`, `dependency_edges`, `manuscript_bytes` and `mentions`. `show` marks the report `stale` when its base or candidates have changed. The preview is read-only for manuscript and canon. [Change impact format and coverage](design-notes.md#local-change-impact-previews)

For timing and revelation previews created with `canon propose`, change the event's `story_time` or the record's `visibility` and preserve the entry, authority, evidence and dependencies. The report evaluates affected precedence links and compares registered foreshadowing with the reader disclosure scene. Approximate, same-scene or stale inputs can leave a check unresolved. [Continuity preview rules](design-notes.md#local-change-impact-previews)

### Run a local semantic scan

Start from the hash of a current deterministic preview. Use `inspect --json` to find the chapter's document UUID. Prepare and review a plan before approving its checksum. Ctrl+C cancels a running scan. The result carries the original plan, verified quotes, recorded provider usage where available, and coverage gaps. Findings are possible impacts for author review. [Semantic scan format](design-notes.md#local-semantic-impact-scans)

```sh
plume --project <book> change-impact semantic-plan <change-sha256> --document <chapter-uuid> --model <local-model-id> --allow-private
plume --project <book> change-impact semantic-run --approve <plan-sha256> --allow-private
plume --project <book> change-impact semantic-show <result-sha256> --allow-private
```

### Stage grouped repairs

Bind a plan to a current `change_sha256`. Use distinct group UUIDs, your rationale for each group, and `selected`, `rejected` or `deferred` for its disposition. `requires` lists prerequisite group UUIDs. Use `inspect --json` for the exact document, revision, scene and block identifiers and hashes.

For `replace_block`, `insert_before` and `insert_after`, provide the block UUID, its SHA-256 in `expected_before_hash`, and the replacement or insertion `text`. An insertion must form its own Markdown block. For `delete_block`, supply the block UUID and hash. For `replace_scene`, use the scene UUID and scene hash with nonempty `text`. A scene replacement takes the entire repair scope for that scene and must be the only operation in its patch.

```json
{
  "schema_version": 1,
  "change_sha256": "<impact report SHA-256>",
  "groups": [{
    "id": "<group UUID>",
    "title": "Update the first mention",
    "rationale": "Use the name chosen for this chapter.",
    "disposition": "selected",
    "requires": [],
    "patches": [{
      "document_id": "<document UUID>",
      "scene_id": "<scene UUID>",
      "proposal": {
        "schema_version": 1,
        "base_revision_id": "<revision UUID>",
        "base_revision": "<revision SHA-256>",
        "operations": [{
          "op": "replace_block",
          "block_id": "<block UUID>",
          "expected_before_hash": "<block SHA-256>",
          "text": "Nora attends the meeting.\n"
        }]
      }
    }]
  }]
}
```

```sh
plume --project <book> change-impact repair-stage repair.json --allow-private
plume --project <book> change-impact repair-show <stage-sha256> --allow-private
plume --project <book> change-impact repair-cancel <stage-sha256> --allow-private
```

Staging renders selected edits together. **Structure validated · Open issues remain** means the combined text passed the scope, hash, lock and structure checks. The review still shows partial impact coverage, evidence that needs rebinding, and unresolved findings. [Grouped repair format](design-notes.md#grouped-repair-staging)

### Commit or revert staged manuscript repairs

Review the exact stage and its remaining issues. Commit requires that stage's SHA-256 and explicit acceptance of open issues. Revert requires the committed stage and its exact `receipt_sha256`. Revert produces new revisions using the original snapshots and refuses a changed or locked chapter.

```sh
plume --project <book> change-impact repair-commit <stage-sha256> --author Author --accept-open-issues --allow-private
plume --project <book> change-impact repair-revert <stage-sha256> --commit <receipt-sha256> --author Author --accept --allow-private
plume --project <book> recover
```

Add `--activate-worldbuilding` to `repair-commit` to activate a stage’s reviewed entity, canon-record, and book or universe decision successors with the manuscript repairs. `--activate-decisions` remains available for stages containing only decisions. Plume rebinds a reference to a selected successor when its original revision ID and checksum match the reviewed base. External references must remain current. Cyclic dependencies and changed or ambiguous evidence require fresh review. Checked revert restores the prior definitions as new approved revisions. Linked translation term and publication approvals can become stale, while historical approvals and exports remain available.

Use `recover` after an interrupted transaction. Recovery can finish a partially published group from verified snapshots. If a working file contains a competing edit before the manifest commits, Plume preserves the file and journal for review. [Transaction and recovery format](design-notes.md#grouped-manuscript-transactions)

## Configure a translation track and approve its source

Copy the [synthetic track rules](../fixtures/translation/track.json) to `translations/en-GB/track.json` inside the project and adapt them to your translation policy. The rules record whether native review is required, whether provisional terms can be used, and which decision priorities block progress. Keep the track's Markdown policy and style guide, glossary and decisions alongside the rules. For a separate edition, use `translations/en-GB/editions/revised-edition/` and pass `--track revised-edition` to intake.

Use `inspect --json` to get the document ID, current revision ID and SHA-256 after reviewing the source. Approve that revision and regenerate its intake packet.

```sh
plume --project target/demo-book translation approve-source --document <document-id> --revision <revision-id> --sha256 <source-sha256> --actor Author --accept
plume --project target/demo-book translation intake --chapter 1 --target en-GB
```

The approved source status carries across translation tracks for that exact revision. [Track and approval format](design-notes.md#translation-tracks-and-source-approval)

## Review and approve translation terms

Use the [synthetic glossary](../fixtures/translation/glossary.json) as a template for `translations/en-GB/glossary.json`. List the canonical source form first, then any aliases, inflections or derivatives. List the preferred target form first, followed by allowed variants. Use a new `revision_id` when changing a reviewed definition and keep its `entry_id` stable. An optional `naming_decision` links the entry to a Decision Registry ID and its exact `revision` pair.

```sh
plume --project target/demo-book translation terms --target en-GB
plume --project target/demo-book translation approve-term --target en-GB --entry <entry-id> --revision <revision-id> --sha256 <term-sha256> --actor Author --accept
plume --project target/demo-book translation intake --chapter 1 --target en-GB
```

Intake lists matched terms with exact source ranges and flags conflicting matches and unresolved terms at configured blocking priorities. It also suggests capitalized words for human review. Add `--track revised-edition` to inspect, approve, or inventory a named edition independently. Legacy `glossary.tsv` can still be recorded as an input. Use `glossary.json` for term matching and approvals. [Glossary and approval format](design-notes.md#translation-glossary-and-terminology-inventory)

## Align a translation draft and curate an example

Use the source document ID, revision ID and SHA-256 from intake to import a target Markdown file. The result gives you the `source` and `target` bindings and the target's block IDs. Use `--base <target-revision-id> --base-sha256 <target-sha256>` to import a successor to the current draft. `draft show` accepts `--revision` to retrieve a historical draft.

```sh
plume --project target/demo-book translation draft import draft.md --target en-GB --document <source-document-id> --source-revision <source-revision-id> --source-sha256 <source-sha256>
```

Create an `alignment.json` with `schema_version` set to `1`, the returned `source` and `target` bindings, and `groups` in source order. Each group has a stable UUID in `group_id` and ordered `source_blocks` and `target_blocks` arrays. Give split, merged, skipped, added or reordered groups a `rationale`. Use `reordered: true` when a group goes back to earlier target blocks. Target-only additions require `--accept-additions <review-sha256> --actor Author` when recording the plan. Mechanical coverage is separate from the bilingual audit of meaning.

```sh
plume --project target/demo-book translation align check alignment.json --target en-GB
plume --project target/demo-book translation align record alignment.json --target en-GB
plume --project target/demo-book translation calibration approve --target en-GB --alignment <alignment-sha256> --group <group-id> --provenance "Chapter 1 author draft" --rights "Original author text" --tag pacing --actor Author --accept
plume --project target/demo-book translation calibration list --target en-GB --tag pacing
```

Calibration lookup returns approved passages tied to their exact snapshots. Use `--include-stale` to inspect historical examples when either revision or the track's policy inputs have changed. [Draft and alignment format](design-notes.md#target-drafts-alignment-and-calibration)

## Audit, repair and publish a translation

Prepare the recorded alignment to get the review SHA-256, exact group passages, required reviewer roles, and any intake or terminology blockers. Write one audit JSON file for each required role. Use `schema_version: 1`, the returned `review_sha256`, the `role`, the ordered `reviewed_groups` UUIDs, and a `findings` array. Use `bilingual`, `private_continuity`, or `native_literary` for the role. Each finding has an `id`, `group_id`, `category`, `severity`, `rationale`, and the exact `source` or `target` reference that supports it. An omission finding requires a source reference.

```sh
plume --project target/demo-book translation pilot prepare --target en-GB --alignment <alignment-sha256>
plume --project target/demo-book translation pilot audit bilingual.json --target en-GB --alignment <alignment-sha256> --actor Reviewer --accept
```

For a repair, write `repair.json` with `schema_version: 1`, the `audit_sha256`, `finding_id`, exact `target` span reference, and `replacement` text. Preview it with `translation pilot repair repair.json --target en-GB`. Apply it by repeating the command with `--accept <repair-review-sha256> --actor Author`. Align the new target revision and record fresh audits. To correct an audit on the same pair, include the old audit hashes in `supersedes` and explain the correction in `revision_reason`.

```sh
plume --project target/demo-book translation pilot finalize --target en-GB --alignment <alignment-sha256> --audit <bilingual-audit-sha256> --audit <continuity-audit-sha256> --audit <native-audit-sha256>
plume --project target/demo-book translation pilot approve --target en-GB --candidate <candidate-sha256> --actor Author --accept
plume --project target/demo-book translation pilot publish chapter-en-GB.md --target en-GB --approval <approval-sha256> --accept
```

Include the native audit when the track requires it. Finalization refuses blocking and major findings. Approval requires `--waive <finding-id>` for each remaining minor or advisory finding and a `--waiver-rationale`. Publication verifies the approvals again and exports the approved Markdown bytes. [Artifact and approval format](design-notes.md#manual-translation-audit-repair-and-publication)

To see which translated passages a change touches, pass the hash of a change impact preview. Leave out `--change` to list what approved corrections left to check. Words that only one edition uses can be linked to an approved fact.

```sh
plume --project target/demo-book translation facts impact --change <change-sha256> --allow-private
plume --project target/demo-book translation facts show --target en-GB --alignment <alignment-sha256> --allow-private
plume --project target/demo-book translation facts link --target en-GB --alignment <alignment-sha256> --group <group-id> --assertion assertion.json --quote "girl of fourteen" --rationale "Names her age." --actor Author --accept
plume --project target/demo-book translation facts unlink <link-sha256> --target en-GB --actor Author
```

## Preview a bounded translation request

Use `translation context` to preview a draft request for a source scene or an aligned group, or to preview a bilingual audit for an aligned group. The request carries the exact selected passages, track rules and matching approved terms. Bilingual audits also carry the exact selected target passages.

```sh
plume --project target/demo-book translation context --target en-GB --chapter 1 --scene 2 --budget 12000
plume --project target/demo-book translation context --target en-GB --alignment <alignment-sha256> --group <group-id> --mode bilingual-audit --budget 12000
plume --project target/demo-book translation calibration list --target en-GB --query "Maëlle reconnaît le signal"
```

The budget measures compact request JSON in UTF-8 bytes. `--block <block-id>` narrows a scene draft request if needed. Optional preceding passages and up to one earlier, relevant calibration example are included when they fit. Set `--examples 0` to omit examples or supply a higher limit. Calibration lookup ranks exact source matches ahead of lexical matches. [Request and budget format](design-notes.md#bounded-translation-requests)

## Stage and accept a translation response

Save a draft context preview as UTF-8 JSON. Review the request and write or save its target response in a UTF-8 Markdown file. Stage that response using the preview's `request_sha256`.

```sh
plume --project target/demo-book translation context --target en-GB --alignment <alignment-sha256> --group <group-id> --budget 12000 > context.json
plume --project target/demo-book translation draft stage response.md --target en-GB --context context.json --request <request-sha256>
plume --project target/demo-book translation draft proposal <proposal-sha256> --target en-GB
plume --project target/demo-book translation draft accept <proposal-sha256> --target en-GB --actor Author --accept
```

An aligned group can replace contiguous blocks within one target scene. The proposal shows the exact bytes it will replace, including an inherited final line ending when needed. Acceptance creates a target revision that you can align and audit. For a source-only scene or block, acceptance records a fragment for chapter assembly. Review the saved proposal to recover its Markdown for assembly and import. [Draft proposal and acceptance format](design-notes.md#scoped-draft-responses)

## Refine a target-language selection

In the desktop Translation workspace, open a current alignment, select text in the saved target group and choose **Draft sessions**. Preview the selected target and frozen aligned source, save and refine alternatives, then apply the chosen draft.

For the CLI, `author pin-target` accepts a JSON specification with `track` containing `target` and `edition`, a `buffer` containing the target revision binding, alignment digest, group ID and exact group text, and `selection_utf16` containing `start` and `end` in the group's editor coordinates. Use the returned `scope_sha256` for both `scope` and `target_read_sha256` in the session specification, along with the instruction, constraints and budget.

```sh
plume --project target/demo-book author pin-target --spec target-pin.json
plume --project target/demo-book author start-target --spec target-session.json
plume --project target/demo-book author preview <session-id> --mode draft
plume --project target/demo-book author stage <session-id> --mode draft --approve <approval-sha256> --from draft.md
plume --project target/demo-book author apply-target <session-id> --proposal <chosen-sha256> --result <result-sha256> --buffer target-buffer.json --accept
```

Save the exact `buffer` object from the pin specification in `target-buffer.json`. Use `author preview --mode refine` and `author stage --mode refine` for follow-ups, and `author select` or `author reject` for alternatives. Apply returns the new target revision and the reconciled alignment. An alignment with target-only additions returns a pending plan and review digest for `translation align record --accept-additions <review-sha256> --actor <author>`. Audit the new pair and obtain a new approval before publishing. [Target-language session format](design-notes.md#target-language-draft-sessions)

## Search published translation memory

Search source-language text to find its aligned passages in approved publications for a track. The results list exact matches, then phrase matches, then related groups by word overlap. Each result includes the original source and target passages and their revision and publication references.

```sh
plume --project target/demo-book translation memory search "Maëlle reconnaît le signal" --target en-GB --limit 5
```

Add `--track revised-edition` to search a named edition. Use `--include-stale` to inspect historical evidence after the source, target or review inputs have changed. [Publication lookup and ranking](design-notes.md#published-translation-memory)

## Preview context for an editorial task

Put the project's typography and style rules in `STYLE.md`. A nonempty `BOOK.md` is also included as editorial policy when present. Use `inspect --json` to find the block IDs.

```sh
plume --project target/demo-book context build --task proofread --chapter 1 --scene 2 --block <block-id> --budget 6000 --dry-run
plume --project target/demo-book context build --task literary_review --chapter 1 --scene 2 --query "Maëlle" --budget 6000 --dry-run
plume --project target/demo-book context build --task rewrite_scene --chapter 1 --scene 2 --character-state scene-state.json --budget 6000 --dry-run
```

Proofreading requires exact selected blocks. Literary review requires the full scene and can retrieve earlier prose and a source-linked scene summary. Use `--pin <block-id>` to require supporting evidence from this chapter through the selected scene and `--exclude <block-id>` to remove optional evidence. The packet reports why items were included or excluded. The mock budget counts the serialized request in UTF-8 bytes. [Context packet rules](design-notes.md#editorial-context-packets)

Scene rewriting requires the full scene, its passage locks, and an author-supplied character state file. Copy the chapter's `document_id`, the current revision's `id` and `sha256`, and the selected scene's `id` from `inspect --json`. Use one entry per character whose state matters to the rewrite. Use `"characters": []` when no character state is needed. The command rejects state from a different revision or scene.

```json
{
  "schema_version": 1,
  "document_id": "<chapter document_id>",
  "revision_id": "<current revision id>",
  "revision_sha256": "<current revision sha256>",
  "scene_id": "<selected scene id>",
  "characters": [
    { "name": "Maëlle", "state": "Knows the platform number. Has yet to read the letter." }
  ]
}
```

## Preview a specialist review offline

The CLI lists the same built-in and project-local roles with `plume --project <book> specialist catalog`. A project-local definition with a built-in ID overrides that preset.

Place a role definition under `specialists/<role-id>.json` in the project. The [Stylist fixture](../fixtures/specialists/stylist.json) uses `specialists/editorial.stylist.json`. Set the preview's project UUID from `narrative.toml`, copy the exact scene from `knowledge scene`, and select an approved decision revision for editorial intent. `selection` uses absolute UTF-8 byte offsets in the saved chapter. For a full-scene review, use `review_scene` and omit `selection`.

```json
{
  "schema_version": 1,
  "project_id": "<project UUID>",
  "task": "review_selection",
  "audience": "author",
  "scene": {
    "source": {"document_id": "<document UUID>", "revision_id": "<revision UUID>", "sha256": "<revision SHA-256>"},
    "scene_id": "<scene UUID>"
  },
  "selection": {"start": 120, "end": 203},
  "instruction": "Check the dialogue rhythm.",
  "intent": [{"id": "<decision UUID>", "revision": {"id": "<approved revision UUID>", "sha256": "<approved SHA-256>"}}],
  "budget": {"input_cap": 5000, "context_window": 7000, "output_reserve": 800}
}
```

```sh
plume --project <book> context specialist --role editorial.stylist --spec preview.json --dry-run --allow-intent
```

Opt into eligible optional context with `--allow-style` or `--allow-prose-context`. Pass exact `SourceRef` objects in `voice_examples` to request examples from earlier in the selected scene. The preview reports the role and source bindings, effective permissions, estimated input and any omitted context. [Specialist packet contract](design-notes.md#specialist-dry-run-packets)

To share that packet with a local MCP client, reuse the spec and permission flags and pass the preview's `request_sha256`.

```sh
plume --project <book> mcp serve-specialist --role editorial.stylist --spec preview.json --allow-intent --approve-request <request_sha256>
```

Add `--allow-submit` to let the client stage evidence-linked findings. Use `specialist show <run-id>` to open a submitted review locally. [Specialist MCP grants](ai-connections.md#scoped-specialist-review)

### Review Stylist findings and stage a repair

Pass the preview's `request_sha256` and reuse its permission flags. An offline mock reply contains `schema_version` set to `1` and a `findings` array of `quote` and `comment` objects. Choose unique quotes within the selected text. `specialist show` reopens the exact evidence and review history.

```sh
plume --project <book> specialist run-mock --role editorial.stylist --spec preview.json --allow-intent --approve-request <request_sha256> --reply findings.json
plume --project <book> specialist decide <run-id> --finding <finding-id> --disposition intentional --reason "Keep the repetition."
plume --project <book> specialist show <run-id>
```

Use `accept`, `intentional`, `dismiss` or `defer` for each finding. To prepare a repair, record `accept` for that finding and pass the decision receipt `id` with the replacement Markdown. Inspect the returned before and after text before applying it with a separate acceptance and the exact `result_sha256`. A stale run remains readable through `specialist show`. [Durable review and repair contract](design-notes.md#durable-stylist-reviews-and-repairs)

```sh
plume --project <book> specialist propose-repair <run-id> --finding <finding-id> --decision <receipt-id> --from replacement.md
plume --project <book> specialist apply-repair <run-id> --repair <repair-id> --result <result-sha256> --accept
```

## Preview context for interactive authoring

Use `patch pin-range --chapter 1 --start-utf16 10 --end-utf16 20` to pin a selection. Use equal offsets for a caret, `--scene` for scene-relative editor offsets, or `--buffer` to supply the unsaved editor text. To reserve a new unit, run `create chapter` or `create scene` with its placement arguments and omit `--from`.

Save a context specification as UTF-8 JSON. This example uses a creation grant and needs only the new-unit brief. The project UUID is in `narrative.toml`.

```json
{
  "schema_version": 1,
  "project_id": "<project UUID>",
  "profile": "generate",
  "instruction": "Draft an opening scene in which Maëlle notices a missing signal.",
  "grant": { "kind": "creation", "sha256": "<grant_sha256>" },
  "read_scope": { "scenes": [], "audience": { "kind": "reader" }, "references": [] },
  "budget": { "input_cap": 6000, "context_window": 8000, "output_reserve": 1200 }
}
```

```sh
plume --project target/demo-book context author --spec author-context.json --dry-run
```

For `selection` or `continue`, use a `range` grant with `scope_sha256` from `patch pin-range` and explicitly authorize reading that snapshot in `target_read_sha256`. Supporting scenes and approved canon need their own exact read grants and cutoff. `refine` takes a local session and its exact staged candidate. The preview reports the request, included evidence and anything omitted for budget. [Authoring context format and scope](design-notes.md#authoring-context-dry-runs)

To start a persistent range session from the command line, save `session.json` with `scope` and `target_read_sha256` set to the pinned range digest, an `instruction`, and the same three `budget` fields shown above. Optional `constraints` and `references` are arrays of strings. Existing evidence uses a separate `read_scope`.

```sh
plume --project target/demo-book author start --spec session.json
plume --project target/demo-book author preview <session-id> --mode draft
plume --project target/demo-book author stage <session-id> --mode draft --approve <approval-sha256> --from draft.md
plume --project target/demo-book author inspect <session-id>
```

Use the same mode and follow-up instruction for preview and staging. `author select` chooses an alternative by its exact proposal digest. `author apply --help` shows the acceptance arguments. Its JSON buffer contains `saved` with the exact document and revision binding, `scene_id` for a scene view or `null` for a chapter view, and the current `text`. [Saved authoring sessions](design-notes.md#saved-selection-and-continuation-sessions)

After applying a manuscript draft, choose **Review edit consequences** in the desktop session. You can open the private continuity details or prepare an extraction plan for the changed scenes. Approve the saved plan in Extraction to run it. Use reviewed extraction evidence to propose intentional canon changes through Change Impact. [Post-edit review and disclosure rules](design-notes.md#post-edit-extraction-and-continuity)

```sh
plume --project target/demo-book author impact <session-id>
plume --project target/demo-book author impact <session-id> --allow-private
plume --project target/demo-book author reextract <session-id>
```

For accepted chapter and scene generation, use `generate impact` or `generate reextract` with `--proposal <accepted-sha256>`.

```sh
cargo test -p plume-cli --locked --offline --test demo offline_authoring_acceptance
```

The offline demo builds a synthetic chapter from a brief, resumes an interrupted scene, recovers saved dialogue refinements, and checks extraction and translation status after an accepted edit. [Offline authoring acceptance](design-notes.md#offline-authoring-acceptance)

## Run a reviewed request with OpenAI

Set the Responses model ID and its advertised context window. `context run` previews the request locally and prints an `approve_request` digest for the exact request and evidence. Set `OPENAI_API_KEY` in your environment to execute a request. Run the same command with `--approve-request <digest>` in place of `--dry-run` to send it. The CLI prints the result as JSON and writes per-attempt usage receipts under `.narrative/usage/`. Press Ctrl+C to cancel locally. OpenAI may still charge for a request it already received. [Provider and receipt format](design-notes.md#remote-editorial-requests-and-usage)

```sh
plume --project target/demo-book context run --task literary_review --chapter 1 --scene 2 --model <model-id> --context-window <model-context-tokens> --max-output-tokens 1024 --budget 6000 --dry-run
```

## Connect a local AI client

Plume can serve a selected scene to an MCP client that supports local stdio. The client handles inference through its own account and supported plan. Check [execution routes and eligibility](ai-connections.md) for the status of direct ChatGPT plan usage in Plume.

Use `plume --project <book> inspect --json` to get the document UUID, current revision UUID, SHA-256 and scene UUID. Configure the client to launch the following command as a stdio subprocess with the exact scene you want to share.

```sh
plume --project <book> mcp serve --document <document-id> --revision <revision-id> --sha256 <revision-sha256> --scene <scene-id> --budget 8192
```

`search_manuscript` returns matching source spans, `get_scene` pages through exact UTF-8 bytes, and `build_context` compiles a bounded scene-review packet. The server requires a new grant after the selected revision changes. The budget limits the compact evidence returned per call. Stderr receipts report the evidence hash and byte count and label external inference usage as unknown. The local protocol tests use synthetic manuscripts. [MCP stdio transport](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#stdio)

To give the client more access, add the relevant flags to that scene grant.

- `--allow-entity <id>@<revision-id>@<sha256>` and `--allow-decision <id>@<revision-id>@<sha256>` enable `query_canon` for the specified entries. Use `catalog list` or `decision list` to find the active revisions. Decisions must be approved and reader-visible. Entry metadata should be appropriate for the scene you are sharing.
- `--allow-patch` lets the client submit a patch candidate. Use `patch inspect <patch-id> --json` to read the diff, then `patch apply <patch-id> --accept` to apply the reviewed patch.
- `--allow-issue` lets the client submit issues anchored to a `source_ref` from `search_manuscript`. Use `mcp issues list`, `mcp issues inspect <issue-id>`, and `mcp issues accept <issue-id>` or `mcp issues reject <issue-id>` to review them.
- `--allow-translation en-GB` enables `translation_status`, `prepare_translation` and `get_term` for that scene and target locale. Add `--translation-edition <name>` to select a named edition. Pass an `entry_id` or a complete `source_form` to `get_term` for approved forms and exact scene occurrences. Both `prepare_translation` and `get_term` return a `next_cursor` when more results are available. [Scoped terminology contract](ai-connections.md#scoped-terminology)

The two submission grants are independent. MCP returns candidate receipts, and the author uses Plume's CLI for decisions. [Canon and candidate contract](ai-connections.md#scoped-canon-and-candidates)

### Share an authoring preview with an MCP client

Use the session ID and `approval_sha256` from `author preview` or `generate preview` to configure the client. A range grant uses the same `--mode` and optional `--instruction` as its local preview. The server is read-only by default. Add `--allow-submit` to let the client stage one draft on that preview.

```sh
plume --project <book> mcp serve-authoring --grant range:<session-id>@<approval-sha256> --mode refine --allow-submit
plume --project <book> mcp serve-authoring --grant generation:<session-id>@<approval-sha256> --allow-submit
```

Use `author inspect` or `generate inspect` to reopen the submitted draft. Select and review a range draft in Plume before applying it, or use `generate review` for a new scene or chapter. Reconnect with a fresh preview for the next turn. [Scoped authoring tools](ai-connections.md#scoped-authoring-previews-and-drafts)

Run the local Codex compatibility check from PowerShell after building the CLI. The probe creates a synthetic project and an isolated client configuration under `target/`, then exercises the MCP tools directly through Codex App Server. [Compatibility evidence](ai-connections.md#codex-compatibility) · [Codex MCP configuration](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)

```powershell
cargo build -p plume-cli --locked --offline
node tools/check-codex-mcp.mjs (Get-Command codex).Source
```

## Compare the synthetic editorial baselines

```sh
plume --project target/demo-book benchmark run --suite editorial --json
```

The paired suite uses a bundled synthetic manuscript for proofreading and scene rewriting. The default report shows local input estimates. Add `--live --model <model-id> --context-window <model-context-tokens>` to send the same six synthetic cases to OpenAI and capture the provider's usage. The project path supplies the live ledger location. [Benchmark method and first offline run](design-notes.md#synthetic-editorial-baseline)

## Extract scene candidates offline

Preview one scene and copy its `request_sha256` to run deterministic mention matching. Use the same `--budget` and `--output-cap` on both commands if you change the defaults. Add `--reply <file.json>` to validate mock mention, claim and event candidates against the preview's numbered blocks.

```sh
plume --project target/demo-book extract prepare --chapter 1 --scene 2
plume --project target/demo-book extract run-mock --chapter 1 --scene 2 --request <request_sha256>
plume --project target/demo-book benchmark run --suite extraction --json
```

The local result includes exact evidence references, unresolved identities and candidates pending author review. An identical run reuses the cached scene artifact. The bundled X01–X02 benchmark starts with an empty bible and verifies the expected candidate fields, evidence hashes and cache reuse. [Scene extraction format and fixtures](design-notes.md#scene-extraction-mock-baseline)

After a source edit, pass the old result's `artifact.result.dependency_fingerprint` to `extract status` to see whether that scene needs fresh evidence work.

```sh
plume --project target/demo-book extract status --chapter 1 --scene 2 --previous <dependency-fingerprint>
```

## Bootstrap a candidate story bible offline

Prepare a plan for the whole manuscript or repeat `--chapter <n>` to select chapters. Copy `plan.id` and `plan_sha256` from the preview.

```sh
plume --project target/demo-book extract bootstrap prepare
plume --project target/demo-book extract bootstrap run-mock <id> --approve <plan_sha256> --max-scenes 1
plume --project target/demo-book extract bootstrap inspect <id>
```

Repeat the run to resume from the saved scene checkpoints. Supply `--replies <file.json>` with fixture replies keyed by planned scene UUID. Scenes without a reply use deterministic catalog mention matching. Use `review-identity <id> --candidate <sha256> --keep-separate` or `--link-to <catalog-entity-id>` to record an exact identity choice for an unresolved mention. After indexing changed source, use `extract bootstrap refresh <id>` and run the new plan with its own digest. The report shows the current candidates, old evidence and coverage. [Bootstrap format and acceptance evidence](design-notes.md#candidate-story-bible-bootstrap)

### Stage a byte-addressed mock reply

For a local schema v2 fixture, copy the plan ID, scene UUID and request SHA-256 from the saved plan. A reply is a JSON object with `schema_version` set to `2` and a `candidates` array. Use each numbered block from `extract prepare` to compute the offsets. Every anchor uses `block`, `start` and `end`. Offsets count UTF-8 bytes from the start of the block, and `end` is exclusive. If block 1 begins with `Maëlle`, this example anchors that name across seven bytes.

```json
{
  "schema_version": 2,
  "candidates": [{
    "finding": {"kind": "claim", "category": "characters_and_mentions",
      "subject": {"block": 1, "start": 0, "end": 7}, "predicate": "presence",
      "object": {"kind": "boolean", "value": true}, "negated": false},
    "epistemic_status": "observation",
    "story_time": {"kind": "unknown"},
    "evidence": [{"anchor": {"block": 1, "start": 0, "end": 7},
      "attribution": {"kind": "unknown"}}]
  }]
}
```

```sh
plume --project <book> extract bootstrap stage-addressed-mock <plan-id> --scene <scene-id> --request <request-sha256> --reply reply.json
plume --project <book> extract coverage <plan-id>
```

Coverage shows `partial` when individual records are rejected, with their record numbers and reasons. Valid candidates go through the usual review commands. To stage a corrected reply for the same scene, create a new run. The local cache keeps the original response with the checkpoint. [Adapter and coverage contract](design-notes.md#byte-addressed-mock-extraction)

## Review extraction evidence

When the project has saved extraction plans, open **Story Bible → Advanced → Other suggestions** in the desktop to inspect one, jump to an exact source passage and queue dispositions. Preview the group before recording the review. The CLI provides the same review and source checks.

```sh
plume --project target/demo-book extract generate --chapter 1
plume --project target/demo-book extract coverage <id>
plume --project target/demo-book extract reconcile <id>
plume --project target/demo-book extract candidate <id> <candidate-sha256>
plume --project target/demo-book extract validate <id>
plume --project target/demo-book extract update <id>
```

In `review.json`, supply `schema_version: 1`, an `author` and an `actions` array. Each action needs `candidate_sha256` and a disposition with `kind` set to `approve`, `edit_and_approve`, `reject` or `defer`. An edit includes a `replacement` candidate with numbered exact evidence quotes. Actions may also include a `reason`.

```sh
plume --project target/demo-book extract review preview <id> --spec review.json
plume --project target/demo-book extract review apply <id> --spec review.json --approve <approval_sha256>
plume --project target/demo-book extract review history <id>
```

To propose a canon change from current approved evidence, create a JSON spec with `schema_version: 1`, `author`, `record_id`, the exact approved `base` revision, and the complete successor `definition`. In `evidence`, list each `candidate_sha256` and its `review_sha256`. Get the hashes and exact source spans from `extract candidate`. Submit the spec locally and use the returned revision in a Change Impact request. Stage the repair and explicitly activate the successor with `repair-commit --activate-worldbuilding`. [Reviewed extraction and canon refactoring](design-notes.md#reviewed-extraction-and-canon-refactoring)

```sh
plume --project target/demo-book extract refactor-propose <id> --spec successor.json --allow-private
```

To grant an external client one scene, copy the scene UUID and `request_sha256` from the saved plan. This stdio server offers paginated source and coverage reads. Add `--allow-submit` to let the client send a version 1 candidate reply for author review. [Extraction review](design-notes.md#extraction-review) · [Scoped extraction tools](ai-connections.md#scoped-extraction-packets-and-candidates)

```sh
plume --project target/demo-book mcp serve-extraction --run <id> --scene <scene-uuid> --request <request_sha256>
```

Run the three-chapter offline acceptance demo to exercise the full import, review and refresh flow. [X01–X06 acceptance evidence](design-notes.md#import-to-reviewed-bible-acceptance)

```sh
cargo test -p plume-cli --locked --offline --test demo import_to_reviewed_bible_acceptance
```

## Save and resume a scene review

`workflow prepare` freezes the scene, rules, and supporting evidence and prints the saved plan. Copy `workflow.id` from the output. The default mock run saves an empty findings list so you can exercise the workflow offline. `workflow inspect` shows the stored result after restart. Add `--context` to include the original request.

```sh
plume --project target/demo-book workflow prepare --chapter 1 --scene 2 --budget 6000
plume --project target/demo-book workflow run <workflow-id>
plume --project target/demo-book workflow inspect <workflow-id> --context
```

For a remote review, prepare with `--model <model-id> --context-window <model-context-tokens>`, review the packet, then run with `--approve-plan <workflow.plan_sha256>` and `OPENAI_API_KEY` set. Valid findings include an exact quote and its byte range in the frozen revision. Use `workflow cancel <workflow-id>` to cancel a pending or active review, or Ctrl+C while running a remote review. Re-running an interrupted workflow checks its inputs again before starting a new attempt. [Workflow and result format](design-notes.md#persisted-editorial-workflows)

To use a running llama.cpp server on this machine, choose its model alias and context window. Review the saved context before approving the local run. The server receives the scene evidence over loopback. If it requires a key, set `PLUME_LOCAL_API_KEY`; Plume sends it as `Authorization: Bearer` and never stores it in the project. [Local routing](ai-connections.md#workflow-routing-and-recovery)

```powershell
plume --project target/demo-book workflow prepare --chapter 1 --scene 2 --budget 6000 --local-endpoint http://127.0.0.1:8080 --model <local-model-alias> --context-window 8192
plume --project target/demo-book workflow run <workflow-id> --approve-plan <workflow.plan_sha256>
```

For a saved subscription checkpoint, `workflow prepare-metered-recovery <workflow-id> --model <model-id> --context-window <tokens>` prepares a metered preview and preserves the previous checkpoint. Review the new plan and pass its digest to `workflow run --approve-plan` to authorize metered API usage. Direct subscription sign-in in Plume remains gated. [Recovery contract](ai-connections.md#workflow-routing-and-recovery)

## Stage a proofreading or rewrite patch

Use `--task proofread` with one or more `--block` IDs from the selected scene, or `--task rewrite_scene` with a revision-bound `--character-state` file. A rewrite plan saves the exact character-state file as evidence for later resume. Prepare with the remote model options above to get model-generated edits. The default mock exercises the workflow with an unchanged manuscript.

```sh
plume --project target/demo-book workflow prepare --task proofread --chapter 1 --scene 2 --block <block-id> --budget 6000 --model <model-id> --context-window <model-context-tokens>
plume --project target/demo-book workflow prepare --task rewrite_scene --chapter 1 --scene 2 --character-state scene-state.json --budget 6000 --model <model-id> --context-window <model-context-tokens>
plume --project target/demo-book workflow run <workflow-id> --approve-plan <workflow.plan_sha256>
```

A valid change produces `needs_review` and includes `patch.patch_id` with the exact before and after text. Inspect the proposal and apply it only when you accept the edits. The proposal targets the exact manuscript revision, and acceptance rechecks the current revision and passage locks.

```sh
plume --project target/demo-book patch inspect <patch-id>
plume --project target/demo-book patch apply <patch-id> --accept
```

Edit imported Markdown in `manuscript/`, then run `plume --project <book> index` to record the changes and refresh the search index. Until you record a change, search uses the latest recorded revision. `inspect --json` shows revision history, document IDs and identity diagnostics. Chapters start in import order. Chapter and scene numbers start at 1.

Small edits can retain a block ID when unchanged neighbors establish its place. The edited bytes get a new hash and revision. `inspect` shows plausible matches that need review. [Identity rules](design-notes.md#parsing-and-identity)

Run `plume --project <book> watch` to record settled external edits and refresh search automatically. Polling defaults to 500 ms and can be set with `--interval-ms`. Press Ctrl+C to stop the watcher. [Watching and settling rules](design-notes.md#watching-external-edits)

Search matches a phrase within one Markdown block and is case-insensitive and accent-insensitive for Latin text. The JSON result includes an exact source reference for the full block and a preview of its first 240 Unicode characters. Use `--limit` to set the maximum results, up to 100. The SQLite cache is local to the project and can be rebuilt from the stored snapshots. [Search format and behaviour](design-notes.md#local-manuscript-search)

## Rename or reorder chapters

Use the chapter's `document_id` from `inspect --json`.

```sh
plume --project target/demo-book chapter rename <document-id> --to "La gare.md"
plume --project target/demo-book chapter move <document-id> --to 2
```

Use `chapter rename <document-id> --to "La gare.md" --adopt` if you already renamed the file outside the app. Adoption requires the old filename to be absent and the new file to match the recorded revision. Use `recover` to resume an interrupted managed rename. [Rename and order rules](design-notes.md#chapter-filenames-and-order)

## Stage a new chapter or scene

Use the document, revision and scene IDs from `inspect --json`. Choose `--first` or pass the exact predecessor with `--after`. Stage the Markdown, review the returned insertion and placement, then accept the `proposal_sha256`.

```sh
plume --project target/demo-book create chapter --file-name "Le passage.md" --after <document-id> --from chapter.md
plume --project target/demo-book create scene --document <document-id> --revision <revision-id> --sha256 <revision-sha256> --first --from scene.md
plume --project target/demo-book create inspect <proposal-sha256>
plume --project target/demo-book create apply <proposal-sha256> --accept
```

If the manifest or target changes after review, stage a fresh proposal. Scene insertion uses a saved chapter revision and preserves the original chapter bytes outside the insertion. [Structural creation and recovery](design-notes.md#staged-chapter-and-scene-creation)

### Generate a draft from a brief offline

Reserve a chapter or scene with `create` and omit `--from`. Copy the returned grant digest. Prepare the brief, then copy the session ID and the next stage's approval digest.

```sh
plume --project target/demo-book generate prepare --grant <grant-sha256> --brief brief.md
plume --project target/demo-book generate preview <session-id>
plume --project target/demo-book generate run-mock <session-id> --approve <approval-sha256> --from draft.jsonl
plume --project target/demo-book generate review <session-id>
plume --project target/demo-book generate apply <session-id> --proposal <proposal-sha256> --accept
```

The mock stream takes one JSON event per line. Use `--from -` to feed it from stdin. `generate inspect` shows saved output while the stream runs.

```jsonl
{"event":"delta","text":"Maëlle regarda la lampe.\n"}
{"event":"complete"}
```

Use `--strategy plan-first --outline scenes.json` with an ordered JSON array such as `[{"brief":"Maëlle waits at the quay.","target_words":120}]`. Preview each successive stage before running it. Use `generate cancel` to retain the current partial text. Preview again to resume it, or use `generate restart` to begin that stage with what remains of the budget. Pass `--whole-chapter` to review all completed scenes together before any have been accepted. [Generation contract](design-notes.md#streamed-generation-from-a-brief)

## Split or join scenes

Use the current revision UUID and a block UUID from `inspect --json`. A join takes the one-based number of the right-hand scene. Use the resulting revision UUID as `--base` for the next edit.

```sh
plume --project target/demo-book scene split --chapter 1 --base <current-id> --before <block-id>
plume --project target/demo-book scene join --chapter 1 --base <current-id> --scene 2
plume --project target/demo-book scene reset --chapter 1 --base <current-id>
```

These commands record scene layout revisions without rewriting Markdown. Reset restores automatic delimiter detection. If an external edit removes a manual boundary's anchor, `inspect` reports it and you can reset or restore the layout before continuing scene-based work. [Manual layout rules](design-notes.md#manual-scene-layout)

## Review a manuscript patch

Use `inspect --json` to get the latest revision, scene and block hashes. Write a [patch proposal](design-notes.md#single-document-patches), then select the chapter and scene the proposal is allowed to edit.

```sh
plume --project target/demo-book patch propose proposal.json --chapter 1 --scene 2
plume --project target/demo-book patch inspect <patch-id>
plume --project target/demo-book patch apply <patch-id> --accept
```

Apply records a new source revision. It rechecks the proposal against the current manuscript and any passage locks. Use `patch lock --chapter 1 --block <block-id>` to protect a passage from patches and `patch unlock` with the same arguments to lift the protection.

A scene-scoped proposal can insert, delete or replace blocks, or replace the entire selected scene. Use `patch propose proposal.json --chapter 1 --whole-document` for a `replace_document` proposal.

## Save, restore or undo a chapter

Use the latest chapter revision UUID from `inspect --json` as `--base` for each write.

```sh
plume --project target/demo-book save --chapter 1 --base <current-id> --from revised.md
plume --project target/demo-book undo --chapter 1 --base <current-id> --accept
plume --project target/demo-book restore --chapter 1 --base <current-id> --revision <historical-id> --accept
plume --project target/demo-book recover
```

Save takes exact UTF-8 bytes from the supplied file. Undo restores the latest revision's parent. Restore can recreate a missing chapter from a verified snapshot. The commands preserve historical snapshots and check for passage locks and changes in the working file. Use `index` to record external edits before attempting another save or undo. [Journal and recovery rules](design-notes.md#journaled-chapter-writes)
