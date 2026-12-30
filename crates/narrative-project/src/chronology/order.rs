//! Finds which recorded change can be the last one at a moment, when some orders are unknown.

use super::network::{Bounds, Constraint, Failure, Network, Work};
use std::collections::HashMap;

/// Where each connected point lies, relative to one of them.
pub(super) type Distances = HashMap<usize, Bounds>;

#[derive(Clone, Copy, Debug)]
pub(super) struct Change {
    /// None when nothing recorded places the change.
    pub node: Option<usize>,
    /// Whether the change happened. One that is not certain never rules out an earlier value.
    pub certain: bool,
}

/// One way the story can stand at the moment.
#[derive(Debug)]
pub(super) struct Case {
    /// The last change so far. None when no change has happened yet.
    pub change: Option<usize>,
    /// Distances from that change. Empty when it has no place.
    pub from_change: Distances,
}

pub(super) fn distances(
    nodes: usize,
    constraints: &[Constraint],
    from: usize,
    work: &mut Work,
) -> Result<Distances, Failure> {
    let component = Network::new(nodes, constraints)?.certify(from, work)?;
    Ok(component.spread(from, work)?.into_iter().collect())
}

/// Lists every change that some schedule makes the last one at or before the moment. Changes at
/// the same tick can happen in either order.
pub(super) fn last_changes(
    nodes: usize,
    constraints: &[Constraint],
    moment: usize,
    changes: &[Change],
    work: &mut Work,
) -> Result<Vec<Case>, Failure> {
    let certain: Vec<_> = changes
        .iter()
        .filter(|change| change.certain)
        .filter_map(|change| change.node)
        .collect();
    let mut search = Search {
        nodes,
        constraints: constraints.to_vec(),
        moment,
        work,
    };
    let mut cases = Vec::new();
    if search.possible(None, &certain)? {
        cases.push(Case {
            change: None,
            from_change: Distances::new(),
        });
    }
    for (index, change) in changes.iter().enumerate() {
        let Some(node) = change.node else {
            cases.push(Case {
                change: Some(index),
                from_change: Distances::new(),
            });
            continue;
        };
        search.constraints.push(at_or_before(node, moment));
        let others: Vec<_> = certain
            .iter()
            .copied()
            .filter(|&other| other != node)
            .collect();
        if search.possible(Some(node), &others)? {
            cases.push(Case {
                change: Some(index),
                from_change: distances(nodes, &search.constraints, node, search.work)?,
            });
        }
        search.constraints.pop();
    }
    Ok(cases)
}

struct Search<'a> {
    nodes: usize,
    constraints: Vec<Constraint>,
    moment: usize,
    work: &'a mut Work,
}

impl Search<'_> {
    /// Whether every other change can fall before the last one or after the moment. Only the ones
    /// the recorded chronology leaves open are tried both ways.
    fn possible(&mut self, last: Option<usize>, others: &[usize]) -> Result<bool, Failure> {
        let place = |from, search: &mut Self| match distances(
            search.nodes,
            &search.constraints,
            from,
            search.work,
        ) {
            Ok(distances) => Ok(Some(distances)),
            Err(Failure::Inconsistent(_)) => Ok(None),
            Err(failure) => Err(failure),
        };
        let Some(from_moment) = place(self.moment, self)? else {
            return Ok(false);
        };
        let from_last = match last {
            Some(node) => match place(node, self)? {
                Some(distances) => Some(distances),
                None => return Ok(false),
            },
            None => None,
        };
        let mut open = Vec::new();
        for &node in others {
            let moment = from_moment.get(&node);
            if moment.is_some_and(|gap| gap.lower.is_some_and(|gap| gap >= 1)) {
                continue;
            }
            let reached = moment.is_some_and(|gap| gap.upper.is_some_and(|gap| gap <= 0));
            let follows = match &from_last {
                None => true,
                Some(distances) => {
                    let gap = distances.get(&node);
                    if gap.is_some_and(|gap| gap.upper.is_some_and(|gap| gap <= 0)) {
                        continue;
                    }
                    gap.is_some_and(|gap| gap.lower.is_some_and(|gap| gap >= 1))
                }
            };
            if reached && follows {
                return Ok(false);
            }
            open.push(node);
        }
        let Some((&node, rest)) = open.split_first() else {
            return Ok(true);
        };
        let choices = [
            last.map(|last| at_or_before(node, last)),
            Some(Constraint {
                from: self.moment,
                to: node,
                lower: Some(1),
                upper: None,
            }),
        ];
        for choice in choices.into_iter().flatten() {
            self.constraints.push(choice);
            let possible = self.possible(last, rest);
            self.constraints.pop();
            if possible? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn at_or_before(from: usize, to: usize) -> Constraint {
    Constraint {
        from,
        to,
        lower: Some(0),
        upper: None,
    }
}
