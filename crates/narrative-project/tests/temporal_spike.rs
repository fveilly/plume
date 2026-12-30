//! Checks the production temporal network against independent oracles, and the K1-C state gate.

// The same source file as the library's private module.
#[allow(dead_code)]
#[path = "../src/chronology/network.rs"]
mod network;
#[allow(dead_code)]
#[path = "../src/chronology/order.rs"]
mod order;
#[path = "temporal_spike/state.rs"]
mod state;

use narrative_core::ByteRange;
use narrative_project::{Project, RevisionBinding};
use network::{Bounds, Constraint, Failure, Network, WitnessEdge, Work};
use std::fs;

fn interval(from: usize, to: usize, lower: i64, upper: i64) -> Constraint {
    Constraint {
        from,
        to,
        lower: Some(lower),
        upper: Some(upper),
    }
}

fn matches_schedule(constraints: &[Constraint], times: &[i64]) -> bool {
    constraints.iter().all(|edge| {
        let difference = times[edge.to] - times[edge.from];
        edge.lower.is_none_or(|lower| difference >= lower)
            && edge.upper.is_none_or(|upper| difference <= upper)
    })
}

struct Cases(u64);

impl Cases {
    fn below(&mut self, bound: usize) -> usize {
        // Explicit generator and seeds keep the Rust cases reproducible across platforms.
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(bound).unwrap()).unwrap()
    }

    fn tick(&mut self, floor: i64, ceiling: i64) -> i64 {
        floor + i64::try_from(self.below(usize::try_from(ceiling - floor + 1).unwrap())).unwrap()
    }

    fn constraint(&mut self, nodes: usize, floor: i64, ceiling: i64) -> Constraint {
        let from = self.below(nodes);
        let to = self.below(nodes);
        let a = self.tick(floor, ceiling);
        let b = self.tick(floor, ceiling);
        Constraint {
            from,
            to,
            lower: (self.below(4) != 0).then_some(a.min(b)),
            upper: (self.below(4) != 0).then_some(a.max(b)),
        }
    }
}

#[test]
fn bounded_schedules_match_all_pairwise_intervals_on_500_networks() {
    let mut cases = Cases(813);
    let mut feasible = 0;
    for case in 0..500 {
        let mut constraints = (1..4)
            .map(|node| interval(0, node, 0, 5))
            .collect::<Vec<_>>();
        let mut times = vec![];
        for _ in 0..1 + cases.below(6) {
            constraints.push(cases.constraint(4, -5, 5));
        }
        for a in 0..=5 {
            for b in 0..=5 {
                for c in 0..=5 {
                    let schedule = [0, a, b, c];
                    if matches_schedule(&constraints, &schedule) {
                        times.push(schedule);
                    }
                }
            }
        }
        let mut work = Work::new(10_000);
        let graph = Network::new(4, &constraints).unwrap();
        let result = graph.certify(0, &mut work);
        if times.is_empty() {
            assert_witness(result.err().unwrap(), &constraints);
            continue;
        }
        feasible += 1;
        let certified = result.unwrap();
        for from in 0..4 {
            for to in 0..4 {
                let differences = times.iter().map(|time| i128::from(time[to] - time[from]));
                let expected = Bounds {
                    lower: differences.clone().min(),
                    upper: differences.max(),
                };
                assert_eq!(
                    certified.bounds(from, to, &mut work).unwrap(),
                    expected,
                    "case {case}"
                );
            }
        }
    }
    assert!((1..500).contains(&feasible));
    println!("500 enumerated networks, {feasible} feasible");
}

fn dense_bounds(nodes: usize, constraints: &[Constraint]) -> Vec<Vec<Option<i128>>> {
    let mut bounds = vec![vec![None; nodes]; nodes];
    for (node, row) in bounds.iter_mut().enumerate() {
        row[node] = Some(0);
    }
    fn tighten(bound: &mut Option<i128>, candidate: i128) {
        *bound = Some(bound.map_or(candidate, |old| old.min(candidate)));
    }
    for constraint in constraints {
        if let Some(upper) = constraint.upper {
            tighten(
                &mut bounds[constraint.from][constraint.to],
                i128::from(upper),
            );
        }
        if let Some(lower) = constraint.lower {
            tighten(
                &mut bounds[constraint.to][constraint.from],
                -i128::from(lower),
            );
        }
    }
    for via in 0..nodes {
        let suffixes = bounds[via].clone();
        for row in &mut bounds {
            if let Some(prefix) = row[via] {
                for (bound, suffix) in row.iter_mut().zip(&suffixes) {
                    if let Some(suffix) = suffix {
                        tighten(bound, prefix + suffix);
                    }
                }
            }
        }
    }
    bounds
}

#[test]
fn sparse_results_and_cycle_proofs_match_a_dense_oracle_on_1000_networks() {
    let mut cases = Cases(2_026);
    let mut conflicts = 0;
    let mut finite_bounds = 0;
    let mut unbounded_sides = 0;
    for case in 0..1_000 {
        let nodes = 2 + cases.below(7);
        let constraints = (0..1 + cases.below(nodes * 2))
            .map(|_| cases.constraint(nodes, -6, 6))
            .collect::<Vec<_>>();
        let dense = dense_bounds(nodes, &constraints);
        let dense_conflict = (0..nodes).any(|node| dense[node][node] < Some(0));
        let graph = Network::new(nodes, &constraints).unwrap();
        let mut sparse_conflict = false;
        for from in 0..nodes {
            let mut work = Work::new(10_000);
            match graph.certify(from, &mut work) {
                Err(failure) => {
                    assert_witness(failure, &constraints);
                    sparse_conflict = true;
                }
                Ok(component) if !dense_conflict => {
                    let spread = component.spread(from, &mut work).unwrap();
                    for to in 0..nodes {
                        let expected = Bounds {
                            lower: dense[to][from].map(|distance| -distance),
                            upper: dense[from][to],
                        };
                        if let Some((_, bounds)) = spread.iter().find(|(node, _)| *node == to) {
                            assert_eq!(*bounds, expected, "case {case}");
                        }
                        match component.bounds(from, to, &mut work) {
                            Ok(bounds) => assert_eq!(bounds, expected, "case {case}"),
                            Err(Failure::OutsideComponent) => {
                                assert_eq!(
                                    expected,
                                    Bounds {
                                        lower: None,
                                        upper: None
                                    }
                                );
                            }
                            Err(failure) => panic!("case {case}: {failure:?}"),
                        }
                        finite_bounds += usize::from(expected.upper.is_some());
                        unbounded_sides += usize::from(expected.lower.is_none());
                    }
                }
                Ok(_) => {}
            }
        }
        assert_eq!(sparse_conflict, dense_conflict, "case {case}");
        conflicts += usize::from(sparse_conflict);
    }
    assert!((1..1_000).contains(&conflicts));
    assert!(finite_bounds > 1_000);
    assert!(unbounded_sides > 1_000);
    println!(
        "1000 sparse networks, {conflicts} inconsistent, {finite_bounds} finite upper bounds, {unbounded_sides} unbounded lower bounds"
    );
}

fn assert_witness(failure: Failure, inputs: &[Constraint]) -> Vec<WitnessEdge> {
    let Failure::Inconsistent(cycle) = failure else {
        panic!("expected cycle: {failure:?}")
    };
    assert!(!cycle.is_empty());
    assert!(cycle.iter().map(|edge| edge.weight).sum::<i128>() < 0);
    for (edge, next) in cycle.iter().zip(cycle.iter().cycle().skip(1)) {
        assert_eq!(edge.to, next.from);
        let input = inputs[edge.constraint];
        let upper = (edge.from, edge.to) == (input.from, input.to)
            && input.upper.map(i128::from) == Some(edge.weight);
        let lower = (edge.from, edge.to) == (input.to, input.from)
            && input.lower.map(|tick| -i128::from(tick)) == Some(edge.weight);
        assert!(upper || lower);
    }
    cycle
}

#[test]
fn arrival_bounds_and_deadlines_use_exact_source_witnesses() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("voyage");
    let source = scratch.path().join("voyage.md");
    fs::write(&source, "# Voyage\n\nDeparture is on day 2 to 4.\n\nThe ferry takes 3 days.\n\nThe gate closes after day 4.\n").unwrap();
    let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
    project.import(&source).unwrap();
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let binding = RevisionBinding {
        document_id: chapter.chapter().document_id,
        revision_id: revision.id,
        sha256: revision.sha256.clone(),
    };
    let blocks = &revision.scenes[0].blocks;
    let evidence = [&blocks[1], &blocks[2], &blocks[3]].map(|block| narrative_core::SourceRef {
        document_id: binding.document_id,
        revision_id: binding.revision_id,
        revision_sha256: binding.sha256.clone(),
        block_id: block.id,
        byte_range: block.byte_range,
    });

    let mut work = Work::new(200);
    let mut constraints = vec![interval(0, 1, 2, 4), interval(1, 2, 3, 3)];
    let journey = Network::new(4, &constraints)
        .unwrap()
        .certify(0, &mut work)
        .unwrap();
    assert_eq!(
        journey.bounds(0, 2, &mut work).unwrap(),
        Bounds {
            lower: Some(5),
            upper: Some(7)
        }
    );
    assert!(matches!(
        journey.bounds(0, 3, &mut work),
        Err(Failure::OutsideComponent)
    ));
    constraints.push(Constraint {
        from: 0,
        to: 2,
        lower: None,
        upper: Some(5),
    });
    let overlay = Network::new(4, &constraints)
        .unwrap()
        .certify(0, &mut work)
        .unwrap();
    assert_eq!(
        overlay.bounds(0, 1, &mut work).unwrap(),
        Bounds {
            lower: Some(2),
            upper: Some(2)
        }
    );
    constraints[2].upper = Some(4);
    let rejected = Network::new(4, &constraints)
        .unwrap()
        .certify(0, &mut work)
        .err()
        .unwrap();
    let cycle = assert_witness(rejected, &constraints);
    let mut implicated = cycle
        .iter()
        .map(|edge| &evidence[edge.constraint])
        .collect::<Vec<_>>();
    implicated.sort_by_key(|anchor| anchor.byte_range.start);
    assert_eq!(implicated, evidence.iter().collect::<Vec<_>>());
    for (anchor, quote) in implicated.into_iter().zip([
        "Departure is on day 2 to 4.",
        "The ferry takes 3 days.",
        "The gate closes after day 4.",
    ]) {
        let ByteRange { start, end } = anchor.byte_range;
        assert_eq!(chapter.source()[start..end].trim(), quote);
    }
    assert_eq!(
        fs::read(root.join("manuscript/voyage.md")).unwrap(),
        fs::read(source).unwrap()
    );
}

#[test]
fn checked_arithmetic_and_local_certification_do_not_overstate_coverage() {
    let constraints = [
        interval(0, 1, i64::MIN, i64::MIN),
        interval(1, 2, i64::MIN, i64::MIN),
        Constraint {
            from: 3,
            to: 3,
            lower: None,
            upper: Some(-1),
        },
        Constraint {
            from: 2,
            to: 3,
            lower: None,
            upper: None,
        },
    ];
    let graph = Network::new(10_000, &constraints).unwrap();
    let mut small_budget = Work::new(1);
    assert!(matches!(
        graph.certify(0, &mut small_budget),
        Err(Failure::WorkLimit)
    ));
    let mut work = Work::new(100);
    let valid = graph.certify(0, &mut work).unwrap();
    assert!(matches!(
        valid.bounds(0, 2, &mut Work::new(1)),
        Err(Failure::WorkLimit)
    ));
    let sum = i128::from(i64::MIN) * 2;
    assert_eq!(
        valid.bounds(0, 2, &mut work).unwrap(),
        Bounds {
            lower: Some(sum),
            upper: Some(sum)
        }
    );
    assert!(matches!(
        valid.bounds(0, 3, &mut work),
        Err(Failure::OutsideComponent)
    ));
    assert_witness(graph.certify(3, &mut work).err().unwrap(), &constraints);

    assert!(matches!(
        Network::new(1, &[interval(0, 1, 0, 0)]),
        Err(Failure::InvalidEndpoint)
    ));
    assert!(matches!(
        Network::new(2, &[interval(0, 1, 2, 1)]),
        Err(Failure::InvalidInterval)
    ));
}

#[test]
fn long_chains_stay_cheap_in_any_listing_order() {
    let nodes = 5_000;
    let mut constraints = (1..nodes)
        .map(|node| interval(node - 1, node, 1, 3))
        .collect::<Vec<_>>();
    let limit = 100_000;
    let mut cases = Cases(41);
    for order in ["forward", "reverse", "shuffled"] {
        match order {
            "reverse" => constraints.reverse(),
            "shuffled" => {
                for index in (1..constraints.len()).rev() {
                    constraints.swap(index, cases.below(index + 1));
                }
            }
            _ => {}
        }
        for anchor in [0, nodes / 2, nodes - 1] {
            let mut work = Work::new(limit);
            let chain = Network::new(nodes, &constraints).unwrap();
            let chain = chain.certify(anchor, &mut work).unwrap();
            println!("{order} from {anchor}: {} scans", limit - work.remaining);
            let mut work = Work::new(limit);
            let far = chain.spread(0, &mut work).unwrap();
            let (_, last) = far.iter().find(|(node, _)| *node == nodes - 1).unwrap();
            assert_eq!((last.lower, last.upper), (Some(4_999), Some(14_997)));
        }
        // A contradiction over the whole chain is found without a pass for every point.
        let mut late = constraints.clone();
        late.push(interval(0, nodes - 1, 0, 4_998));
        let mut work = Work::new(20_000_000);
        let failure = Network::new(nodes, &late)
            .unwrap()
            .certify(0, &mut work)
            .err()
            .unwrap();
        println!(
            "{order} contradiction: {} scans",
            20_000_000 - work.remaining
        );
        assert_eq!(assert_witness(failure, &late).len(), nodes);
    }
}
