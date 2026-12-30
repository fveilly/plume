use super::{Demo, fixture_subject, fs, write_json};
use narrative_core::{ByteRange, ContentHash};
use narrative_index::knowledge::{self, Refresh, Scope, Target};
use narrative_project::{
    Project,
    canon::{Authority, Visibility},
    knowledge::{
        AssertionRevision, Attribution, Branch, Cardinality, Discovery, Disposition,
        EpistemicStatus, LiteraryRelation, LiteraryUsage, Modality, Polarity, Property, Provenance,
        Records, ReviewStatus, SourceAnchor, Support, SupportBasis, SupportRelation, SupportState,
        Value, ValueType,
    },
};
use std::time::{Duration, Instant};
use uuid::Uuid;

const WORDS_PER_PARAGRAPH: usize = 100;
const PARAGRAPHS_PER_CHAPTER: usize = 50;
const SAMPLES: usize = 60;
const LIMIT: usize = 20;
const USAGE: &str = "Camille consulte cette marque.";
const SCOPE: Scope<'static> = Scope::Author {
    branch: Branch::Main,
    include_history: false,
};

#[test]
#[ignore = "release-mode benchmark with 1,080 timed queries"]
fn knowledge_reference_timings() {
    for words in [25_000, 100_000, 300_000] {
        let demo = Demo::new();
        let project = Project::open(&demo.project).unwrap();
        let chapters = words / (WORDS_PER_PARAGRAPH * PARAGRAPHS_PER_CHAPTER);
        let records = scale_fixture(&demo, &project, chapters);
        let knowledge_bytes = fs::metadata(demo.project.join("bible/knowledge.json"))
            .unwrap()
            .len();
        let start = Instant::now();
        assert_eq!(knowledge::refresh(&project).unwrap(), Refresh::Rebuilt);
        let rebuild = start.elapsed();
        assert_eq!(knowledge::refresh(&project).unwrap(), Refresh::Unchanged);
        let index_bytes = fs::metadata(project.search_database_path().unwrap())
            .unwrap()
            .len();
        println!(
            "{words} words, {chapters} chapters, {} properties, {} assertions, {} usages, {} dispositions, {knowledge_bytes} portable bytes, {index_bytes} index bytes, {:.2} ms knowledge rebuild",
            records.properties.len(),
            records.assertions.len(),
            records.usages.len(),
            project.knowledge_reviews().unwrap().len(),
            millis(rebuild)
        );

        let mut disk = [Vec::new(), Vec::new(), Vec::new()];
        let mut cli = [Vec::new(), Vec::new(), Vec::new()];
        for sample in 0..SAMPLES {
            let index = sample * (records.properties.len() - 1) / (SAMPLES - 1);
            let property = records.properties[index].id;
            let property_text = property.to_string();
            let assertion = records.assertions[index].reference().unwrap();
            let passage = &records.usages[index].target.source;
            let assertion_path = write_json(&demo, "timed-assertion.json", &assertion);
            let passage_path = write_json(&demo, "timed-passage.json", passage);
            let queries = [
                (
                    Target::Property(property),
                    "--property",
                    property_text.as_str(),
                    2,
                ),
                (
                    Target::Assertion(&assertion),
                    "--assertion",
                    assertion_path.to_str().unwrap(),
                    2,
                ),
                (
                    Target::Passage(passage),
                    "--passage",
                    passage_path.to_str().unwrap(),
                    1,
                ),
            ];
            for offset in 0..queries.len() {
                let family = (sample + offset) % queries.len();
                let (target, option, argument, hits) = queries[family];
                let start = Instant::now();
                let report = knowledge::author_references(&project, target, SCOPE, LIMIT).unwrap();
                disk[family].push(start.elapsed());
                assert_eq!(report.hits.len(), hits);
                assert!(report.hits.iter().all(|hit| hit.property_id == property));
                assert!(!report.has_more);

                let start = Instant::now();
                let response =
                    demo.success(&["knowledge", "references", option, argument, "--limit", "20"]);
                cli[family].push(start.elapsed());
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&response.stdout).unwrap(),
                    serde_json::to_value(report).unwrap()
                );
            }
        }
        for (family, name) in ["property", "assertion", "passage"].into_iter().enumerate() {
            let (disk_p50, disk_p95) = percentiles(&mut disk[family]);
            let (cli_p50, cli_p95) = percentiles(&mut cli[family]);
            println!(
                "{name:9} API p50 {disk_p50:7.2} ms p95 {disk_p95:7.2} ms | CLI p50 {cli_p50:7.2} ms p95 {cli_p95:7.2} ms"
            );
        }
    }
}

fn scale_fixture(demo: &Demo, project: &Project, chapters: usize) -> Records {
    let paths = (0..chapters)
        .map(|chapter| {
            let path = demo
                ._directory
                .path()
                .join(format!("{chapter:03}-register.md"));
            let mut source = String::new();
            for paragraph in 0..PARAGRAPHS_PER_CHAPTER {
                let front = format!("{} {USAGE} ", support_quote(chapter, paragraph));
                let remainder = WORDS_PER_PARAGRAPH - front.split_whitespace().count();
                source.push_str(&front);
                source.push_str(&"pluie ".repeat(remainder));
                source.push_str("\n\n");
            }
            assert_eq!(
                source.split_whitespace().count(),
                WORDS_PER_PARAGRAPH * PARAGRAPHS_PER_CHAPTER
            );
            fs::write(&path, source).unwrap();
            path
        })
        .collect::<Vec<_>>();
    let preview = project.preview_import(&paths).unwrap();
    assert_eq!(
        project
            .import_reviewed(&paths, &preview.preview_sha256)
            .unwrap()
            .len(),
        chapters
    );
    let subject = fixture_subject(demo, project);
    let mut records = Records {
        schema_version: Default::default(),
        project_id: project.config().project_id,
        properties: Vec::new(),
        assertions: Vec::new(),
        usages: Vec::new(),
    };
    for chapter in 0..chapters {
        let frozen = project.chapter(chapter + 1).unwrap();
        let revision = frozen.revision();
        let blocks = &revision.scenes[0].blocks;
        assert_eq!(revision.scenes.len(), 1);
        assert_eq!(blocks.len(), PARAGRAPHS_PER_CHAPTER);
        for (paragraph, block) in blocks.iter().enumerate() {
            let anchor = |quote: &str, from: usize| {
                let start = from
                    + frozen.source()[from..block.byte_range.end]
                        .find(quote)
                        .unwrap();
                let mut source = revision.source_ref(frozen.chapter().document_id, block);
                source.byte_range = ByteRange::from(start..start + quote.len());
                SourceAnchor {
                    source,
                    quote: quote.into(),
                    span_sha256: ContentHash::of(quote.as_bytes()),
                }
            };
            let support = anchor(&support_quote(chapter, paragraph), block.byte_range.start);
            let usage = anchor(USAGE, support.source.byte_range.end);
            let property_id = Uuid::new_v4();
            records.properties.push(Property {
                id: property_id,
                subject_id: subject,
                predicate: format!("register.c{chapter}.p{paragraph}"),
                argument_key: None,
                cardinality: Cardinality::Single,
                value_type: ValueType::Text,
                persistence: Default::default(),
            });
            let assertion = AssertionRevision {
                id: Uuid::new_v4(),
                revision_id: Uuid::new_v4(),
                revision_number: 1.try_into().unwrap(),
                previous: None,
                property_id,
                value: Value::Text {
                    text: "marque bleue".into(),
                },
                story_scope: Default::default(),
                modality: Modality::AsStated,
                polarity: Polarity::Positive,
                attribution: Attribution::Narrator,
                epistemic_status: EpistemicStatus::Observation,
                authority: Authority::Draft,
                review_status: ReviewStatus::Pending,
                visibility: Visibility::AuthorOnly,
                branch: Branch::Main,
                supports: vec![Support {
                    id: Uuid::new_v4(),
                    relation: SupportRelation::Supports,
                    state: SupportState::Active,
                    basis: SupportBasis::Candidate,
                    attribution: Attribution::Narrator,
                    provenance: Provenance::Text { anchor: support },
                }],
                qualification: None,
            };
            records.usages.push(LiteraryUsage {
                id: Uuid::new_v4(),
                property_id,
                assertion: Some(assertion.reference().unwrap()),
                target: usage,
                relation: LiteraryRelation::DependsOn,
                discovery: Discovery::Manual,
                rationale: "The next action refers to the same register.".into(),
                story_scope: Default::default(),
                review_status: ReviewStatus::Pending,
                visibility: Visibility::AuthorOnly,
                branch: Branch::Main,
            });
            records.assertions.push(assertion);
        }
    }
    project.save_knowledge_draft(None, &records).unwrap();
    for index in (0..records.properties.len()).step_by(PARAGRAPHS_PER_CHAPTER) {
        let assertion = records
            .assertion_review_binding(records.assertions[index].revision_id)
            .unwrap();
        let usage = records
            .usage_review_binding(records.usages[index].id)
            .unwrap();
        for binding in [assertion, usage] {
            project
                .review_knowledge(&binding, Disposition::Approved, "Synthetic reviewer")
                .unwrap();
        }
    }
    records
}

fn support_quote(chapter: usize, paragraph: usize) -> String {
    format!("Le registre R{chapter:02}-{paragraph:02} porte une marque bleue.")
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

fn percentiles(samples: &mut [Duration]) -> (f64, f64) {
    samples.sort_unstable();
    let at = |percent: usize| millis(samples[(samples.len() * percent).div_ceil(100) - 1]);
    (at(50), at(95))
}
