use super::*;
use crate::{
    Error, PatchEdit, PatchProposal,
    change_impact::{
        Limits, Mutation, Request,
        repairs::{Disposition, Group, Request as RepairRequest, ScenePatch},
    },
};
use std::fs;

struct Setup {
    scratch: tempfile::TempDir,
    project: Project,
    pending: Pending,
}

impl Setup {
    fn interrupted() -> Self {
        Self::interrupted_scope(false)
    }

    fn interrupted_scope(activate: bool) -> Self {
        let (scratch, project, stage) = Self::stage(activate, 1);
        let guard = project.lock().unwrap();
        let pending = project
            .prepare_repair_commit(
                &stage.stage_sha256,
                stage.stage,
                "Author",
                if activate {
                    Activation::Decisions
                } else {
                    Activation::Manuscript
                },
            )
            .unwrap();
        project.install_repair_journal(&pending).unwrap();
        drop(guard);
        Self {
            scratch,
            project,
            pending,
        }
    }

    fn stage(
        activate: bool,
        evidence_block: usize,
    ) -> (tempfile::TempDir, Project, super::super::ReviewStage) {
        let scratch = tempfile::tempdir().unwrap();
        let project = Project::init(
            &scratch.path().join("Drafts"),
            "en-GB".parse().unwrap(),
            "***".into(),
        )
        .unwrap();
        let first = if activate {
            "\u{feff}Mara waits.\r\n\r\nÉlan keeps the gate.\r\n"
        } else {
            "\u{feff}Mara waits.\r\n"
        };
        for (file, source) in [("first.md", first), ("second.md", "Mara leaves.\r\n")] {
            let path = scratch.path().join(file);
            fs::write(&path, source).unwrap();
            project.import(&path).unwrap();
        }
        let mutation = if activate {
            let chapter = project.chapter(1).unwrap();
            let revision = chapter.revision();
            let block = &revision.scenes[0].blocks[evidence_block];
            let mut evidence = revision.source_ref(chapter.chapter().document_id, block);
            let quote = if evidence_block == 0 { "Mara" } else { "Élan" };
            let start = chapter.source().find(quote).unwrap();
            evidence.byte_range = (start..start + quote.len()).into();
            let mut rule = serde_json::json!({"schema_version":1,"scope":{"kind":"book"},"decision":"Close early.","rationale":"Keep the gate timetable consistent.","evidence":[evidence]});
            let path = scratch.path().join("rule.json");
            fs::write(&path, format!("\u{feff}{rule}\r\n")).unwrap();
            let pending = project.propose_decision(&path, None, "Author").unwrap();
            let active = project
                .approve_decision(pending.summary.id, &pending.version.revision, "Author")
                .unwrap();
            rule["decision"] = serde_json::json!("Close late.");
            fs::write(&path, format!("\u{feff}{rule}\r\n")).unwrap();
            let candidate = project
                .propose_decision(
                    &path,
                    Some((active.summary.id, Some(active.version.revision))),
                    "Author",
                )
                .unwrap();
            Mutation::Decision {
                decision_id: candidate.summary.id,
                revision: candidate.version.revision,
            }
        } else {
            let entity = scratch.path().join("entity.md");
            let text = "+++\nschema_version = 1\nkind = 'character'\nname = 'Mara'\n+++\n";
            fs::write(&entity, text).unwrap();
            let initial = project.propose_entity(&entity, None).unwrap();
            let active = project
                .approve_entity_candidate(initial.id, &initial.revision)
                .unwrap();
            fs::write(&entity, text.replace("Mara", "Nora")).unwrap();
            let candidate = project
                .propose_entity(&entity, Some((active.id, active.revision)))
                .unwrap();
            Mutation::Entity {
                candidate_id: candidate.id,
                revision: candidate.revision,
            }
        };
        let stage = Self::stage_changes(
            &project,
            vec![mutation],
            if activate { "Noor-Sol" } else { "Nora" },
        );
        (scratch, project, stage)
    }

    fn stage_changes(
        project: &Project,
        candidates: Vec<Mutation>,
        replacement: &str,
    ) -> super::super::ReviewStage {
        let request = Request {
            schema_version: 1,
            candidates,
            scan_documents: None,
            limits: Limits::default(),
        };
        let change = project.preview_change_impact(request).unwrap();
        let patches = (1..=2)
            .map(|number| {
                let chapter = project.chapter(number).unwrap();
                let revision = chapter.revision();
                let scene = &revision.scenes[0];
                let block = &scene.blocks[0];
                ScenePatch {
                    document_id: chapter.chapter().document_id,
                    scene_id: scene.id,
                    proposal: PatchProposal {
                        schema_version: 1,
                        base_revision_id: revision.id,
                        base_revision: revision.sha256.clone(),
                        operations: vec![PatchEdit::ReplaceBlock {
                            block_id: block.id,
                            expected_before_hash: block.sha256.clone(),
                            text: block
                                .byte_range
                                .slice(chapter.source())
                                .unwrap()
                                .replace("Mara", replacement),
                        }],
                    },
                }
            })
            .collect();
        project
            .stage_repairs(RepairRequest {
                schema_version: 1,
                change_sha256: change.change_sha256,
                groups: vec![Group {
                    id: Uuid::new_v4(),
                    title: "Rename in both chapters".into(),
                    rationale: "Use the pending name.".into(),
                    disposition: Disposition::Selected,
                    requires: Vec::new(),
                    patches,
                }],
            })
            .unwrap()
    }

    fn reopen(&self) -> Project {
        Project::open(&self.scratch.path().join("Drafts")).unwrap()
    }

    fn publish_document(&self, index: usize) {
        let project = &self.project;
        let manifest = project.read_manifest().unwrap();
        let paths = project.repair_paths(&self.pending, &manifest).unwrap();
        let source = project
            .load_snapshot(&self.pending.revisions[index])
            .unwrap();
        // Simulate process interruption immediately after this rename.
        storage::write(&paths[index], source.as_bytes(), true).unwrap();
    }
}

#[test]
fn recovers_partial_mixed_authority_publication_and_reverts_as_fresh_revisions() {
    let (scratch, project, _) = Setup::stage(true, 1);
    let chapter = project.chapter(1).unwrap();
    let mut quote = chapter.revision().source_ref(
        chapter.chapter().document_id,
        &chapter.revision().scenes[0].blocks[1],
    );
    let start = chapter.source().find("Élan").unwrap();
    quote.byte_range = (start..start + "Élan".len()).into();
    let entity_path = scratch.path().join("entity-with-evidence.md");
    let metadata = crate::EntityMetadata {
        schema_version: 1,
        kind: "character".into(),
        name: "Mara".into(),
        aliases: vec!["The warden".into()],
        locale_forms: BTreeMap::new(),
        properties: BTreeMap::from([("role".into(), "watch".into())]),
        evidence: vec![quote.clone()],
    };
    let front = toml::to_string(&metadata).unwrap().replace('\n', "\r\n");
    let entity_text = format!("\u{feff}+++\r\n{front}+++\r\nÉlan keeps the gate.\r\n");
    fs::write(&entity_path, &entity_text).unwrap();
    let first = project.propose_entity(&entity_path, None).unwrap();
    let entity_base = project
        .approve_entity_candidate(first.id, &first.revision)
        .unwrap();
    let candidate_text = entity_text.replace("Mara", "Noor-Sol");
    fs::write(&entity_path, &candidate_text).unwrap();
    let candidate = project
        .propose_entity(
            &entity_path,
            Some((entity_base.id, entity_base.revision.clone())),
        )
        .unwrap();
    let mut mutations = vec![Mutation::Entity {
        candidate_id: candidate.id,
        revision: candidate.revision.clone(),
    }];
    let rule_file = scratch.path().join("dependent-rule.json");
    let mut decision_bases = Vec::new();
    for (name, dependencies) in [
        (
            "Gate keeper",
            vec![
                serde_json::json!({"kind":"entity","entity_id":entity_base.id,"revision":entity_base.revision}),
            ],
        ),
        ("Gate hours", Vec::new()),
    ] {
        let mut definition = serde_json::json!({"schema_version":1,"scope":{"kind":"book"},
            "decision": name, "rationale":"Keep gate rules consistent", "dependencies":dependencies});
        if let Some(first) = decision_bases.first() {
            let (id, revision) = first;
            definition["dependencies"] =
                serde_json::json!([{"kind":"decision","decision_id":id,"revision":revision}]);
        }
        fs::write(&rule_file, definition.to_string()).unwrap();
        let proposed = project
            .propose_decision(&rule_file, None, "Author")
            .unwrap();
        let approved = project
            .approve_decision(proposed.summary.id, &proposed.version.revision, "Author")
            .unwrap();
        let base = (approved.summary.id, approved.version.revision);
        decision_bases.push(base.clone());
        definition["decision"] = serde_json::json!(format!("Updated {name}"));
        fs::write(&rule_file, definition.to_string()).unwrap();
        let proposed = project
            .propose_decision(&rule_file, Some((base.0, Some(base.1))), "Author")
            .unwrap();
        mutations.insert(
            0,
            Mutation::Decision {
                decision_id: proposed.summary.id,
                revision: proposed.version.revision,
            },
        );
    }
    let canon_path = scratch.path().join("canon.json");
    let mut originals = BTreeMap::new();
    let mut candidates = BTreeMap::new();
    let mut first_canon_base = None;
    for (title, old, new) in [("Gate opens", 20, 21), ("Warden arrives", 10, 11)] {
        let mut definition = serde_json::json!({
            "schema_version": 1, "entry": {"kind":"event", "title":title, "state":"occurred",
                "participants":[{"entity_id": entity_base.id, "revision": entity_base.revision}]},
            "authority":"decision", "story_time":{"kind":"exact","tick":old},
            "visibility":{"kind":"disclosed", "reader_from":project.canon_scene(1,1).unwrap()},
            "evidence":[quote],
            "dependencies":[{"relation":"depends_on", "target":{"kind":"decision","decision_id":decision_bases[1].0,"revision":decision_bases[1].1}, "evidence": quote}]
        });
        if let Some((id, revision)) = &first_canon_base {
            definition["dependencies"].as_array_mut().unwrap().push(serde_json::json!(
                {"relation":"precedes", "target":{"kind":"record","record_id":id,"revision":revision}, "evidence": quote}
            ));
        }
        fs::write(&canon_path, format!("\u{feff}{definition}\r\n")).unwrap();
        let proposal = project.propose_canon(&canon_path, None, "Author").unwrap();
        let original = project
            .review_canon(proposal.id, &proposal.revision, "Author", true)
            .unwrap();
        definition["story_time"]["tick"] = serde_json::json!(new);
        fs::write(&canon_path, format!("\u{feff}{definition}\r\n")).unwrap();
        let proposal = project
            .propose_canon(
                &canon_path,
                Some((original.id, original.revision.clone())),
                "Author",
            )
            .unwrap();
        mutations.insert(
            0,
            Mutation::Canon {
                record_id: proposal.id,
                revision: proposal.revision.clone(),
            },
        );
        if first_canon_base.is_none() {
            first_canon_base = Some((original.id, original.revision.clone()));
        }
        originals.insert(original.id, original);
        candidates.insert(proposal.id, proposal);
    }
    let stage = Setup::stage_changes(&project, mutations, "Noor-Sol");
    assert!(matches!(
        project.commit_repairs_with_decisions(&stage.stage_sha256, "Author", true),
        Err(Error::Repair(RepairError::DecisionActivationScope))
    ));
    let guard = project.lock().unwrap();
    let pending = project
        .prepare_repair_commit(
            &stage.stage_sha256,
            stage.stage,
            "Author",
            Activation::Worldbuilding,
        )
        .unwrap();
    project.install_repair_journal(&pending).unwrap();
    drop(guard);
    let setup = Setup {
        scratch,
        project,
        pending,
    };
    setup.publish_document(0);
    setup.publish_document(1);
    let catalog = setup.pending.catalog.as_ref().unwrap();
    storage::write(
        &setup.project.repair_catalog_path().unwrap(),
        catalog.json.as_bytes(),
        true,
    )
    .unwrap();
    let registry = setup.pending.decisions.as_ref().unwrap();
    storage::write(
        &setup.project.repair_decision_registry_path().unwrap(),
        registry.json.as_bytes(),
        true,
    )
    .unwrap();
    let history = &setup.pending.canon[0];
    let history_path = setup.project.canon_history_path(history.id).unwrap();
    let history_before = std::fs::read(&history_path).unwrap();
    storage::write(&history_path, history.json.as_bytes(), true).unwrap();
    let reopened = setup.reopen();
    assert!(matches!(
        reopened.catalog_entity(entity_base.id, None),
        Err(Error::Repair(RepairError::PendingTransaction))
    ));
    assert!(matches!(
        reopened.canon_record(history.id, None),
        Err(Error::Repair(RepairError::PendingTransaction))
    ));
    let unpublished_path = reopened
        .canon_history_path(setup.pending.canon[1].id)
        .unwrap();
    let actual_bytes = fs::read(&unpublished_path).unwrap();
    fs::write(&unpublished_path, b"external edit").unwrap();
    assert!(matches!(
        reopened.recover_repair_transaction(),
        Err(Error::Repair(RepairError::RecoveryConflict(_)))
    ));
    assert_eq!(fs::read(&unpublished_path).unwrap(), b"external edit");
    fs::write(&unpublished_path, &actual_bytes).unwrap();
    let receipt = reopened.recover_repair_transaction().unwrap().unwrap();
    assert_eq!(receipt.transaction, setup.pending.transaction);
    assert_eq!(
        reopened
            .commit_repairs_with_worldbuilding(&stage.stage_sha256, "Author", true)
            .unwrap()
            .receipt_sha256,
        receipt.receipt_sha256
    );
    assert!(matches!(
        reopened.commit_repairs(&stage.stage_sha256, "Author", true),
        Err(Error::Repair(RepairError::ActivationMismatch))
    ));
    let chapter = reopened.chapter(1).unwrap();
    let entity_binding = &receipt.transaction.entities[0];
    let entity = reopened.catalog_entity(entity_base.id, None).unwrap();
    assert_eq!(entity.revision, entity_binding.after);
    assert_eq!(entity_binding.rebound_evidence, 1);
    assert_eq!(entity.metadata.name, "Noor-Sol");
    assert_linked_authority(&reopened, &receipt.transaction, &decision_bases);
    assert_eq!(
        entity.metadata.evidence[0].revision_id,
        chapter.revision().id
    );
    assert_eq!(
        entity.metadata.evidence[0]
            .byte_range
            .slice(chapter.source()),
        Some("Élan")
    );
    assert_eq!(
        crate::catalog::entity_body(&entity.markdown).unwrap(),
        "Élan keeps the gate.\r\n"
    );
    assert_eq!(
        reopened
            .catalog_candidate(candidate.id, Some(candidate.revision.id))
            .unwrap()
            .markdown,
        candidate_text
    );
    assert_eq!(
        reopened
            .catalog_entity(entity_base.id, Some(entity_base.revision.id))
            .unwrap()
            .markdown,
        entity_text
    );
    for binding in &receipt.transaction.canon {
        assert_eq!(
            (binding.rebound_evidence, binding.rebound_disclosures),
            (
                if binding.record_id == first_canon_base.as_ref().unwrap().0 {
                    2
                } else {
                    3
                },
                1
            )
        );
        let current = reopened.canon_record(binding.record_id, None).unwrap();
        assert_eq!(current.revision, binding.after);
        assert_eq!(
            current.definition.evidence[0].revision_id,
            chapter.revision().id
        );
        assert_eq!(
            current.definition.disclosure_scenes().next(),
            Some(&reopened.canon_scene(1, 1).unwrap())
        );
        let proposal = &candidates[&binding.record_id];
        let historical = reopened
            .canon_record(proposal.id, Some(proposal.revision.id))
            .unwrap();
        assert_eq!(historical.status, crate::canon::CanonStatus::Superseded);
        assert_eq!(historical.json, proposal.json);
    }
    let revert = reopened
        .revert_repairs(&stage.stage_sha256, &receipt.receipt_sha256, "Author")
        .unwrap();
    let chapter = reopened.chapter(1).unwrap();
    let restored = reopened.catalog_entity(entity_base.id, None).unwrap();
    assert_linked_authority(&reopened, &revert.transaction, &decision_bases);
    assert_eq!(restored.metadata.name, "Mara");
    assert_eq!(restored.revision, revert.transaction.entities[0].after);
    assert_ne!(restored.revision.id, entity_base.revision.id);
    assert_eq!(
        restored.metadata.evidence[0].revision_id,
        chapter.revision().id
    );
    for binding in &revert.transaction.canon {
        let original = &originals[&binding.record_id];
        let restored = reopened.canon_record(binding.record_id, None).unwrap();
        assert_eq!(
            restored.definition.story_time,
            original.definition.story_time
        );
        assert_eq!(restored.revision, binding.after);
        assert_ne!(restored.revision.id, original.revision.id);
        assert_eq!(
            restored.definition.evidence[0].revision_id,
            chapter.revision().id
        );
        assert_eq!(
            reopened
                .canon_record(original.id, Some(original.revision.id))
                .unwrap()
                .json,
            original.json
        );
    }
    assert_ne!(fs::read(history_path).unwrap(), history_before);
}

fn assert_linked_authority(
    project: &Project,
    transaction: &Transaction,
    decisions: &[(Uuid, crate::DecisionRevision)],
) {
    use crate::{
        DecisionDependency,
        canon::{Endpoint, Entry},
    };
    let entity = &transaction.entities[0];
    let first = &transaction.decisions[0];
    let second = &transaction.decisions[1];
    assert_eq!(
        (first.decision_id, second.decision_id),
        (decisions[0].0, decisions[1].0)
    );
    assert_eq!(first.rebound_dependencies, 1);
    assert_eq!(second.rebound_dependencies, 1);
    assert_eq!(
        project
            .decision(first.decision_id, None)
            .unwrap()
            .definition
            .dependencies,
        vec![DecisionDependency::Entity {
            entity_id: entity.entity_id,
            revision: entity.after.clone()
        }]
    );
    assert_eq!(
        project
            .decision(second.decision_id, None)
            .unwrap()
            .definition
            .dependencies,
        vec![DecisionDependency::Decision {
            decision_id: first.decision_id,
            revision: first.after.clone()
        }]
    );
    for binding in &transaction.canon {
        let current = project.canon_record(binding.record_id, None).unwrap();
        let Entry::Event { participants, .. } = &current.definition.entry else {
            panic!("expected event")
        };
        assert_eq!(participants[0].revision, entity.after);
        assert_eq!(
            current.definition.dependencies[0].target,
            Endpoint::Decision {
                decision_id: second.decision_id,
                revision: second.after.clone()
            }
        );
        if let Some(link) = current.definition.dependencies.get(1) {
            assert_eq!(
                link.target,
                Endpoint::Record {
                    record_id: transaction.canon[0].record_id,
                    revision: transaction.canon[0].after.clone()
                }
            );
            assert_eq!(binding.rebound_dependencies, 3);
        } else {
            assert_eq!(binding.rebound_dependencies, 2);
        }
    }
}

#[test]
fn refuses_cyclic_selected_dependencies_before_publishing() {
    let (scratch, project, _) = Setup::stage(false, 0);
    let file = scratch.path().join("rule-cycle.json");
    let mut definition = serde_json::json!({"schema_version":1,"scope":{"kind":"book"},
        "decision":"First gate rule","rationale":"Keep the gates consistent"});
    let mut approved = Vec::new();
    for label in ["First gate rule", "Second gate rule"] {
        definition["decision"] = serde_json::json!(label);
        fs::write(&file, definition.to_string()).unwrap();
        let candidate = project.propose_decision(&file, None, "Author").unwrap();
        approved.push(
            project
                .approve_decision(candidate.summary.id, &candidate.version.revision, "Author")
                .unwrap(),
        );
    }
    let mut candidates = Vec::new();
    for (current, target) in [(&approved[0], &approved[1]), (&approved[1], &approved[0])] {
        definition["decision"] =
            serde_json::json!(format!("Updated {}", current.definition.decision));
        definition["dependencies"] = serde_json::json!([
            {"kind":"decision","decision_id":target.summary.id,"revision":target.version.revision}
        ]);
        fs::write(&file, definition.to_string()).unwrap();
        let candidate = project
            .propose_decision(
                &file,
                Some((current.summary.id, Some(current.version.revision.clone()))),
                "Author",
            )
            .unwrap();
        candidates.push(Mutation::Decision {
            decision_id: candidate.summary.id,
            revision: candidate.version.revision,
        });
    }
    let stage = Setup::stage_changes(&project, candidates, "Noor-Sol");
    let registry = project.repair_decision_registry_path().unwrap();
    let before = fs::read(&registry).unwrap();
    assert!(matches!(
        project.commit_repairs_with_worldbuilding(&stage.stage_sha256, "Author", true),
        Err(Error::Repair(RepairError::DependencyCycle))
    ));
    assert_eq!(fs::read(registry).unwrap(), before);
    assert!(project.chapter(1).unwrap().source().contains("Mara"));
    assert!(project.recover_repair_transaction().unwrap().is_none());
}

#[test]
fn recovers_published_decision_registry_and_rebinds_exact_evidence_on_commit_and_revert() {
    let setup = Setup::interrupted_scope(true);
    setup.publish_document(0);
    setup.publish_document(1);
    let registry = setup.pending.decisions.as_ref().unwrap();
    storage::write(
        &setup.project.repair_decision_registry_path().unwrap(),
        registry.json.as_bytes(),
        true,
    )
    .unwrap();
    let reopened = setup.reopen();
    let binding = &setup.pending.transaction.decisions[0];
    assert!(matches!(
        reopened.decision(binding.decision_id, None),
        Err(Error::Repair(RepairError::PendingTransaction))
    ));
    let receipt = reopened.recover_repair_transaction().unwrap().unwrap();
    assert_eq!(&receipt.transaction.decisions[0], binding);
    assert_eq!(binding.rebound_evidence, 1);
    let chapter = reopened.chapter(1).unwrap();
    let active = reopened.decision(binding.decision_id, None).unwrap();
    assert_eq!(active.version.revision, binding.after);
    assert_eq!(active.definition.decision, "Close late.");
    assert_eq!(
        active.definition.evidence[0].revision_id,
        chapter.revision().id
    );
    assert_eq!(
        active.definition.evidence[0]
            .byte_range
            .slice(chapter.source()),
        Some("Élan")
    );
    let submitted = reopened
        .decision(
            binding.decision_id,
            Some(binding.reviewed_candidate.as_ref().unwrap().id),
        )
        .unwrap();
    assert_eq!(submitted.status, crate::DecisionStatus::Superseded);
    assert_eq!(submitted.json.as_bytes()[..3], [0xef, 0xbb, 0xbf]);
    assert!(submitted.json.ends_with("\r\n"));
    let hash = &receipt.transaction.stage_sha256;
    assert!(matches!(
        reopened.commit_repairs(hash, "Author", true),
        Err(Error::Repair(RepairError::ActivationMismatch))
    ));
    assert_eq!(
        reopened
            .commit_repairs_with_decisions(hash, "Author", true)
            .unwrap()
            .receipt_sha256,
        receipt.receipt_sha256
    );

    let revert = reopened
        .revert_repairs(hash, &receipt.receipt_sha256, "Author")
        .unwrap();
    let restored = reopened.decision(binding.decision_id, None).unwrap();
    assert_eq!(restored.definition.decision, "Close early.");
    assert_eq!(
        restored.version.revision,
        revert.transaction.decisions[0].after
    );
    assert_ne!(restored.version.revision.id, binding.before.id);
    let manuscript = reopened.chapter(1).unwrap();
    assert_eq!(
        manuscript.source(),
        "\u{feff}Mara waits.\r\n\r\nÉlan keeps the gate.\r\n"
    );
    assert_eq!(
        restored.definition.evidence[0].revision_id,
        manuscript.revision().id
    );
    assert_eq!(
        restored.definition.evidence[0]
            .byte_range
            .slice(manuscript.source()),
        Some("Élan")
    );
    assert_eq!(
        reopened
            .decision(binding.decision_id, Some(binding.before.id))
            .unwrap()
            .status,
        crate::DecisionStatus::Superseded
    );
}

#[test]
fn activation_refuses_changed_evidence_before_publishing_any_working_files() {
    let (_scratch, project, stage) = Setup::stage(true, 0);
    let before = project.chapter(1).unwrap();
    assert!(matches!(
        project.commit_repairs_with_decisions(&stage.stage_sha256, "Author", true),
        Err(Error::Repair(RepairError::EvidenceRebind(_)))
    ));
    assert!(!project.checked_file_path(JOURNAL).unwrap().exists());
    let after = project.chapter(1).unwrap();
    assert_eq!(before.revision().id, after.revision().id);
    assert_eq!(before.source(), after.source());
    assert_eq!(project.chapter(2).unwrap().source(), "Mara leaves.\r\n");
}

#[test]
fn recovery_finishes_an_interrupted_publication_and_keeps_intermediate_state_out_of_readers() {
    let setup = Setup::interrupted();
    setup.publish_document(0);
    let reopened = setup.reopen();
    assert!(matches!(
        reopened.chapter(1),
        Err(Error::Repair(RepairError::PendingTransaction))
    ));
    assert!(matches!(
        reopened.move_chapter(setup.pending.transaction.chapters[0].before.document_id, 2),
        Err(Error::Repair(RepairError::PendingTransaction))
    ));
    let receipt = reopened.recover_repair_transaction().unwrap().unwrap();
    assert_eq!(receipt.transaction, setup.pending.transaction);
    assert_eq!(
        reopened.chapter(1).unwrap().source(),
        "\u{feff}Nora waits.\r\n"
    );
    assert_eq!(reopened.chapter(2).unwrap().source(), "Nora leaves.\r\n");
    assert!(reopened.recover_repair_transaction().unwrap().is_none());
    assert_eq!(
        reopened
            .review_repairs(&receipt.transaction.stage_sha256)
            .unwrap()
            .commit
            .unwrap()
            .receipt_sha256,
        receipt.receipt_sha256
    );
}

#[test]
fn recovery_keeps_new_external_bytes_and_finishes_after_the_author_resolves_the_conflict() {
    let setup = Setup::interrupted();
    setup.publish_document(0);
    let second = setup.project.manuscript_path("second.md").unwrap();
    fs::write(&second, "Independent edit.\r\n").unwrap();
    let reopened = setup.reopen();
    assert!(matches!(
        reopened.recover_repair_transaction(),
        Err(Error::Repair(RepairError::RecoveryConflict(_)))
    ));
    assert_eq!(fs::read(&second).unwrap(), b"Independent edit.\r\n");
    assert_eq!(
        manifest_hash(&reopened.read_manifest().unwrap()).unwrap(),
        setup.pending.base_manifest
    );
    assert!(reopened.checked_file_path(JOURNAL).unwrap().exists());
    assert!(
        reopened
            .read_repair_receipt(&setup.pending.transaction.stage_sha256, ".commit.json")
            .unwrap()
            .is_none()
    );
    fs::write(&second, "Mara leaves.\r\n").unwrap();
    assert_eq!(reopened.index_changed().unwrap(), 2);
    assert_eq!(reopened.chapter(2).unwrap().source(), "Nora leaves.\r\n");
}

#[test]
fn recovery_after_the_manifest_marker_writes_only_the_missing_receipt() {
    let setup = Setup::interrupted();
    setup.publish_document(0);
    setup.publish_document(1);
    let project = &setup.project;
    let mut manifest = project.read_manifest().unwrap();
    setup.pending.apply_manifest(&mut manifest).unwrap();
    storage::write(
        &project.path(crate::MANIFEST).unwrap(),
        &json_bytes(&manifest).unwrap(),
        true,
    )
    .unwrap();
    let second = project.manuscript_path("second.md").unwrap();
    fs::write(&second, "An edit after publication.\r\n").unwrap();
    let result = setup
        .reopen()
        .recover_repair_transaction()
        .unwrap()
        .unwrap();
    assert_eq!(result.transaction, setup.pending.transaction);
    for (chapter, entry) in project
        .manifest()
        .unwrap()
        .chapters
        .iter()
        .zip(&result.transaction.chapters)
    {
        assert_eq!(chapter.revisions.len(), 2);
        assert_eq!(
            RevisionBinding::new(chapter.document_id, chapter.latest().unwrap()),
            entry.after
        );
    }
    assert_eq!(
        fs::read(&second).unwrap(),
        b"An edit after publication.\r\n"
    );
}
