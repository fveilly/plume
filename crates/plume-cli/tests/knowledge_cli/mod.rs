mod timeline;
mod timings;

use super::{Demo, Value, fs, json};
use narrative_core::ByteRange;
use narrative_project::{
    FrozenChapter, Project,
    canon::{Authority, Visibility},
    knowledge::{
        LiteraryUsage, Provenance, Records, ReviewStatus, SourceAnchor, SupportBasis, ValueType,
    },
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SOURCE: &str = include_str!("../../../../fixtures/knowledge/the-tide-register.md");
const SUPPORT_QUOTE: &str = "Camille reçut le registre bleu.";

#[test]
fn knowledge_cli_saves_reviews_and_queries_exact_references_offline() {
    let demo = Demo::new();
    let source = demo._directory.path().join("register.md");
    fs::write(&source, SOURCE).unwrap();
    demo.success(&["import", source.to_str().unwrap()]);
    let at = demo.json(&["knowledge", "scene", "--chapter", "1", "--scene", "2"]);
    let at_path = write_json(&demo, "scene.json", &at);
    let at_path = at_path.to_str().unwrap();
    let records = draft_records(&demo);
    let property_id = records.properties[0].id.to_string();
    let draft = write_json(&demo, "draft.json", &records);
    let draft_command = ["knowledge", "draft", "--file", draft.to_str().unwrap()];
    let saved = demo.json(&draft_command);
    assert!(!demo.run(&draft_command).status.success());
    let [knowledge, subcommand, file, path] = draft_command;
    assert_eq!(
        demo.json(&[
            knowledge,
            subcommand,
            file,
            path,
            "--expected",
            saved["sha256"].as_str().unwrap()
        ]),
        saved,
    );

    let references = ["knowledge", "references", "--property", &property_id];
    let read = |options: &[&str]| demo.json(&[&references[..], options].concat());
    let author = read(&[]);
    assert_eq!(author["hits"].as_array().unwrap().len(), 3);
    let preview = read(&["--at-scene", at_path]);
    assert_eq!(preview["hits"].as_array().unwrap().len(), 2);
    assert_eq!(preview["hits"][0]["review_status"], "pending");

    let assertion_ref = write_json(
        &demo,
        "assertion-ref.json",
        &records.assertions[0].reference().unwrap(),
    );
    assert_eq!(
        demo.json(&[
            "knowledge",
            "references",
            "--assertion",
            assertion_ref.to_str().unwrap()
        ]),
        author,
    );
    let usage = &records.usages[0];
    let passage = write_json(&demo, "source-ref.json", &usage.target.source);
    let from_passage = demo.json(&[
        "knowledge",
        "references",
        "--passage",
        passage.to_str().unwrap(),
        "--at-scene",
        at_path,
    ]);
    assert_eq!(from_passage["hits"].as_array().unwrap().len(), 1);
    assert_eq!(from_passage["hits"][0]["id"], json!(usage.id));

    let approval = |option: &str, id: Uuid| {
        let binding = demo.json(&["knowledge", "review-binding", option, &id.to_string()]);
        let path = write_json(&demo, &format!("{id}-binding.json"), &binding);
        let receipt = review(&demo, &path, "approve");
        (receipt["id"].clone(), path)
    };
    let (assertion_approval, assertion_binding) =
        approval("--assertion-revision", records.assertions[0].revision_id);
    let (usage_approval, _) = approval("--usage", usage.id);
    let (private_approval, _) = approval("--usage", records.usages[1].id);
    let grant = |name, approvals: &[Value]| {
        write_json(
            &demo,
            name,
            &json!({"project_id": records.project_id, "at": at, "approval_ids": approvals}),
        )
    };
    let usage_only = grant("usage-only.json", std::slice::from_ref(&usage_approval));
    assert_eq!(
        read(&["--grant", usage_only.to_str().unwrap()]),
        json!({"hits": [], "has_more": false})
    );
    let full = grant(
        "grant.json",
        &[
            assertion_approval.clone(),
            usage_approval.clone(),
            private_approval.clone(),
        ],
    );
    let full = full.to_str().unwrap();
    let released = read(&["--grant", full]);
    let hits = released["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|hit| hit["review_status"] == "accepted"));
    assert_eq!(released["has_more"], false);
    assert_eq!(read(&["--grant", full, "--limit", "1"])["has_more"], true);
    let response = released.to_string();
    assert!(!response.contains("PRIVATE_ACTOR"));
    assert!(!response.contains(SUPPORT_QUOTE));
    assert!(!response.contains(&records.usages[1].id.to_string()));
    let mcp_base = [
        "mcp",
        "serve-knowledge",
        "--document",
        at["source"]["document_id"].as_str().unwrap(),
        "--revision",
        at["source"]["revision_id"].as_str().unwrap(),
        "--sha256",
        at["source"]["sha256"].as_str().unwrap(),
        "--scene",
        at["scene_id"].as_str().unwrap(),
    ];
    assert!(!demo.run(&mcp_base).status.success());
    let mcp_grant = [
        &mcp_base[..],
        &[
            "--allow-review",
            assertion_approval.as_str().unwrap(),
            "--allow-review",
            usage_approval.as_str().unwrap(),
            "--allow-review",
            private_approval.as_str().unwrap(),
        ],
    ]
    .concat();
    let mut mcp = super::McpClient::start(&demo, &mcp_grant);
    let tools = mcp.initialize();
    assert_eq!(tools.as_array().unwrap().len(), 3);
    assert_eq!(tools[0]["name"], "get_fact_references");
    assert_eq!(tools[1]["name"], "get_knowledge_coverage");
    assert_eq!(tools[2]["name"], "get_character_state");
    assert_eq!(
        mcp.call("tools/call", json!({"name": "submit_usage_candidates"}))["error"]["code"],
        -32602
    );
    let property_query = json!({"target": {"kind": "property", "id": property_id}});
    assert_eq!(
        mcp.tool("get_fact_references", property_query.clone())["structuredContent"],
        released
    );
    assert_eq!(
        mcp.tool(
            "get_fact_references",
            json!({"target": {"kind": "passage", "source": usage.target.source}})
        )["structuredContent"]["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        mcp.tool("get_knowledge_coverage", json!({}))["structuredContent"],
        json!({"evidence_links": 1, "literary_usages": 1, "has_more": false, "semantic_coverage": "not_qualified"})
    );
    assert_eq!(
        mcp.tool(
            "get_fact_references",
            json!({"target": property_query["target"], "max_bytes": 60})
        )["isError"],
        true
    );
    assert_eq!(
        mcp.tool(
            "get_knowledge_coverage",
            json!({"approval_ids": [Uuid::new_v4()]})
        )["isError"],
        true
    );
    assert!(
        !demo
            .run(&[&references[..], &["--grant", full, "--history"]].concat())
            .status
            .success()
    );

    let malformed = write_json(&demo, "malformed-grant.json", &json!({"at": at}));
    let rejected = demo.run(&[&references[..], &["--grant", malformed.to_str().unwrap()]].concat());
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());

    let portable = demo.project.join("bible/knowledge.json");
    let original_knowledge = fs::read(&portable).unwrap();
    review(&demo, &assertion_binding, "withdraw");
    assert_eq!(
        mcp.tool("get_fact_references", property_query)["structuredContent"],
        json!({"hits": [], "has_more": false})
    );
    assert_eq!(
        mcp.tool("get_knowledge_coverage", json!({}))["structuredContent"]["literary_usages"],
        0
    );
    assert_eq!(
        read(&["--grant", full]),
        json!({"hits": [], "has_more": false})
    );
    assert_eq!(fs::read(portable).unwrap(), original_knowledge);
    let manuscript = demo.project.join("manuscript/register.md");
    assert_eq!(fs::read(&manuscript).unwrap(), SOURCE.as_bytes());
    fs::write(
        manuscript,
        SOURCE.replace(SUPPORT_QUOTE, "Camille refusa le registre."),
    )
    .unwrap();
    demo.success(&["index"]);
    assert_eq!(
        mcp.tool("get_knowledge_coverage", json!({}))["isError"],
        true
    );
    assert!(mcp.finish().status.success());
    let stale = demo.run(&[&references[..], &["--grant", full]].concat());
    assert!(!stale.status.success());
    assert!(stale.stdout.is_empty());
}

fn draft_records(demo: &Demo) -> Records {
    let project = Project::open(&demo.project).unwrap();
    let subject = fixture_subject(demo, &project);

    let records: Records = serde_json::from_str(include_str!(
        "../../../../fixtures/knowledge/portable-records.json"
    ))
    .unwrap();
    let mut property = records.properties.into_iter().nth(1).unwrap();
    property.subject_id = subject;
    property.value_type = ValueType::Text;
    let mut assertion = records
        .assertions
        .into_iter()
        .find(|record| record.property_id == property.id)
        .unwrap();
    let frozen = project.chapter(1).unwrap();
    let visibility = Visibility::Disclosed {
        reader_from: Some(project.canon_scene(1, 2).unwrap()),
        narrator_from: None,
        characters: Vec::new(),
    };
    assertion.visibility = visibility.clone();
    assertion.authority = Authority::Draft;
    assertion.review_status = ReviewStatus::Pending;
    assertion.value = narrative_project::knowledge::Value::Text {
        text: "registre bleu".into(),
    };
    assertion.supports[0].basis = SupportBasis::Candidate;
    let Provenance::Text { anchor } = &mut assertion.supports[0].provenance else {
        panic!("the register fixture must have text evidence")
    };
    bind_anchor(&frozen, anchor);
    let mut usage = records.usages.into_iter().next().unwrap();
    usage.assertion = Some(assertion.reference().unwrap());
    usage.visibility = visibility;
    usage.review_status = ReviewStatus::Pending;
    bind_anchor(&frozen, &mut usage.target);
    let mut private: LiteraryUsage = serde_json::from_value(json!(usage)).unwrap();
    private.id = Uuid::new_v4();
    private.visibility = Visibility::AuthorOnly;
    Records {
        schema_version: records.schema_version,
        project_id: project.config().project_id,
        properties: vec![property],
        assertions: vec![assertion],
        usages: vec![usage, private],
    }
}

fn fixture_subject(demo: &Demo, project: &Project) -> Uuid {
    let entity = demo._directory.path().join("camille.md");
    fs::write(
        &entity,
        "+++\nschema_version = 1\nkind = \"character\"\nname = \"Camille\"\n+++\n",
    )
    .unwrap();
    let candidate = project.propose_entity(&entity, None).unwrap();
    project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap()
        .id
}

fn bind_anchor(frozen: &FrozenChapter, anchor: &mut SourceAnchor) {
    let start = frozen.source().find(&anchor.quote).unwrap();
    let range = ByteRange::from(start..start + anchor.quote.len());
    let revision = frozen.revision();
    let block = revision.scenes[1]
        .blocks
        .iter()
        .find(|block| block.byte_range.start <= range.start && block.byte_range.end >= range.end)
        .unwrap();
    anchor.source.document_id = frozen.chapter().document_id;
    anchor.source.revision_id = revision.id;
    anchor.source.revision_sha256 = revision.sha256.clone();
    anchor.source.block_id = block.id;
    anchor.source.byte_range = range;
}

fn write_json(demo: &Demo, name: &str, content: &impl Serialize) -> PathBuf {
    let path = demo._directory.path().join(name);
    fs::write(&path, serde_json::to_vec(content).unwrap()).unwrap();
    path
}

fn review(demo: &Demo, binding: &Path, disposition: &str) -> Value {
    demo.json(&[
        "knowledge",
        "review",
        "--binding",
        binding.to_str().unwrap(),
        "--disposition",
        disposition,
        "--actor",
        "PRIVATE_ACTOR",
    ])
}
