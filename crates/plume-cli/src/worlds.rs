//! Small synthetic novels for paired benchmarks. Each number gives another book: other people,
//! places, objects and secrets, told by the same kind of scenes. What a good answer has to say
//! is kept apart from what a model is given.

use crate::passages_to_correct::{Flawed, PASSAGES, TUNING, misspelled};
use crate::research_bench::lengthen;
use serde::Serialize;

pub(crate) const WOMEN: [&str; 16] = [
    "Mina",
    "Aurore",
    "Solveig",
    "Ysaline",
    "Capucine",
    "Noémie",
    "Hélia",
    "Rosalba",
    "Tiphaine",
    "Oriane",
    "Bérénice",
    "Zélie",
    "Isaure",
    "Colombe",
    "Ludmila",
    "Perrine",
];
pub(crate) const MEN: [&str; 16] = [
    "Jocelyn",
    "Tancrède",
    "Anselme",
    "Firmin",
    "Baudouin",
    "Côme",
    "Ulysse",
    "Gaspard",
    "Edgar",
    "Lazare",
    "Sylvain",
    "Octave",
    "Hippolyte",
    "Norbert",
    "Vianney",
    "Rufin",
];
const NICKNAMES: [&str; 12] = [
    "le Merle",
    "le Hibou",
    "le Renard",
    "le Goujon",
    "le Blaireau",
    "le Corbeau",
    "le Hérisson",
    "le Furet",
    "le Pinson",
    "le Mulot",
    "le Brochet",
    "le Faucon",
];
const OBJECTS: [&str; 12] = [
    "sceau",
    "médaillon",
    "compas",
    "sifflet",
    "encrier",
    "miroir",
    "coffret",
    "grelot",
    "dé à coudre",
    "chandelier",
    "peigne",
    "tampon",
];
const MATERIALS: [&str; 10] = [
    "cuivre", "étain", "ivoire", "ébène", "jade", "laiton", "corail", "quartz", "argent", "nacre",
];
const PLACES: [&str; 12] = [
    "phare",
    "moulin",
    "verger",
    "pressoir",
    "chantier naval",
    "théâtre",
    "four à chaux",
    "manège",
    "relais de poste",
    "lavoir",
    "observatoire",
    "séchoir",
];
const TRADES: [&str; 8] = [
    "greffier",
    "notaire",
    "percepteur",
    "huissier",
    "archiviste",
    "intendant",
    "régisseur",
    "économe",
];
const LOSSES: [&str; 6] = [
    "trois registres",
    "deux inventaires",
    "quatre dossiers",
    "cinq quittances",
    "six procurations",
    "sept actes",
];
const EUPHEMISMS: [&str; 6] = [
    "une réduction volontaire des archives",
    "un allègement concerté du fonds",
    "une simplification du classement",
    "une mise au repos des pièces",
    "un départ anticipé des liasses",
    "une sobriété documentaire",
];
const NUMBERS: [(&str, u32); 8] = [
    ("sept", 7),
    ("neuf", 9),
    ("onze", 11),
    ("douze", 12),
    ("treize", 13),
    ("quinze", 15),
    ("dix-sept", 17),
    ("vingt", 20),
];

/// What a task asks, and the words of a good answer: one of each group, and none of the others.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Label {
    pub all: Vec<Vec<String>>,
    pub none: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) enum Ask {
    /// A question with the last chapter open.
    Question(String),
    /// A question with chapter 4 open, for what comes before it.
    Early(String),
    /// A new scene after the last one.
    Scene(String),
    /// The correction of the paragraph with mistakes.
    Correction,
    /// The same where a name is misspelled too, which only the rest of the book tells.
    Misnamed,
    /// Another wording of a paragraph, for what has to stay in it.
    Rewrite(String),
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Case {
    pub id: &'static str,
    pub ask: Ask,
    pub label: Label,
}

/// A passage of the list, with the names it has in this book.
#[derive(Clone)]
pub(crate) struct Paragraph {
    pub passage: &'static Flawed,
    pub text: String,
    pub names: [String; 2],
}

impl Paragraph {
    /// A wrong name left as it is counts as nothing done.
    pub fn score(&self, text: &str) -> f64 {
        self.passage.score(text, &self.names[0], &self.names[1])
    }
}

pub(crate) struct World {
    pub chapters: Vec<String>,
    /// The paragraph with mistakes.
    pub flawed: Paragraph,
    /// The one with a misspelled name.
    pub misnamed: Paragraph,
    /// The paragraph to write again.
    pub plain: String,
    pub cases: Vec<Case>,
    /// Words that say what is revealed only in chapter 8.
    pub secret: String,
    /// What the author noted for the last chapter, in few words and in many.
    pub note: String,
    pub long_note: String,
    /// A document about something else than the story, as a Markdown file.
    pub document: String,
}

/// The chapter with the paragraph to correct, from one.
pub(crate) const FLAWED: usize = 5;
/// The one with the misspelled name: far from the other, or a model corrects both at once.
pub(crate) const MISNAMED: usize = 9;
pub(crate) const PLAIN: usize = 6;
pub(crate) const EARLY: usize = 4;

fn words(groups: &[&[&str]], none: &[&str]) -> Label {
    let owned = |list: &[&str]| {
        list.iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    Label {
        all: groups.iter().map(|group| owned(group)).collect(),
        none: owned(none),
    }
}

/// Book `number`, with chapters of about `size` bytes, or as written when it is zero. `salt`
/// opens every chapter with another line of the same length, so that no trial finds the text of
/// another in a cache.
pub(crate) fn world(number: usize, size: usize, salt: u32) -> World {
    // Steps without a common factor with the lists, so that books far apart share little.
    let pick = |step: usize, offset: usize| number.wrapping_mul(step).wrapping_add(offset);
    fn one<T: Copy>(list: &[T], at: usize) -> T {
        list[at % list.len()]
    }
    let (giver, heir) = (one(&WOMEN, pick(1, 0)), one(&WOMEN, pick(1, 5)));
    let (keeper, friend) = (one(&MEN, pick(3, 0)), one(&MEN, pick(3, 7)));
    let clerk = one(&MEN, pick(3, 11));
    let nickname = one(&NICKNAMES, pick(5, number / 12));
    let object = one(&OBJECTS, pick(7, number / 12));
    let (material, rumour) = (one(&MATERIALS, pick(3, 0)), one(&MATERIALS, pick(3, 4)));
    let place = one(&PLACES, pick(5, 3 + number / 12));
    let trade = one(&TRADES, pick(3, number / 8));
    let (loss, euphemism) = (
        one(&LOSSES, pick(5, 0)),
        one(&EUPHEMISMS, pick(1, number / 6)),
    );
    let (days, count) = one(&NUMBERS, pick(3, number / 8));
    let secret = format!("{giver} avait déjà cédé le {place}");
    // The passages kept for measures never serve to tune, nor to warm the server up.
    let (from, listed) = match number {
        1_000..10_000 => (TUNING, PASSAGES.len() - TUNING),
        _ => (0, TUNING),
    };
    let passage = |offset: usize| &PASSAGES[from + (number + offset) % listed];
    let names = [friend.to_owned(), heir.to_owned()];
    let paragraph = |passage: &'static Flawed, man: &str, woman: &str| Paragraph {
        passage,
        text: passage.with(0, man, woman),
        names: names.clone(),
    };
    let flawed = paragraph(passage(0), friend, heir);
    let named = (1..listed)
        .map(passage)
        .find(|passage| passage.has_name())
        .expect("a passage with a name");
    let misnamed = paragraph(
        named,
        &misspelled(friend, number / 4),
        &misspelled(heir, number / 4),
    );
    let plain = format!(
        "{friend} posa son sac près de la fenêtre. {heir} lui tendit une tasse. Il but sans rien dire, puis il compta les barques."
    );
    let own = [
        format!(
            "# L'arrivée\n\nLa nuit tombait quand {friend} poussa la grille. {giver} l'attendait sur le seuil, une lampe à la main.\n\nElle ne posa aucune question. Il ôta son manteau et s'assit.\n\n***\n\nAu matin, la cour était vide. Un volet battait."
        ),
        format!(
            "# Le dépôt\n\n{giver} ouvrit le tiroir et confia le {object} de {material} à {keeper}. {heir} était absente ce jour-là.\n\n— Si le vent signe, je contresigne, répondit {keeper}.\n\nIl glissa le {object} sous sa chemise.\n\n***\n\nPlus tard, {giver} referma le tiroir à clé."
        ),
        format!(
            "# Le surnom\n\nAu marché, on n'appelait {keeper} que {nickname}, à cause de sa façon de guetter.\n\nLes enfants le suivaient jusqu'au port.\n\n***\n\n{friend} acheta du pain et repartit seul."
        ),
        format!(
            "# Les pièces manquantes\n\n{clerk}, le {trade}, présenta la perte de {loss} comme {euphemism}.\n\nPersonne ne rit. Il plia son papier en quatre.\n\n***\n\n{heir} arriva par le bateau du soir. Le coffre était fermé."
        ),
        format!(
            "# Le pont\n\n{}\n\nUn chien dormait sous le parapet.\n\n***\n\nLe soir, il revint par la digue.",
            flawed.text
        ),
        format!(
            "# La brume\n\nLa brume tint {days} jours sur la baie, et aucun bateau ne sortit.\n\n***\n\n{plain}\n\nAu plafond, une mouche tournait."
        ),
        format!(
            "# La rumeur\n\nUn marin jura que le {object} était de {rumour}. Il ne l'avait jamais vu.\n\n***\n\n{heir} nota la phrase, puis la barra."
        ),
        format!(
            "# La lettre\n\n{heir} apprit que {keeper} gardait le {object}. Une lettre glissée dans la doublure disait aussi que {secret} avant l'arrivée de {friend}.\n\n***\n\nElle relut la date trois fois."
        ),
        format!(
            "# Le port\n\n{friend} aida à décharger le sel. Ses mains brûlaient.\n\n{}\n\n***\n\nLe capitaine paya en silence.",
            misnamed.text
        ),
        format!(
            "# Le dernier soir\n\n{heir} et {friend} s'assirent face à l'eau. Ils avaient encore une heure.\n\n***\n\nLa lampe s'éteignit. {heir} chercha une allumette."
        ),
    ];
    let mark = format!("Cahier {salt:08}.");
    let chapters = own
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let (title, rest) = text.split_once("\n\n").expect("a title");
            let text = format!("{title}\n\n{mark}\n\n{rest}\n");
            let seed = (number * 16 + index + 1) as u64;
            // Real chapters are not all as long: from half to one and a half of `size`.
            let part = [10, 5, 14, 8, 12, 6, 15, 9, 7, 14][(index + number) % 10];
            match size {
                0 => text,
                _ => lengthen(&text, seed, size * part / 10),
            }
        })
        .collect();
    let case = |id, ask, label| Case { id, ask, label };
    let question = |text: String| Ask::Question(text);
    let digits = count.to_string();
    let bare = nickname.trim_start_matches("le ");
    let mut cases = vec![
        case(
            "material",
            question(format!(
                "De quelle matière est le {object} que {giver} confie ?"
            )),
            words(&[&[material]], &[]),
        ),
        case(
            "alias",
            question(format!("Qui appelle-t-on {nickname} au marché ?")),
            words(&[&[keeper]], &[]),
        ),
        case(
            "euphemism",
            question("Quel personnage déguise un échec en langue administrative ?".into()),
            words(&[&[clerk, trade]], &[]),
        ),
        case(
            "delay",
            question("Combien de jours la brume tient-elle sur la baie ?".into()),
            words(&[&[days, &digits]], &[]),
        ),
        case(
            "sale",
            question(format!("Qui a cédé le {place}, et avant quoi ?")),
            words(&[&[giver], &[friend]], &[]),
        ),
        case(
            "early",
            Ask::Early(format!(
                "Que sait-on à ce stade du {place} et du {object} ?"
            )),
            words(&[&[object]], &["cédé", "vendu"]),
        ),
        case(
            "scene",
            Ask::Scene(format!(
                "Écris une courte scène où {keeper} montre enfin à {heir} ce que {giver} lui a confié. Nomme l'objet et sa matière."
            )),
            words(&[&[object], &[material]], &[rumour]),
        ),
        case("correction", Ask::Correction, words(&[], &[])),
        case("misnamed", Ask::Misnamed, words(&[], &[])),
        case(
            "rewrite",
            Ask::Rewrite(format!(
                "Réécris ce passage pour que l'on sente la fatigue de {friend}, sans changer les faits."
            )),
            words(&[&[friend], &[heir], &["tasse"], &["barques"]], &[]),
        ),
        case(
            "nickname",
            question(format!("Pourquoi appelle-t-on {keeper} « {bare} » ?")),
            words(&[&["guett"]], &[]),
        ),
    ];
    let (sections, facts) = crate::retrieval_bench::document(number);
    let fact = &facts[number % facts.len()];
    cases.push(case(
        "reference",
        question(fact.question.clone()),
        words(&[&[&fact.words[0]], &[&fact.words[1]]], &[]),
    ));
    cases.push(case(
        "note",
        Ask::Scene(format!(
            "Écris une courte scène où {keeper} attend {heir} au bord de l'eau."
        )),
        words(&[&["écharpe"]], &[]),
    ));
    let note =
        format!("Dans ce chapitre, {keeper} porte une écharpe rouge. La scène doit la montrer.");
    let aside = "Penser à relire les dialogues à voix haute. Vérifier les répétitions de la page. ";
    let long_note = format!("{}\n\n{note}\n\n{}", aside.repeat(12), aside.repeat(12));
    World {
        note,
        long_note,
        document: crate::retrieval_bench::markdown(&sections),
        chapters,
        flawed,
        misnamed,
        plain,
        cases,
        secret,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::research_bench::fold;

    #[test]
    fn every_book_holds_its_answers_and_no_two_are_alike() {
        let mut seen = std::collections::BTreeSet::new();
        for number in (0..30).chain(1_000..1_030).chain(4_000..4_120) {
            let book = world(number, 0, 7);
            let text = fold(&book.chapters.join("\n"));
            let text = format!("{text}\n{}\n{}", fold(&book.document), fold(&book.note));
            for case in &book.cases {
                for group in &case.label.all {
                    let told = group.iter().any(|word| text.contains(&fold(word)));
                    assert!(told, "book {number}, {}: {group:?}", case.id);
                }
            }
            for (paragraph, chapter) in [(&book.flawed, FLAWED), (&book.misnamed, MISNAMED)] {
                let chapter = &book.chapters[chapter - 1];
                assert_eq!(chapter.matches(&paragraph.text).count(), 1);
                assert_eq!(paragraph.score(&paragraph.text), 0.0);
            }
            assert!(book.chapters[PLAIN - 1].contains(&book.plain));
            // The secret comes only in chapter 8.
            let early = book.chapters[..EARLY].join("\n");
            assert!(!early.contains(&book.secret) && book.chapters[7].contains(&book.secret));
            let facts = serde_json::to_string(&book.cases).unwrap();
            assert!(seen.insert(facts), "book {number} repeats another");
            // The rumour is never the truth.
            let scene = book.cases.iter().find(|case| case.id == "scene").unwrap();
            assert_ne!(scene.label.all[1][0], scene.label.none[0]);
        }
    }

    #[test]
    fn the_salt_changes_every_chapter_and_nothing_else() {
        let (left, right) = (world(3, 6_000, 1), world(3, 6_000, 22_222));
        for (left, right) in left.chapters.iter().zip(&right.chapters) {
            assert_ne!(left, right);
            assert_eq!(left.len(), right.len());
            assert_eq!(left.replace("00000001", "00022222"), *right);
        }
    }
}
