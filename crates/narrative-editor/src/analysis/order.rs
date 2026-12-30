//! Where each scene stands in the story, and which recorded events a new one
//! comes after or before.
//!
//! A scene follows the one told before it unless its text or the author says
//! otherwise. That reading is a suggestion the author sees next to the scene,
//! and it only becomes an order link when an event is accepted.
//!
//! An event the scene only looks back on comes before the scene, not after the one told
//! before it. A date in the text can say between which earlier events it belongs.
//!
//! Each book of a saga starts on its own. Nothing in the text says that a book goes on from
//! the last page of the one before: it can be a prequel. Only two full dates compare events of
//! different books.

use narrative_project::analysis::{FoundDate, SceneAnalysis, ScenePlace, SceneRelation};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Side {
    After,
    Before,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Placement {
    /// None for the first scene read, which stands next to nothing.
    pub relation: Option<ScenePlace>,
    /// Neither the text nor the author says so. It is the order of telling.
    pub assumed: bool,
    /// The scene an earlier step back in time interrupted, by position.
    pub resumes: Option<usize>,
    reference: Option<(Side, usize)>,
}

/// Places every scene that has been read. The others say nothing yet. `books` gives the book of
/// each scene.
pub(super) fn places(
    scenes: &[(Uuid, Option<&SceneAnalysis>)],
    books: &[usize],
    chosen: &BTreeMap<Uuid, ScenePlace>,
) -> Vec<Option<Placement>> {
    let mut places: Vec<Option<Placement>> = Vec::with_capacity(scenes.len());
    for (index, (id, analysis)) in scenes.iter().enumerate() {
        let Some(analysis) = analysis else {
            places.push(None);
            continue;
        };
        let start = books.partition_point(|book| *book < books[index]);
        let read = places.iter().rposition(Option::is_some);
        let Some(previous) = read.filter(|scene| *scene >= start) else {
            places.push(Some(Placement {
                relation: None,
                assumed: false,
                resumes: None,
                reference: None,
            }));
            continue;
        };
        let before = places[previous].expect("the scene was read");
        let resumes = places[start..]
            .iter()
            .rev()
            .flatten()
            .find(|place| place.relation == Some(ScenePlace::Before))
            .and_then(|place| place.reference)
            .map(|(_, scene)| scene);
        let (relation, assumed) = match (chosen.get(id), &analysis.time) {
            (Some(ScenePlace::Resume), _) if resumes.is_none() => (ScenePlace::Unknown, false),
            (Some(place), _) => (*place, false),
            // The text speaks of the scene just before, which has not been read.
            (None, Some(_)) if previous + 1 != index => (ScenePlace::Unknown, false),
            (None, Some(time)) => (
                match time.relation {
                    SceneRelation::Later => ScenePlace::After,
                    SceneRelation::Earlier => ScenePlace::Before,
                    SceneRelation::Same => ScenePlace::Same,
                },
                false,
            ),
            // After a memory, the story may go on from it or return to the present.
            (None, None) if before.relation == Some(ScenePlace::Before) => {
                (ScenePlace::Unknown, false)
            }
            (None, None) => (ScenePlace::After, true),
        };
        let reference = match relation {
            ScenePlace::After => Some((Side::After, previous)),
            ScenePlace::Before => Some((Side::Before, previous)),
            ScenePlace::Same => before.reference,
            ScenePlace::Resume => resumes.map(|scene| (Side::After, scene)),
            ScenePlace::Unknown => None,
        };
        places.push(Some(Placement {
            relation: Some(relation),
            assumed,
            resumes,
            reference,
        }));
    }
    places
}

/// What the order needs to know of an event.
#[derive(Clone, Debug, Default)]
pub(super) struct Told {
    /// Positions in the scene of the events that come before it.
    pub after: Vec<usize>,
    /// The scene only looks back on it.
    pub recalled: bool,
    /// Its date, unless it is a plan.
    pub date: Option<FoundDate>,
}

/// Days from one date back to an earlier one. A missing year is the nearest one that puts the
/// earlier date first. None when the dates cannot be compared or the second is later.
fn days_back(from: FoundDate, to: FoundDate) -> Option<i64> {
    // Two dates less than this far apart are not taken for the wrong year.
    const LONGEST_GUESS: i64 = 300;
    let day = |date: FoundDate| {
        const BEFORE: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        Some(BEFORE.get(usize::from(date.month).checked_sub(1)?)? + i64::from(date.day))
    };
    let days = day(from)? - day(to)?;
    match (from.year, to.year) {
        (Some(from), Some(to)) => {
            Some(days + (i64::from(from) - i64::from(to)) * 365).filter(|days| *days >= 0)
        }
        _ => Some(days.rem_euclid(365)).filter(|days| *days <= LONGEST_GUESS),
    }
}

/// An event that a scene looks back on, and the dated events told earlier that surround it.
struct Dated {
    event: (usize, usize),
    after: Option<(usize, usize)>,
    before: (usize, usize),
}

fn dated(places: &[Option<Placement>], books: &[usize], events: &[Vec<Told>]) -> Vec<Dated> {
    // The dates of what happens as the book tells it, without scenes that step aside.
    let mut present: Vec<((usize, usize), FoundDate)> = Vec::new();
    let mut found = Vec::new();
    for (scene, told) in events.iter().enumerate() {
        let follows = places[scene].is_some_and(|place| {
            matches!(
                place.relation,
                None | Some(ScenePlace::After | ScenePlace::Same | ScenePlace::Resume)
            )
        });
        if !follows {
            continue;
        }
        present.extend(told.iter().enumerate().filter_map(|(event, item)| {
            Some(((scene, event), item.date.filter(|_| !item.recalled)?))
        }));
        let here = |(other, _): &(usize, usize)| books[*other] == books[scene];
        let Some((_, today)) = present.last().copied().filter(|(place, _)| here(place)) else {
            continue;
        };
        for (event, item) in told.iter().enumerate().filter(|(_, item)| item.recalled) {
            let Some(back) = item.date.and_then(|date| days_back(today, date)) else {
                continue;
            };
            let (mut before, mut after, mut last) = (None, None, 0);
            let full = today.year.is_some() && item.date.is_some_and(|date| date.year.is_some());
            for (place, date) in present.iter().rev() {
                if !here(place) && !(full && date.year.is_some()) {
                    continue;
                }
                // A date that breaks the sequence says nothing.
                let Some(days) = days_back(today, *date).filter(|days| *days >= last) else {
                    continue;
                };
                last = days;
                if days < back {
                    before = Some(*place);
                } else if days > back {
                    after = Some(*place);
                    break;
                }
            }
            if let Some(before) = before {
                found.push(Dated {
                    event: (scene, event),
                    after,
                    before,
                });
            }
        }
    }
    found
}

/// The order of the whole book as read so far, with every scene as a start and an end.
pub(super) struct Order {
    later: Vec<Vec<usize>>,
    earlier: Vec<Vec<usize>>,
    /// The node of the first event of each scene.
    offsets: Vec<usize>,
}

impl Order {
    pub fn new(places: &[Option<Placement>], books: &[usize], events: &[Vec<Told>]) -> Self {
        let mut offsets = Vec::with_capacity(events.len());
        let mut nodes = places.len() * 2;
        for scene in events {
            offsets.push(nodes);
            nodes += scene.len();
        }
        let mut order = Self {
            later: vec![Vec::new(); nodes],
            earlier: vec![Vec::new(); nodes],
            offsets,
        };
        let dated = dated(places, books, events);
        let placed: HashSet<_> = dated.iter().map(|item| item.event).collect();
        for item in &dated {
            let event = order.node(item.event);
            if let Some(after) = item.after {
                let after = order.node(after);
                order.link(after, event);
            }
            let before = order.node(item.before);
            order.link(event, before);
        }
        for (scene, place) in places.iter().enumerate() {
            match place.and_then(|place| place.reference) {
                Some((Side::After, other)) => order.link(other * 2 + 1, scene * 2),
                Some((Side::Before, other)) => order.link(scene * 2 + 1, other * 2),
                None => {}
            }
            let offset = order.offsets[scene];
            let events = &events[scene];
            let (start, end) = (scene * 2, scene * 2 + 1);
            if events.iter().all(|event| event.recalled) {
                order.link(start, end);
            }
            let mut named = HashSet::new();
            for (event, told) in events.iter().enumerate() {
                let earlier = earlier(events, event);
                for other in &earlier {
                    order.link(offset + other, offset + event);
                }
                if told.recalled {
                    if !placed.contains(&(scene, event)) {
                        order.link(offset + event, start);
                    }
                    continue;
                }
                if earlier.is_empty() {
                    order.link(start, offset + event);
                }
                named.extend(earlier);
            }
            for (event, told) in events.iter().enumerate() {
                if !told.recalled && !named.contains(&event) {
                    order.link(offset + event, end);
                }
            }
        }
        order
    }

    fn node(&self, (scene, event): (usize, usize)) -> usize {
        self.offsets[scene] + event
    }

    fn link(&mut self, earlier: usize, later: usize) {
        self.later[earlier].push(later);
        self.earlier[later].push(earlier);
    }

    /// The nearest events on each side that `recorded` knows, seen through the ones it does
    /// not. The earlier ones come first.
    pub fn neighbours<T: Copy + Ord>(
        &self,
        scene: usize,
        event: usize,
        recorded: impl Fn(usize, usize) -> Option<T>,
    ) -> (BTreeSet<T>, BTreeSet<T>) {
        let place = |node: usize| {
            let scene = self
                .offsets
                .partition_point(|offset| *offset <= node)
                .checked_sub(1)?;
            // Scenes without events share the offset of the next one, which is the last here.
            recorded(scene, node - self.offsets[scene])
        };
        let search = |links: &[Vec<usize>]| {
            let mut found = BTreeSet::new();
            let mut seen = HashSet::new();
            let mut open = links[self.offsets[scene] + event].clone();
            while let Some(node) = open.pop() {
                if !seen.insert(node) {
                    continue;
                }
                match place(node) {
                    Some(id) => {
                        found.insert(id);
                    }
                    None => open.extend(&links[node]),
                }
            }
            found
        };
        (search(&self.earlier), search(&self.later))
    }
}

/// The events of the scene that come before one of the same kind, seen through the others:
/// what a scene looks back on never stands between two events of its present.
fn earlier(events: &[Told], event: usize) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let mut seen = HashSet::new();
    let mut open = events[event].after.clone();
    while let Some(other) = open.pop() {
        if other >= events.len() || other == event || !seen.insert(other) {
            continue;
        }
        if events[other].recalled == events[event].recalled {
            found.insert(other);
        } else {
            open.extend(&events[other].after);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use narrative_core::{ByteRange, ContentHash};
    use narrative_project::analysis::SceneTime;

    const ONE_BOOK: [usize; 5] = [0; 5];

    fn scene(relation: Option<SceneRelation>) -> SceneAnalysis {
        SceneAnalysis {
            schema_version: Default::default(),
            scene_sha256: ContentHash::of(b""),
            prompt_version: 1,
            model: String::new(),
            simulated: false,
            run_id: Uuid::nil(),
            time: relation.map(|relation| SceneTime {
                relation,
                delay: None,
                evidence: ByteRange { start: 0, end: 1 },
            }),
            names: Vec::new(),
            events: Vec::new(),
            traits: Vec::new(),
            dropped: 0,
        }
    }

    fn told(after: &[usize]) -> Told {
        Told {
            after: after.to_vec(),
            ..Told::default()
        }
    }

    fn on(month: u8, day: u8, told: Told) -> Told {
        Told {
            date: Some(FoundDate {
                year: None,
                month,
                day,
            }),
            ..told
        }
    }

    fn recalled(told: Told) -> Told {
        Told {
            recalled: true,
            ..told
        }
    }

    #[test]
    fn what_a_scene_looks_back_on_comes_before_it() {
        let read = [scene(None), scene(None)];
        let scenes: Vec<_> = read
            .iter()
            .map(|scene| (Uuid::new_v4(), Some(scene)))
            .collect();
        let places = places(&scenes, &ONE_BOOK, &BTreeMap::new());
        // The second scene opens, looks back on two events, then goes on.
        let order = Order::new(
            &places,
            &ONE_BOOK,
            &[
                vec![told(&[])],
                vec![
                    told(&[]),
                    recalled(told(&[0])),
                    recalled(told(&[1])),
                    told(&[2]),
                ],
            ],
        );
        let set = |ids: &[(usize, usize)]| ids.iter().copied().collect::<BTreeSet<_>>();
        let around = |event| order.neighbours(1, event, |scene, event| Some((scene, event)));
        assert_eq!(around(1), (set(&[]), set(&[(1, 0), (1, 2)])));
        assert_eq!(around(2), (set(&[(1, 1)]), set(&[(1, 0)])));
        // The present goes on from where it stopped.
        assert_eq!(around(3), (set(&[(1, 0)]), set(&[])));
    }

    #[test]
    fn a_date_places_a_memory_between_earlier_events() {
        let read = [scene(None), scene(None), scene(None)];
        let scenes: Vec<_> = read
            .iter()
            .map(|scene| (Uuid::new_v4(), Some(scene)))
            .collect();
        let places = places(&scenes, &ONE_BOOK, &BTreeMap::new());
        let around = |first: Told, second: Told, memory: Told| {
            Order::new(
                &places,
                &ONE_BOOK,
                &[
                    vec![first],
                    vec![told(&[]), second],
                    vec![memory, told(&[])],
                ],
            )
            .neighbours(2, 0, |scene, event| Some((scene, event)))
        };
        let set = |ids: &[(usize, usize)]| ids.iter().copied().collect::<BTreeSet<_>>();
        let memory = |month, day| recalled(on(month, day, told(&[])));
        let (first, second) = (on(12, 11, told(&[])), on(12, 21, told(&[0])));
        assert_eq!(
            around(first.clone(), second.clone(), memory(12, 17)),
            (set(&[(0, 0)]), set(&[(1, 1)]))
        );
        // Before everything dated, and across a new year.
        assert_eq!(
            around(first.clone(), second.clone(), memory(11, 2)),
            (set(&[]), set(&[(0, 0)]))
        );
        assert_eq!(
            around(on(12, 28, told(&[])), on(1, 5, told(&[0])), memory(12, 30)),
            (set(&[(0, 0)]), set(&[(1, 1)]))
        );
        // The day of the last event, or a later one, only says that it comes before the scene.
        for (month, day) in [(12, 21), (12, 24)] {
            assert_eq!(
                around(first.clone(), second.clone(), memory(month, day)),
                (set(&[]), set(&[(2, 1)]))
            );
        }
    }

    fn relations(places: &[Option<Placement>]) -> Vec<Option<ScenePlace>> {
        places
            .iter()
            .map(|place| place.and_then(|place| place.relation))
            .collect()
    }

    #[test]
    fn a_memory_is_placed_before_and_what_follows_it_is_left_to_the_author() {
        let read = [
            scene(None),
            scene(None),
            scene(Some(SceneRelation::Earlier)),
            scene(None),
            scene(None),
        ];
        let ids: Vec<_> = read.iter().map(|_| Uuid::new_v4()).collect();
        let scenes: Vec<_> = ids.iter().copied().zip(read.iter().map(Some)).collect();
        let mut chosen = BTreeMap::new();
        let found = places(&scenes, &ONE_BOOK, &chosen);
        use ScenePlace::{After, Before, Resume, Unknown};
        assert_eq!(
            relations(&found),
            [None, Some(After), Some(Before), Some(Unknown), Some(After)]
        );
        assert!(found[1].unwrap().assumed && !found[2].unwrap().assumed);
        assert_eq!(found[3].unwrap().resumes, Some(1));

        // One event in each scene, all recorded but the one asked about.
        let events = vec![vec![Told::default()]; 5];
        let around = |chosen: &BTreeMap<_, _>, scene| {
            Order::new(&places(&scenes, &ONE_BOOK, chosen), &ONE_BOOK, &events).neighbours(
                scene,
                0,
                |other, _| (other != scene).then_some(other),
            )
        };
        let set = |ids: &[usize]| ids.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(around(&chosen, 1), (set(&[0, 2]), set(&[])));
        assert_eq!(around(&chosen, 3), (set(&[]), set(&[4])));
        chosen.insert(ids[3], Resume);
        assert_eq!(around(&chosen, 3), (set(&[1]), set(&[4])));
    }

    #[test]
    fn links_reach_through_what_is_not_recorded() {
        let read = [scene(None), scene(None), scene(None)];
        let scenes: Vec<_> = read
            .iter()
            .map(|scene| (Uuid::new_v4(), Some(scene)))
            .collect();
        let places = places(&scenes, &ONE_BOOK, &BTreeMap::new());
        // The first scene tells its second event first. The middle one has no event.
        let order = Order::new(
            &places,
            &ONE_BOOK,
            &[
                vec![told(&[1]), told(&[])],
                vec![],
                vec![told(&[]), told(&[0])],
            ],
        );
        let set = |ids: &[(usize, usize)]| ids.iter().copied().collect::<BTreeSet<_>>();
        let all = |scene, event| Some((scene, event));
        assert_eq!(
            order.neighbours(2, 0, all),
            (set(&[(0, 0)]), set(&[(2, 1)]))
        );
        assert_eq!(order.neighbours(2, 1, all), (set(&[(2, 0)]), set(&[])));
        let without = |scene, event| ((scene, event) != (0, 0)).then_some((scene, event));
        assert_eq!(order.neighbours(2, 0, without).0, set(&[(0, 1)]));
    }

    #[test]
    fn an_unread_scene_breaks_what_the_text_says_of_the_one_before() {
        let (first, last) = (scene(None), scene(Some(SceneRelation::Earlier)));
        let scenes = [
            (Uuid::new_v4(), Some(&first)),
            (Uuid::new_v4(), None),
            (Uuid::new_v4(), Some(&last)),
        ];
        assert_eq!(
            relations(&places(&scenes, &ONE_BOOK, &BTreeMap::new())),
            [None, None, Some(ScenePlace::Unknown)]
        );
    }

    #[test]
    fn a_book_of_a_saga_does_not_go_on_from_the_one_before() {
        let read = [
            scene(None),
            scene(Some(SceneRelation::Earlier)),
            scene(Some(SceneRelation::Later)),
            scene(None),
        ];
        let scenes: Vec<_> = read
            .iter()
            .map(|scene| (Uuid::new_v4(), Some(scene)))
            .collect();
        let books = [0, 0, 1, 1];
        let found = places(&scenes, &books, &BTreeMap::new());
        assert_eq!(
            relations(&found),
            [
                None,
                Some(ScenePlace::Before),
                None,
                Some(ScenePlace::After)
            ]
        );
        // The memory of the first book is not one the second could return from.
        assert_eq!(found[3].unwrap().resumes, None);
        let year = |year, told: Told| Told {
            date: Some(FoundDate {
                year,
                month: 5,
                day: 1,
            }),
            ..told
        };
        let around = |first, memory| {
            let events = [
                vec![year(first, told(&[]))],
                vec![],
                vec![year(Some(1880), told(&[]))],
                vec![year(memory, recalled(told(&[])))],
            ];
            Order::new(&found, &books, &events).neighbours(3, 0, |scene, _| Some(scene))
        };
        let set = |ids: &[usize]| ids.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(around(Some(1870), Some(1875)), (set(&[0]), set(&[2])));
        // The first book can also be the later story.
        assert_eq!(around(Some(1890), Some(1875)), (set(&[]), set(&[2])));
        // A date without its year says nothing about another book.
        assert_eq!(around(None, Some(1875)), (set(&[]), set(&[2])));
    }
}
