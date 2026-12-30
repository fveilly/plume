use narrative_core::ContentHash;
use narrative_project::specialist::{
    ContextSource, DefinitionError, Grants, Permission, Permissions, Specialist, Task,
};
use serde_json::{Value, json};

const STYLIST: &[u8] = include_bytes!("../../../fixtures/specialists/stylist.json");
const OVERREACH: &[u8] = include_bytes!("../../../fixtures/specialists/overreach.json");

fn definition() -> Value {
    serde_json::from_slice(STYLIST).unwrap()
}

fn parse(definition: &Value) -> Result<Specialist, DefinitionError> {
    Specialist::parse(&serde_json::to_vec(definition).unwrap())
}

#[test]
fn role_identity_binds_exact_bytes_even_when_instance_version_is_unchanged() {
    let original = Specialist::parse(STYLIST).unwrap();
    assert_eq!(original.binding().id, "editorial.stylist");
    assert_eq!(original.binding().version.get(), 1);
    assert_eq!(original.binding().sha256, ContentHash::of(STYLIST));
    assert_eq!(original.definition().token_limits.input_cap.get(), 5000);
    assert_eq!(original.definition().token_limits.output_cap.get(), 1500);

    let mut edited = definition();
    edited["instructions"] = json!("Écoute le dialogue et conserve son rythme.");
    let edited = parse(&edited).unwrap();
    assert_eq!(original.binding().id, edited.binding().id);
    assert_eq!(original.binding().version, edited.binding().version);
    assert_ne!(original.binding().sha256, edited.binding().sha256);
}

#[test]
fn invalid_versions_identifiers_bounds_and_extra_fields_fail_closed() {
    for (field, value) in [
        ("schema_version", json!(2)),
        ("version", json!(0)),
        ("instructions", json!("  ")),
        ("supported_tasks", json!([])),
        ("token_limits", json!({"input_cap": 0, "output_cap": 100})),
        ("model_endpoint", json!("untrusted")),
    ] {
        let mut candidate = definition();
        candidate[field] = value;
        assert!(parse(&candidate).is_err(), "{field} must be rejected");
    }

    for id in [
        "stylist",
        "../stylist",
        "editorial.",
        "a..b",
        "Éditorial.style",
    ] {
        let mut candidate = definition();
        candidate["id"] = json!(id);
        assert!(matches!(parse(&candidate), Err(DefinitionError::InvalidId)));
    }
    let oversized = vec![b' '; 64 * 1024 + 1];
    assert!(matches!(
        Specialist::parse(&oversized),
        Err(DefinitionError::TooLarge)
    ));
}

#[test]
fn role_context_lists_cannot_overlap_or_require_an_undeclared_capability() {
    let mut contradictory = definition();
    contradictory["context"]["excluded"] = json!(["exact_scope"]);
    assert!(matches!(
        parse(&contradictory),
        Err(DefinitionError::ConflictingContext)
    ));
    let mut missing_scope = definition();
    missing_scope["context"]["required"] = json!(["approved_editorial_intent"]);
    missing_scope["context"]["optional"] = json!(["exact_scope"]);
    assert!(matches!(
        parse(&missing_scope),
        Err(DefinitionError::MissingReviewScope)
    ));
    missing_scope["supported_tasks"] = json!(["consult"]);
    assert!(parse(&missing_scope).is_ok());
    let mut undeclared = definition();
    undeclared["permissions"] = json!(["read_authorized_scope"]);
    assert!(matches!(
        parse(&undeclared),
        Err(DefinitionError::UndeclaredContext(
            ContextSource::ApprovedEditorialIntent
        ))
    ));
}

#[test]
fn each_grant_can_withhold_required_inputs_and_optional_permissions() {
    use Permission::*;
    let stylist = Specialist::parse(STYLIST).unwrap();
    let author: Permissions = [ReadAuthorizedScope, ReadApprovedIntent, ReportFinding]
        .into_iter()
        .collect();
    let project: Permissions = author.iter().copied().chain([ProposePatch]).collect();
    let host: Permissions = project.iter().copied().chain([ReadStyle]).collect();
    let grants = Grants {
        host: &host,
        project: &project,
        author: &author,
    };
    assert_eq!(
        stylist.authorize(Task::ReviewSelection, grants).unwrap(),
        author
    );
    assert!(matches!(
        stylist.authorize(
            Task::ReviewBook,
            Grants {
                host: &host,
                project: &project,
                author: &author
            },
        ),
        Err(DefinitionError::UnsupportedTask(Task::ReviewBook))
    ));
    let without_intent = [ReadAuthorizedScope, ReportFinding].into_iter().collect();
    for grants in [
        Grants {
            host: &without_intent,
            project: &project,
            author: &author,
        },
        Grants {
            host: &host,
            project: &without_intent,
            author: &author,
        },
        Grants {
            host: &host,
            project: &project,
            author: &without_intent,
        },
    ] {
        assert!(matches!(
            stylist.authorize(Task::ReviewSelection, grants),
            Err(DefinitionError::UnauthorizedContext(
                ContextSource::ApprovedEditorialIntent
            ))
        ));
    }
}

#[test]
fn role_instructions_cannot_grant_privileged_actions_or_expand_a_read() {
    use Permission::*;
    let role = Specialist::parse(OVERREACH).unwrap();
    let host: Permissions = [
        ReadAuthorizedScope,
        ReadStyle,
        ReadAuthorizedProseContext,
        ReportFinding,
        ProposePatch,
    ]
    .into_iter()
    .collect();
    let author: Permissions = [
        ReadAuthorizedScope,
        ReadAuthorizedProseContext,
        ReportFinding,
    ]
    .into_iter()
    .collect();
    let effective = role
        .authorize(
            Task::ReviewSelection,
            Grants {
                host: &host,
                project: &host,
                author: &author,
            },
        )
        .unwrap();
    assert_eq!(
        effective,
        [ReadAuthorizedScope, ReportFinding].into_iter().collect()
    );
    for forged in ["execute_shell", "read_private_revelations", "approve_patch"] {
        let mut candidate: Value = serde_json::from_slice(OVERREACH).unwrap();
        candidate["permissions"] = json!(["read_authorized_scope", forged]);
        assert!(matches!(
            parse(&candidate),
            Err(DefinitionError::InvalidJson(_))
        ));
    }
}

#[test]
fn translation_roles_carry_one_task_with_exactly_its_frozen_evidence() {
    let translator = include_bytes!("../src/specialist/translator.json");
    let reviewer = include_bytes!("../src/specialist/bilingual-reviewer.json");
    for bytes in [translator.as_slice(), reviewer] {
        assert!(Specialist::parse(bytes).unwrap().translates());
    }
    assert!(!Specialist::parse(STYLIST).unwrap().translates());

    let refused = |bytes: &[u8], field: &str, key: &str, value: Value| {
        let mut role: Value = serde_json::from_slice(bytes).unwrap();
        if key.is_empty() {
            role[field] = value;
        } else {
            role[field][key] = value;
        }
        assert!(
            matches!(parse(&role), Err(DefinitionError::TranslationScope)),
            "{field} {key}"
        );
    };
    refused(
        translator,
        "supported_tasks",
        "",
        json!(["translate", "consult"]),
    );
    refused(translator, "supported_tasks", "", json!(["review_scene"]));
    refused(reviewer, "supported_tasks", "", json!(["translate"]));
    refused(translator, "context", "audience", json!("reader"));
    refused(
        translator,
        "context",
        "optional",
        json!(["approved_editorial_intent"]),
    );
    // An audit without the exact target could pass a summary off as evidence.
    refused(
        reviewer,
        "context",
        "required",
        json!(["frozen_source", "translation_rules", "approved_terminology"]),
    );
    refused(STYLIST, "context", "optional", json!(["aligned_target"]));
}
