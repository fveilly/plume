//! A sparse simple temporal network: bounded differences between points on one integer line.

use std::collections::{HashMap, hash_map::Entry};

/// A difference between endpoints in one already normalized integer time domain.
#[derive(Clone, Copy, Debug)]
pub(super) struct Constraint {
    pub from: usize,
    pub to: usize,
    pub lower: Option<i64>,
    pub upper: Option<i64>,
}

/// The constraint index identifies the original input and its caller-owned provenance.
#[derive(Clone, Copy, Debug)]
pub(super) struct WitnessEdge {
    pub constraint: usize,
    pub from: usize,
    pub to: usize,
    pub weight: i128,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Bounds {
    pub lower: Option<i128>,
    pub upper: Option<i128>,
}

#[derive(Debug)]
pub(super) enum Failure {
    InvalidEndpoint,
    InvalidInterval,
    OutsideComponent,
    WorkLimit,
    ArithmeticOverflow,
    Inconsistent(Vec<WitnessEdge>),
}

/// How many edges a check may still scan.
pub(super) struct Work {
    pub remaining: usize,
}

impl Work {
    pub fn new(limit: usize) -> Self {
        Self { remaining: limit }
    }

    fn scan(&mut self) -> Result<(), Failure> {
        self.remaining = self.remaining.checked_sub(1).ok_or(Failure::WorkLimit)?;
        Ok(())
    }
}

pub(super) struct Network<'a> {
    constraints: &'a [Constraint],
    incident: Vec<Vec<usize>>,
}

impl<'a> Network<'a> {
    pub fn new(nodes: usize, constraints: &'a [Constraint]) -> Result<Self, Failure> {
        let mut incident = vec![Vec::new(); nodes];
        for (index, constraint) in constraints.iter().enumerate() {
            let Constraint {
                from,
                to,
                lower,
                upper,
            } = *constraint;
            if from >= nodes || to >= nodes {
                return Err(Failure::InvalidEndpoint);
            }
            if lower.zip(upper).is_some_and(|(lo, hi)| lo > hi) {
                return Err(Failure::InvalidInterval);
            }
            if lower.is_none() && upper.is_none() {
                continue;
            }
            incident[from].push(index);
            if from != to {
                incident[to].push(index);
            }
        }
        Ok(Self {
            constraints,
            incident,
        })
    }

    /// Certify just the weakly connected component of the requested endpoint.
    pub fn certify(&self, anchor: usize, work: &mut Work) -> Result<Certified, Failure> {
        if anchor >= self.incident.len() {
            return Err(Failure::InvalidEndpoint);
        }
        let mut nodes = vec![anchor];
        let mut local = HashMap::from([(anchor, 0)]);
        let mut constraints = Vec::new();
        let mut position = 0;
        while let Some(&node) = nodes.get(position) {
            for &index in &self.incident[node] {
                work.scan()?;
                let constraint = &self.constraints[index];
                let neighbor = if node == constraint.from {
                    constraints.push(index);
                    constraint.to
                } else {
                    constraint.from
                };
                if let Entry::Vacant(slot) = local.entry(neighbor) {
                    slot.insert(nodes.len());
                    nodes.push(neighbor);
                }
            }
            position += 1;
        }

        let mut edges = Vec::new();
        for index in constraints {
            let constraint = self.constraints[index];
            let from = local[&constraint.from];
            let to = local[&constraint.to];
            if let Some(upper) = constraint.upper {
                edges.push(WitnessEdge {
                    constraint: index,
                    from,
                    to,
                    weight: i128::from(upper),
                });
            }
            if let Some(lower) = constraint.lower {
                edges.push(WitnessEdge {
                    constraint: index,
                    from: to,
                    to: from,
                    weight: -i128::from(lower),
                });
            }
        }

        // Discovery numbers connected points close together, so sorted edges carry a distance far
        // along a chain in a single pass, whatever order the constraints were listed in.
        edges.sort_unstable_by_key(|edge| (edge.from, edge.to, edge.constraint));

        let component = Certified {
            nodes,
            local,
            edges,
        };
        // Zero at all endpoints is equivalent to an implicit super-source.
        component.distances(vec![Some(0); component.nodes.len()], false, work)?;
        Ok(component)
    }
}

pub(super) struct Certified {
    nodes: Vec<usize>,
    local: HashMap<usize, usize>,
    edges: Vec<WitnessEdge>,
}

impl Certified {
    pub fn nodes(&self) -> &[usize] {
        &self.nodes
    }

    /// The bounds of every point of the component relative to one of them.
    pub fn spread(&self, from: usize, work: &mut Work) -> Result<Vec<(usize, Bounds)>, Failure> {
        let from = *self.local.get(&from).ok_or(Failure::OutsideComponent)?;
        let mut initial = vec![None; self.nodes.len()];
        initial[from] = Some(0);
        let upper = self.distances(initial.clone(), false, work)?;
        let lower = self.distances(initial, true, work)?;
        self.nodes
            .iter()
            .zip(upper.into_iter().zip(lower))
            .map(|(&node, (upper, lower))| {
                let lower = lower.map(negated).transpose()?;
                Ok((node, Bounds { lower, upper }))
            })
            .collect()
    }

    pub fn bounds(&self, from: usize, to: usize, work: &mut Work) -> Result<Bounds, Failure> {
        let from = *self.local.get(&from).ok_or(Failure::OutsideComponent)?;
        let to = *self.local.get(&to).ok_or(Failure::OutsideComponent)?;
        if from == to {
            return Ok(Bounds {
                lower: Some(0),
                upper: Some(0),
            });
        }
        let mut initial = vec![None; self.nodes.len()];
        initial[from] = Some(0);
        let upper = self.distances(initial, false, work)?[to];
        let mut initial = vec![None; self.nodes.len()];
        initial[to] = Some(0);
        let lower = self.distances(initial, false, work)?[from]
            .map(negated)
            .transpose()?;
        Ok(Bounds { lower, upper })
    }

    /// Shortest distances from the initial points, or to them when reversed.
    fn distances(
        &self,
        mut distances: Vec<Option<i128>>,
        reversed: bool,
        work: &mut Work,
    ) -> Result<Vec<Option<i128>>, Failure> {
        let mut predecessor = vec![None; self.nodes.len()];
        let mut ascending = true;
        // Consistent distances settle within one pass per point. Otherwise a cycle appears among
        // the predecessors, and every such cycle has a negative weight.
        loop {
            let mut changed = false;
            let mut relax = |index: usize| -> Result<(), Failure> {
                work.scan()?;
                let edge = &self.edges[index];
                let (from, to) = if reversed {
                    (edge.to, edge.from)
                } else {
                    (edge.from, edge.to)
                };
                let Some(distance) = distances[from] else {
                    return Ok(());
                };
                let candidate = distance
                    .checked_add(edge.weight)
                    .ok_or(Failure::ArithmeticOverflow)?;
                if distances[to].is_none_or(|current| candidate < current) {
                    distances[to] = Some(candidate);
                    predecessor[to] = Some(index);
                    changed = true;
                }
                Ok(())
            };
            // Alternating directions carries distances both ways along a chain.
            if ascending {
                (0..self.edges.len()).try_for_each(&mut relax)?;
            } else {
                (0..self.edges.len()).rev().try_for_each(&mut relax)?;
            }
            ascending = !ascending;
            if !changed {
                return Ok(distances);
            }
            if let Some(cycle) = self.cycle(&predecessor, reversed) {
                return Err(Failure::Inconsistent(cycle));
            }
        }
    }

    fn cycle(&self, predecessor: &[Option<usize>], reversed: bool) -> Option<Vec<WitnessEdge>> {
        let before = |node: usize| {
            predecessor[node].map(|index| {
                let edge = self.edges[index];
                (edge, if reversed { edge.to } else { edge.from })
            })
        };
        // The walk that first reached each point.
        let mut walk = vec![usize::MAX; self.nodes.len()];
        for origin in 0..self.nodes.len() {
            let mut node = origin;
            while walk[node] == usize::MAX {
                walk[node] = origin;
                let Some((_, previous)) = before(node) else {
                    break;
                };
                node = previous;
            }
            if walk[node] != origin || before(node).is_none() {
                continue;
            }
            let start = node;
            let mut cycle = Vec::new();
            while let Some((edge, previous)) = before(node) {
                cycle.push(WitnessEdge {
                    from: self.nodes[edge.from],
                    to: self.nodes[edge.to],
                    ..edge
                });
                node = previous;
                if node == start {
                    break;
                }
            }
            if !reversed {
                cycle.reverse();
            }
            return Some(cycle);
        }
        None
    }
}

fn negated(bound: i128) -> Result<i128, Failure> {
    bound.checked_neg().ok_or(Failure::ArithmeticOverflow)
}
