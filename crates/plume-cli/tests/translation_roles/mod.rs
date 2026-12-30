use super::{
    ALIGN_SOURCE, ALIGN_TARGET, Demo, LIST_TERMS, SPLIT_GROUP, Value, accept_response_args,
    approve_term_args, bilingual_pair_demo, fs, json, pilot_args, save_pilot_audit,
    stage_response_args, write_drafting_rules,
};
use narrative_core::ContentHash;
use std::path::Path;

const TRANSLATOR: &str = "translation.translator";
const REVIEWER: &str = "translation.bilingual_reviewer";
const MERGED_GROUP: &str = "2cefce99-a5fa-4f13-b829-1caca68c6e70";
const RULE_GROUP: &str = "d493579f-0a88-4164-afc8-ec6f4770e26a";
const SECRET: &str = "PRIVATE_LATER_REVELATION";

struct Pair {
    demo: Demo,
    plan: Value,
    alignment: String,
}

impl Pair {
    /// An approved source with a target that drops one action.
    fn new() -> Self {
        let target = ALIGN_TARGET.replace("She notes the time and waits.", "She waits.");
        let (demo, plan, _) = bilingual_pair_demo(ALIGN_SOURCE, &target, false);
        let track = demo.project.join("translations/en-GB");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/translation");
        for file in ["track.json", "glossary.json"] {
            fs::copy(fixtures.join(file), track.join(file)).unwrap();
        }
        write_drafting_rules(&track);
        let source = &plan["source"];
        demo.success(&[
            "translation",
            "approve-source",
            "--document",
            text(&source["document_id"]),
            "--revision",
            text(&source["revision_id"]),
            "--sha256",
            text(&source["sha256"]),
            "--actor",
            "Author",
            "--accept",
        ]);
        let term = demo.json(LIST_TERMS);
        demo.success(&approve_term_args(&term[0]));
        let mut pair = Self {
            demo,
            plan,
            alignment: String::new(),
        };
        pair.align();
        pair
    }

    fn align(&mut self) {
        let file = self.demo._directory.path().join("roles-alignment.json");
        fs::write(&file, self.plan.to_string()).unwrap();
        let recorded = self.demo.json(&[
            "translation",
            "align",
            "record",
            file.to_str().unwrap(),
            "--target",
            "en-GB",
        ]);
        self.alignment = text(&recorded["sha256"]).to_owned();
    }

    fn pilot(&self, action: &str, extra: &[&str]) -> Vec<String> {
        let mut args = pilot_args(action);
        args.extend(["--alignment", &self.alignment]);
        args.extend(extra);
        args.into_iter().map(str::to_owned).collect()
    }

    fn json(&self, args: &[String]) -> Value {
        self.demo
            .json(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    fn error(&self, args: &[String]) -> String {
        let output = self
            .demo
            .run(&args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    }

    fn stages(&self, roles: &[&str]) -> Value {
        let mut extra = vec!["--budget", "20000"];
        extra.extend(roles.iter().flat_map(|role| ["--role", role]));
        self.json(&self.pilot("plan", &extra))
    }

    fn context(&self, group: &str, mode: &str) -> Value {
        self.demo.json(&[
            "translation",
            "context",
            "--target",
            "en-GB",
            "--alignment",
            &self.alignment,
            "--group",
            group,
            "--mode",
            mode,
            "--budget",
            "20000",
        ])
    }

    /// The bilingual report as the role returns it, tied to its requests.
    fn report(&self, stages: &Value, findings: Value) -> Value {
        let groups = self.plan["groups"].as_array().unwrap();
        json!({
            "schema_version": 1,
            "review_sha256": stages["review_sha256"],
            "role": "bilingual",
            "reviewed_groups": groups.iter().map(|group| &group["group_id"]).collect::<Vec<_>>(),
            "findings": findings,
            "role_run": {
                "role": stages["stages"][1]["role"],
                "requests": stages["stages"][1]["requests"].as_array().unwrap().iter().map(|request| json!({
                    "request_sha256": request["request_sha256"], "replay": request["replay"],
                })).collect::<Vec<_>>(),
            },
        })
    }

    fn audit(&self, report: &Value) -> Vec<String> {
        let file = self.demo._directory.path().join("role-audit.json");
        fs::write(&file, report.to_string()).unwrap();
        self.pilot(
            "audit",
            &[
                file.to_str().unwrap(),
                "--actor",
                "Bilingual reviewer",
                "--accept",
            ],
        )
    }

    fn finalize(&self, audits: &[&Value]) -> Vec<String> {
        let extra = audits
            .iter()
            .flat_map(|audit| ["--audit", text(&audit["sha256"])])
            .collect::<Vec<_>>();
        self.pilot("finalize", &extra)
    }

    /// Edits the built-in role for this project.
    fn override_role(&self, id: &str, edit: impl FnOnce(&mut Value)) {
        let mut role: Value = serde_json::from_str(match id {
            TRANSLATOR => {
                include_str!("../../../narrative-project/src/specialist/translator.json")
            }
            _ => {
                include_str!("../../../narrative-project/src/specialist/bilingual-reviewer.json")
            }
        })
        .unwrap();
        edit(&mut role);
        let directory = self.demo.project.join("specialists");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(format!("{id}.json")), role.to_string()).unwrap();
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

#[test]
fn each_translation_pass_is_planned_once_when_a_selected_role_overlaps_it() {
    let pair = Pair::new();
    let workflow = pair.stages(&[]);
    let stages = workflow["stages"].as_array().unwrap();
    assert_eq!(
        stages
            .iter()
            .map(|stage| text(&stage["stage"]))
            .collect::<Vec<_>>(),
        [
            "translate",
            "bilingual_audit",
            "private_continuity_audit",
            "native_literary_review"
        ]
    );
    // The target exists, three groups pair text and one only drops a rule.
    assert_eq!(
        stages[0]["recorded"],
        json!([pair.plan["target"]["sha256"]])
    );
    assert_eq!(workflow["pending_requests"], 3);
    assert_eq!(workflow["unpaired_groups"], json!([RULE_GROUP]));
    assert_eq!(stages[1]["role"]["id"], REVIEWER);
    assert_eq!(stages[2]["role"], Value::Null);
    assert_eq!(stages[2]["requests"], json!([]));

    let mut overlapping = pair.stages(&[REVIEWER, TRANSLATOR, REVIEWER]);
    for index in [0, 1] {
        assert_eq!(
            overlapping["stages"][index]["requested_by"],
            json!(["workflow", "selection"])
        );
        overlapping["stages"][index]["requested_by"] = json!(["workflow"]);
    }
    assert_eq!(overlapping, workflow);
    // Choosing only the translator does not drop the audit.
    assert_eq!(pair.stages(&[TRANSLATOR])["pending_requests"], 3);
    assert!(
        pair.error(&pair.pilot(
            "plan",
            &["--budget", "20000", "--role", "editorial.stylist"]
        ))
        .contains("is not a translation role")
    );

    let recorded = pair.json(&pair.audit(&pair.report(&workflow, json!([]))));
    let done = pair.stages(&[REVIEWER]);
    assert_eq!(done["pending_requests"], 0);
    assert_eq!(done["pending_input_bytes"], 0);
    assert_eq!(done["stages"][1]["recorded"], json!([recorded["sha256"]]));
    assert_eq!(done["stages"][2]["recorded"], json!([]));
}

#[test]
fn translation_roles_read_frozen_evidence_without_rationale_or_private_continuity() {
    let pair = Pair::new();
    let prepared = pair.json(&pair.pilot("prepare", &[]));
    let merged = &prepared["groups"][3];
    save_pilot_audit(
        &pair.demo,
        &prepared,
        "private_continuity",
        json!([{
            "id": uuid::Uuid::new_v4(), "group_id": MERGED_GROUP, "category": "continuity",
            "severity": "blocker", "target": merged["target"][0]["reference"],
            "rationale": SECRET, "suggested_repair": SECRET,
        }]),
    );
    let stages = pair.stages(&[REVIEWER]);
    assert!(!stages.to_string().contains(SECRET));

    let draft = pair.context(MERGED_GROUP, "draft");
    let audit = pair.context(MERGED_GROUP, "bilingual-audit");
    for packet in [&draft, &audit] {
        let sent = packet["request"].to_string();
        assert!(!sent.contains(SECRET));
        // The aligner's reasons would steer an independent reading.
        assert!(!sent.contains("Combine the final actions."));
        assert_eq!(
            packet["request"]["source"][0]["revision"],
            pair.plan["source"]
        );
        assert_eq!(
            packet["replay"]["role"],
            packet["request"]["role"]["binding"]
        );
    }
    assert_eq!(draft["request"]["role"]["binding"]["id"], TRANSLATOR);
    assert_eq!(draft["request"]["target"], json!([]));
    assert!(!draft["request"].to_string().contains("She waits."));
    assert_eq!(
        draft["request"]["role"]["permissions"],
        json!([
            "read_frozen_source",
            "read_translation_rules",
            "read_translation_references",
            "propose_target_draft"
        ])
    );
    assert_eq!(audit["request"]["role"]["binding"]["id"], REVIEWER);
    assert_eq!(
        audit["request"]["target"][0]["revision"],
        pair.plan["target"]
    );
    assert_eq!(
        audit["request"]["role"]["permissions"],
        json!([
            "report_finding",
            "read_frozen_source",
            "read_aligned_target",
            "read_translation_rules",
            "read_translation_references"
        ])
    );
    assert_eq!(
        stages["stages"][1]["requests"][2]["request_sha256"],
        audit["request_sha256"]
    );

    // A project can narrow a role, but not widen what the pass grants it.
    pair.override_role(TRANSLATOR, |role| {
        role["context"]["optional"] = json!([]);
        let permissions = role["permissions"].as_array_mut().unwrap();
        permissions.push(json!("propose_patch"));
        permissions.push(json!("read_aligned_target"));
    });
    let narrowed = pair.context(MERGED_GROUP, "draft");
    assert_eq!(
        narrowed["request"]["role"]["permissions"],
        draft["request"]["role"]["permissions"]
    );
    assert_eq!(narrowed["request"]["optional"], json!([]));
    assert_eq!(
        narrowed["omitted_by_role"],
        json!(["preceding_source", "preceding_target"])
    );
    assert_ne!(narrowed["request_sha256"], draft["request_sha256"]);
}

#[test]
fn a_role_audit_proves_its_requests_and_leads_only_to_a_target_repair() {
    let mut pair = Pair::new();
    let source = pair.demo.project.join("manuscript/station.md");
    let original = fs::read(&source).unwrap();
    let stages = pair.stages(&[]);
    let prepared = pair.json(&pair.pilot("prepare", &[]));
    let merged = &prepared["groups"][3];
    let target = &merged["target"][0]["reference"];
    let finding = uuid::Uuid::new_v4().to_string();
    let report = pair.report(
        &stages,
        json!([{
            "id": finding, "group_id": MERGED_GROUP, "category": "omission", "severity": "major",
            "source": merged["source"][0]["reference"], "target": target,
            "rationale": "The target leaves out that she notes the time.",
            "suggested_repair": "Restore the action.",
        }]),
    );

    let refused = |edit: &dyn Fn(&mut Value), reason: &str| {
        let mut changed = report.clone();
        edit(&mut changed);
        let error = pair.error(&pair.audit(&changed));
        assert!(error.contains(reason), "{error}");
    };
    let structure = "one audit request for each group";
    refused(
        &|report| {
            report["role_run"]["requests"].as_array_mut().unwrap().pop();
        },
        structure,
    );
    refused(
        &|report| report["role"] = json!("native_literary"),
        structure,
    );
    refused(
        &|report| {
            let draft = pair.context(MERGED_GROUP, "draft");
            report["role_run"]["requests"][2] =
                json!({"request_sha256": draft["request_sha256"], "replay": draft["replay"]});
        },
        structure,
    );
    refused(
        &|report| {
            report["role_run"]["requests"][0]["request_sha256"] =
                report["role_run"]["requests"][1]["request_sha256"].clone();
        },
        "requests have changed",
    );

    let audit = pair.json(&pair.audit(&report));
    assert!(
        pair.error(&pair.finalize(&[&audit]))
            .contains("unresolved blocking or major finding")
    );

    let repair_file = pair.demo._directory.path().join("role-repair.json");
    let replacement =
        text(&merged["target"][0]["text"]).replace("She waits.", "She notes the time and waits.");
    let mut repair = json!({
        "schema_version": 1, "audit_sha256": audit["sha256"], "finding_id": finding,
        "target": merged["source"][0]["reference"], "replacement": replacement,
    });
    let mut args = pilot_args("repair");
    args.push(repair_file.to_str().unwrap());
    fs::write(&repair_file, repair.to_string()).unwrap();
    let on_source = pair.demo.run(&args);
    assert!(String::from_utf8_lossy(&on_source.stderr).contains("exact target range"));
    repair["target"] = target.clone();
    fs::write(&repair_file, repair.to_string()).unwrap();
    let preview = pair.demo.json(&args);
    args.extend([
        "--accept",
        text(&preview["review_sha256"]),
        "--actor",
        "Author",
    ]);
    let applied = pair.demo.json(&args);
    assert_eq!(fs::read(&source).unwrap(), original);

    // The repaired target needs its own alignment and a fresh audit, and
    // the role's report is never the author's approval.
    let blocks = &applied["draft"]["revision"]["scenes"][0]["blocks"];
    pair.plan["target"] = applied["draft"]["target"].clone();
    for (group, targets) in [(0, vec![0]), (1, vec![1, 2]), (3, vec![3])] {
        pair.plan["groups"][group]["target_blocks"] = targets
            .into_iter()
            .map(|index: usize| blocks[index]["id"].clone())
            .collect();
    }
    pair.align();
    let again = pair.stages(&[]);
    assert_eq!(again["pending_requests"], 3);
    assert!(pair.error(&pair.audit(&report)).contains("audit is stale"));
    let clean = pair.json(&pair.audit(&pair.report(&again, json!([]))));
    assert!(
        pair.error(&pair.finalize(&[&clean]))
            .contains("each required role")
    );
    let prepared = pair.json(&pair.pilot("prepare", &[]));
    let others = ["private_continuity", "native_literary"]
        .map(|role| save_pilot_audit(&pair.demo, &prepared, role, json!([])));
    pair.json(&pair.finalize(&[&clean, &others[0], &others[1]]));
    assert!(
        !pair
            .demo
            .project
            .join("translations/en-GB/approvals")
            .exists()
    );
}

#[test]
fn changed_role_guidance_needs_new_requests_and_older_drafts_stay_usable() {
    let pair = Pair::new();
    let stages = pair.stages(&[]);
    let recorded = pair.json(&pair.audit(&pair.report(&stages, json!([]))));
    pair.override_role(REVIEWER, |role| {
        role["instructions"] = json!("Écoute surtout le rythme.");
    });
    // The report already recorded keeps its evidence.
    assert_eq!(
        pair.stages(&[])["stages"][1]["recorded"],
        json!([recorded["sha256"]])
    );
    let mut late = pair.report(&stages, json!([]));
    late["supersedes"] = json!([recorded["sha256"]]);
    late["revision_reason"] = json!("Read again.");
    assert!(
        pair.error(&pair.audit(&late))
            .contains("requests have changed")
    );

    let raw = pair.demo.run(&[
        "translation",
        "context",
        "--target",
        "en-GB",
        "--alignment",
        &pair.alignment,
        "--group",
        SPLIT_GROUP,
        "--budget",
        "20000",
    ]);
    let raw = String::from_utf8(raw.stdout).unwrap();
    let mut preview: Value = serde_json::from_str(&raw).unwrap();
    let response = pair.demo._directory.path().join("role-response.md");
    let context = pair.demo._directory.path().join("role-context.json");
    let stage = |preview: &Value, reply: &str| {
        fs::write(&context, preview.to_string()).unwrap();
        fs::write(&response, reply).unwrap();
        pair.demo.json(&stage_response_args(
            &response,
            &context,
            text(&preview["request_sha256"]),
        ))
    };
    let current = stage(&preview, "Maëlle listens closely and knows the signal.\r\n");

    // A context saved before passes had roles carries none.
    let project = text(&preview["project_id"]);
    let old = without_role(&raw);
    preview["request_sha256"] = json!(ContentHash::of(
        format!(
            "[\"{project}\",\"{}\"]",
            ContentHash::of(old.as_bytes()).as_str()
        )
        .as_bytes()
    ));
    preview["request"].as_object_mut().unwrap().remove("role");
    preview["replay"].as_object_mut().unwrap().remove("role");
    let older = stage(&preview, "Maëlle listens and recognises the signal.\r\n");

    pair.override_role(TRANSLATOR, |role| {
        role["instructions"] = json!("Garde les phrases courtes.");
    });
    let stale = pair
        .demo
        .run(&accept_response_args(text(&current["sha256"])));
    assert!(String::from_utf8_lossy(&stale.stderr).contains("drafting request has changed"));
    pair.demo
        .success(&accept_response_args(text(&older["sha256"])));
}

/// The compact request bytes as they were before passes had roles. Keys keep
/// the order they were sent in, which a parsed value would lose.
fn without_role(preview: &str) -> String {
    let start = preview.find("\n  \"request\": ").unwrap();
    let mut compact = String::new();
    let (mut quoted, mut escaped) = (false, false);
    for letter in preview[start..].chars() {
        if quoted || !letter.is_whitespace() {
            compact.push(letter);
        }
        quoted ^= letter == '"' && !escaped;
        escaped = letter == '\\' && !escaped;
    }
    let request = compact
        .strip_prefix("\"request\":")
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap();
    let role = request.find("\"role\":{").unwrap();
    let after = request.find("\"source_locale\"").unwrap();
    format!("{}{}", &request[..role], &request[after..])
}
