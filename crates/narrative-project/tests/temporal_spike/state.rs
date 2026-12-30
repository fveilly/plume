use super::{
    Cases, interval, matches_schedule,
    network::{Constraint, Failure, Network, Work},
    order::{Change, last_changes},
};
use std::collections::BTreeSet;

const EFFECT_COUNT: usize = 4;
const QUERY: usize = 5;
const NODES: usize = QUERY + 1;

#[derive(Clone, Copy)]
enum Effect {
    Set(u8),
    Add(u8),
    Remove(u8),
}

impl Effect {
    fn apply(self, state: u8) -> u8 {
        match self {
            Self::Set(members) => members,
            Self::Add(members) => state | members,
            Self::Remove(members) => state & !members,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Projection {
    Complete(BTreeSet<u8>),
    Incomplete,
}

/// Evaluate one small interacting set of effects against a query marker. Each
/// overlay is feasible only when every effect at the query tick precedes the marker.
fn project(
    base: &[Constraint],
    effects: [Effect; EFFECT_COUNT],
    initial: u8,
    order_limit: usize,
    work: &mut Work,
) -> Result<Projection, Failure> {
    let mut order = [1, 2, 3, 4, QUERY];
    let mut values = BTreeSet::new();
    let mut overlay = base.to_vec();
    for _ in 0..order_limit {
        overlay.truncate(base.len());
        overlay.extend(order.windows(2).map(|pair| Constraint {
            from: pair[0],
            to: pair[1],
            lower: Some(i64::from(pair[0] == QUERY)),
            upper: None,
        }));
        let network = Network::new(NODES, &overlay)?;
        match network.certify(QUERY, work) {
            Ok(_) => {
                let value = order
                    .iter()
                    .take_while(|&&node| node != QUERY)
                    .fold(initial, |value, &node| effects[node - 1].apply(value));
                values.insert(value);
            }
            Err(Failure::Inconsistent(_)) => {}
            Err(Failure::WorkLimit) => return Ok(Projection::Incomplete),
            Err(other) => return Err(other),
        }
        if !advance_order(&mut order) {
            return Ok(Projection::Complete(values));
        }
    }
    Ok(Projection::Incomplete)
}

fn advance_order(order: &mut [usize]) -> bool {
    let Some(pivot) = order.windows(2).rposition(|pair| pair[0] < pair[1]) else {
        return false;
    };
    let successor = order.iter().rposition(|&item| item > order[pivot]).unwrap();
    order.swap(pivot, successor);
    order[pivot + 1..].reverse();
    true
}

fn schedule_values(
    times: &[i64; NODES],
    effects: &[Effect; EFFECT_COUNT],
    remaining: u8,
    current: u8,
    values: &mut BTreeSet<u8>,
) {
    let available = (1..=EFFECT_COUNT).filter(|&node| remaining & (1 << node) != 0);
    let Some(earliest) = available.clone().map(|node| times[node]).min() else {
        values.insert(current);
        return;
    };
    for node in available.filter(|&node| times[node] == earliest) {
        schedule_values(
            times,
            effects,
            remaining ^ (1 << node),
            effects[node - 1].apply(current),
            values,
        );
    }
}

// Exhaust integer schedules with origin zero, then try the possible orders of
// tied effects at each concrete schedule. This oracle uses no temporal solver.
fn scheduled_states(
    constraints: &[Constraint],
    effects: &[Effect; EFFECT_COUNT],
    initial: u8,
) -> BTreeSet<u8> {
    let mut values = BTreeSet::new();
    for mut assignment in 0..4_i64.pow(5) {
        let mut times = [0; NODES];
        for time in &mut times[1..] {
            *time = assignment % 4;
            assignment /= 4;
        }
        if matches_schedule(constraints, &times) {
            let present = (1..=EFFECT_COUNT)
                .filter(|&node| times[node] <= times[QUERY])
                .fold(0, |mask, node| mask | (1 << node));
            schedule_values(&times, effects, present, initial, &mut values);
        }
    }
    values
}

/// What the production search says about one member. Each member is a value of its own, so an
/// effect on another one leaves it alone.
fn member_values(
    constraints: &[Constraint],
    effects: [Effect; EFFECT_COUNT],
    initial: u8,
    member: u8,
) -> BTreeSet<bool> {
    let changes: Vec<_> = effects
        .iter()
        .enumerate()
        .filter_map(|(index, effect)| {
            let value = match effect {
                Effect::Set(members) => members & member != 0,
                Effect::Add(members) if members & member != 0 => true,
                Effect::Remove(members) if members & member != 0 => false,
                _ => return None,
            };
            Some((index + 1, value))
        })
        .collect();
    let nodes: Vec<_> = changes
        .iter()
        .map(|&(node, _)| Change {
            node: Some(node),
            certain: true,
        })
        .collect();
    last_changes(NODES, constraints, QUERY, &nodes, &mut Work::new(100_000))
        .unwrap()
        .iter()
        .map(|case| {
            case.change
                .map_or(initial & member != 0, |index| changes[index].1)
        })
        .collect()
}

#[test]
fn partial_order_projection_matches_250_exhaustive_integer_oracles() {
    let mut cases = Cases(607);
    let mut shapes = [0; 3];
    for case in 0..250 {
        let mut constraints = (1..NODES)
            .map(|node| interval(0, node, 0, 3))
            .collect::<Vec<_>>();
        for _ in 0..cases.below(5) {
            constraints.push(cases.constraint(NODES, -3, 3));
        }
        let effects = std::array::from_fn(|_| {
            let member = 1 << cases.below(3);
            match cases.below(3) {
                0 => Effect::Set(member),
                1 => Effect::Add(member),
                _ => Effect::Remove(member),
            }
        });
        let initial = 1;
        let expected = scheduled_states(&constraints, &effects, initial);
        shapes[expected.len().min(2)] += 1;
        let actual = project(&constraints, effects, initial, 120, &mut Work::new(100_000)).unwrap();
        for member in 0..3 {
            assert_eq!(
                member_values(&constraints, effects, initial, 1 << member),
                expected
                    .iter()
                    .map(|state| state & (1 << member) != 0)
                    .collect::<BTreeSet<_>>(),
                "case {case}, member {member}"
            );
        }
        assert_eq!(actual, Projection::Complete(expected), "case {case}");
    }
    assert!(shapes.into_iter().all(|count| count > 0));
    let [inconsistent, resolved, ambiguous] = shapes;
    println!(
        "250 state cases, {inconsistent} inconsistent, {resolved} resolved, {ambiguous} ambiguous"
    );
}

#[test]
fn ordered_effects_include_the_boundary_and_preserve_unaffected_members() {
    let effects = [
        Effect::Set(1),
        Effect::Add(2),
        Effect::Remove(1),
        Effect::Add(4),
    ];
    for (tick, expected) in [(0, 0), (1, 1), (2, 3), (3, 2), (4, 6)] {
        let constraints = [
            interval(0, 1, 1, 1),
            interval(0, 2, 2, 2),
            interval(0, 3, 3, 3),
            interval(0, 4, 4, 4),
            interval(0, QUERY, tick, tick),
        ];
        assert_eq!(
            project(&constraints, effects, 0, 120, &mut Work::new(100_000)).unwrap(),
            Projection::Complete(BTreeSet::from([expected]))
        );
    }
}

#[test]
fn capped_orders_and_edge_budget_cannot_certify_a_single_observed_state() {
    let constraints = (1..NODES)
        .map(|node| interval(0, node, 1, 1))
        .collect::<Vec<_>>();
    let effects = [
        Effect::Set(1),
        Effect::Set(2),
        Effect::Add(4),
        Effect::Remove(4),
    ];
    assert_eq!(
        project(&constraints, effects, 0, 120, &mut Work::new(100_000)).unwrap(),
        Projection::Complete(BTreeSet::from([1, 2, 5, 6]))
    );
    assert_eq!(
        project(&constraints, effects, 0, 1, &mut Work::new(100_000)).unwrap(),
        Projection::Incomplete
    );
    assert_eq!(
        project(&constraints, effects, 0, 120, &mut Work::new(1)).unwrap(),
        Projection::Incomplete
    );

    let commuting = [
        Effect::Add(1),
        Effect::Add(2),
        Effect::Add(4),
        Effect::Add(8),
    ];
    assert_eq!(
        project(&constraints, commuting, 0, 120, &mut Work::new(100_000)).unwrap(),
        Projection::Complete(BTreeSet::from([15]))
    );
}
