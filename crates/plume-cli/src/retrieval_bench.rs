//! What Plume finds by itself, without any model: the passages of the author's documents by how
//! they are cut, and the passages of a book by how the question is worded. Everything is made up
//! here, and two runs give the same counts.

use clap::Args;
use narrative_context::{
    options::Treatment,
    passages::{Cut, passages, rank},
    supply::{Offer, Relevance, supply},
};
use narrative_editor::research::call_research_tool;
use narrative_project::{Project, folded_words, library::Section};
use narrative_providers::ToolCall;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap, convert::Infallible, error::Error, fs, path::PathBuf, time::Instant,
};

#[derive(Args)]
pub(super) struct RetrievalArgs {
    /// Synthetic documents to look in.
    #[arg(long, default_value_t = 60)]
    documents: usize,
    /// The file to write the counts to.
    #[arg(long)]
    out: PathBuf,
}

/// The room that every way of supplying a document gets.
const BUDGET: usize = 6_000;
const MOST: usize = 5;

/// A sentence of the book, and a question that only it answers.
struct Asked {
    kind: &'static str,
    said: &'static str,
    query: &'static str,
}

const fn asked(kind: &'static str, said: &'static str, query: &'static str) -> Asked {
    Asked { kind, said, query }
}

/// Written by hand. A paraphrase or a theme shares no telling word with its sentence, as an author
/// who does not remember their own words would ask.
const ASKED: [Asked; 48] = [
    asked(
        "name",
        "Baudouin Kerval signa le registre sans lire.",
        "Baudouin Kerval",
    ),
    asked(
        "name",
        "On prévint Solveig Hartmann au petit matin.",
        "Solveig Hartmann",
    ),
    asked(
        "name",
        "La goélette Marie-Sépia ne rentra pas.",
        "Marie-Sépia",
    ),
    asked(
        "name",
        "Le docteur Vaucresson exigea le silence.",
        "Vaucresson",
    ),
    asked(
        "name",
        "Une lettre de Tiphaine Morvan traînait là.",
        "Tiphaine Morvan",
    ),
    asked(
        "name",
        "Ils burent chez Ozanne jusqu'à la fermeture.",
        "Ozanne",
    ),
    asked(
        "name",
        "Le notaire Quillebeuf compta deux fois.",
        "Quillebeuf",
    ),
    asked("name", "Gaspard Lindqvist tenait la barre.", "Lindqvist"),
    asked("date", "L'incendie prit le 14 mars 1871.", "14 mars 1871"),
    asked("date", "Le pont ouvrit en octobre 1902.", "octobre 1902"),
    asked("date", "La pendule s'arrêta à 3 h 47.", "3 h 47"),
    asked("date", "Il partit la nuit de la Saint-Jean.", "Saint-Jean"),
    asked("date", "Le bail finissait le 30 septembre.", "30 septembre"),
    asked("date", "On comptait 1 248 marches.", "1 248 marches"),
    asked("date", "Elle était née un vendredi 13.", "vendredi 13"),
    asked("date", "Le train de 6 h 12 passa sans ralentir.", "6 h 12"),
    asked("accent", "Un cèdre bleu gênait la vue.", "cedre"),
    asked("accent", "La clé rouillée tourna.", "cle rouillee"),
    asked("accent", "Le maïs séchait au grenier.", "mais sechait"),
    asked(
        "accent",
        "Il préférait l'hôtel du Bélier.",
        "hotel du belier",
    ),
    asked("accent", "Une odeur de goémon montait.", "goemon"),
    asked("accent", "Le garçonnet ramassa l'œuf.", "garconnet"),
    asked(
        "accent",
        "Le théâtre brûla l'année suivante.",
        "theatre brula",
    ),
    asked("accent", "Le forçat gardait un canif.", "forcat"),
    asked(
        "nickname",
        "Le Merle força la serrure du chai.",
        "Qu'a fait Octave Rennard au chai ?",
    ),
    asked(
        "nickname",
        "La Grande Ourse rendit l'argent.",
        "Bérénice a-t-elle remboursé sa dette ?",
    ),
    asked(
        "nickname",
        "Le Furet dormait dans la soute.",
        "Où dormait Firmin ?",
    ),
    asked(
        "nickname",
        "La Veuve coupa le cordage.",
        "Qu'a fait Zélie à bord ?",
    ),
    asked(
        "nickname",
        "Le Dogue ne quittait plus la grille.",
        "Qui surveille Anselme ?",
    ),
    asked(
        "nickname",
        "Sa Majesté refusa le potage.",
        "Que refuse Ulysse à table ?",
    ),
    asked(
        "nickname",
        "Le Pinson chantait faux.",
        "Comment chante Côme ?",
    ),
    asked(
        "nickname",
        "La Belette vendit les bijoux.",
        "Isaure a-t-elle vendu quelque chose ?",
    ),
    asked(
        "paraphrase",
        "Il vida la caisse de la coopérative et prit le premier bac.",
        "vol des économies communes puis fuite",
    ),
    asked(
        "paraphrase",
        "Elle ne toucha pas à son assiette de la semaine.",
        "perte d'appétit",
    ),
    asked(
        "paraphrase",
        "Son poing partit avant les mots.",
        "il frappe quelqu'un sous la colère",
    ),
    asked(
        "paraphrase",
        "Le toubib hocha la tête et rangea ses instruments.",
        "médecin sans espoir de guérison",
    ),
    asked(
        "paraphrase",
        "On trouva la barque retournée et un seul sabot.",
        "noyade supposée",
    ),
    asked(
        "paraphrase",
        "Les volets du manoir restèrent clos trois hivers.",
        "maison abandonnée longtemps",
    ),
    asked(
        "paraphrase",
        "Elle glissa l'anneau dans la boîte aux lettres.",
        "rupture des fiançailles",
    ),
    asked(
        "paraphrase",
        "Le gamin apprit à compter sur les cageots du marché.",
        "enfance pauvre et école manquée",
    ),
    asked(
        "theme",
        "Chaque soir il posait deux couverts, et n'en salissait qu'un.",
        "solitude après un deuil",
    ),
    asked(
        "theme",
        "Le père corrigea la dictée et ne vit pas les bleus.",
        "aveuglement d'un parent",
    ),
    asked(
        "theme",
        "Ils se serrèrent la main en croisant les doigts dans le dos.",
        "trahison entre alliés",
    ),
    asked(
        "theme",
        "Elle repeignit la porte de la couleur que sa mère détestait.",
        "émancipation d'une fille",
    ),
    asked(
        "theme",
        "Le contremaître baissa les yeux quand sonna la sirène.",
        "honte et culpabilité au travail",
    ),
    asked(
        "theme",
        "Le vieux traça la même ligne sur la carte, une fois encore.",
        "obsession d'un voyage",
    ),
    asked(
        "theme",
        "Personne ne prononça le nom du cadet au réveillon.",
        "secret de famille",
    ),
    asked(
        "theme",
        "Il brûla ses carnets avant l'aube.",
        "renoncement à écrire",
    ),
];

const FILLER: [&str; 6] = [
    "Le vent tournait autour des cabanes et la pluie battait les tuiles.",
    "On entendait au loin le roulement des charrettes sur le pavé.",
    "La lumière baissait déjà et personne ne songeait à rentrer.",
    "Une corde grinçait quelque part, puis plus rien.",
    "Les conversations reprirent, plus basses, près du feu.",
    "Il y avait du sel sur les vitres et de la boue dans l'entrée.",
];

#[derive(Default, Serialize)]
struct Found {
    asked: usize,
    /// The sentence is in the results of one search.
    by_search: usize,
    /// Its chapter is among the three that a request would get first.
    chapter_supplied: usize,
}

#[derive(Default, Serialize)]
struct CutReport {
    asked: usize,
    /// The sentence that answers is in what the request carries.
    supplied: usize,
    /// Bytes carried, over all questions.
    bytes: usize,
    passages: usize,
    milliseconds: f64,
}

pub(super) fn run(args: &RetrievalArgs) -> Result<(), Box<dyn Error>> {
    if args.out.exists() {
        return Err(format!("{} already exists", args.out.display()).into());
    }
    let report = json!({
        "evidence": "offline: no model, no answer is judged",
        "documents": documents(args.documents.max(1)),
        "book": book()?,
    });
    fs::write(&args.out, serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// A question on a document, and what answers it.
pub(crate) struct Fact {
    pub question: String,
    pub sentence: String,
    pub words: [String; 2],
}

/// The document as a file, for a whole project.
pub(crate) fn markdown(sections: &[Section]) -> String {
    let parts = sections.iter().map(|section| {
        let title = section.headings.last().map(String::as_str);
        format!("# {}\n\n{}\n", title.unwrap_or_default(), section.text)
    });
    parts.collect::<Vec<_>>().join("\n")
}

/// A document of twelve parts, with a fact in each.
pub(crate) fn document(number: usize) -> (Vec<Section>, Vec<Fact>) {
    const THINGS: [&str; 12] = [
        "lampe",
        "corne",
        "échelle",
        "citerne",
        "girouette",
        "lentille",
        "chaîne",
        "bouée",
        "cloche",
        "poulie",
        "balise",
        "chaloupe",
    ];
    const MATTERS: [&str; 7] = [
        "cuivre", "fonte", "chêne", "zinc", "verre", "chanvre", "granit",
    ];
    const TRADES: [&str; 5] = ["gardien", "forgeron", "maçon", "tonnelier", "charpentier"];
    let mut asked = Vec::new();
    let sections = THINGS
        .iter()
        .enumerate()
        .map(|(index, thing)| {
            let matter = MATTERS[(number * 3 + index * 5) % 7];
            let trade = TRADES[(number + index * 2) % 5];
            let year = 1700 + (number * 37 + index * 13) % 200;
            let fact = format!("Le {trade} la refit en {matter} en {year}.");
            // The thing is named by the heading or the paragraph before, as in a real document.
            let mut paragraphs: Vec<String> = (0..3 + (number + index) % 6)
                .map(|it| {
                    let at = number + index * 7 + it * 5;
                    format!(
                        "{} {} {}",
                        FILLER[at % 6],
                        FILLER[(at + 2) % 6],
                        FILLER[(at + 3) % 6]
                    )
                })
                .collect();
            let place = (number + index * 3) % paragraphs.len();
            paragraphs.insert(
                place,
                format!("La {thing} du phare avait souffert de la tempête."),
            );
            paragraphs.insert(place + 1, fact.clone());
            asked.push(Fact {
                question: format!(
                    "D'après mon document, qui a refait la {thing} du phare, et en quelle année ?"
                ),
                sentence: fact,
                words: [trade.to_owned(), year.to_string()],
            });
            Section {
                headings: vec![format!("Livre {number}"), format!("La {thing}")],
                page: None,
                text: paragraphs.join("\n\n"),
            }
        })
        .collect();
    (sections, asked)
}

fn documents(count: usize) -> BTreeMap<&'static str, CutReport> {
    let mut reports = BTreeMap::new();
    let ways = [
        ("beginning", None),
        ("heading", Some(Cut::Heading)),
        ("heading_with_overlap", Some(Cut::HeadingWithOverlap)),
        ("paragraph", Some(Cut::Paragraph)),
    ];
    for (name, way) in ways {
        let started = Instant::now();
        let mut report = CutReport::default();
        for number in 0..count {
            let (sections, asked) = document(number);
            let cut = passages(&sections, way.unwrap_or(Cut::Heading));
            report.passages += cut.len();
            for fact in asked {
                let documents = [(&sections[..], &cut[..])];
                let order: Vec<_> = match way {
                    Some(_) => {
                        let ranked = rank(&documents, &fact.question);
                        ranked.into_iter().take(MOST).map(|(_, it)| it).collect()
                    }
                    None => cut.iter().collect(),
                };
                let mut left = BUDGET;
                let mut is_there = false;
                for passage in order {
                    if passage.text.len() > left {
                        break;
                    }
                    left -= passage.text.len();
                    is_there |= passage.text.contains(&fact.sentence);
                }
                report.asked += 1;
                report.supplied += usize::from(is_there);
                report.bytes += BUDGET - left;
            }
        }
        report.milliseconds = started.elapsed().as_secs_f64() * 1_000.0;
        reports.insert(name, report);
    }
    reports
}

fn book() -> Result<BTreeMap<&'static str, Found>, Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let project = Project::init(&temp.path().join("livre"), "fr-FR".parse()?, "***".into())?;
    // Two sentences of different kinds in each chapter.
    let half = ASKED.len() / 2;
    let mut offers = Vec::new();
    for chapter in 0..half {
        let mut text = format!("# Chapitre {}\n\n", chapter + 1);
        for (scene, place) in [chapter, chapter + half].into_iter().enumerate() {
            if scene > 0 {
                text.push_str("***\n\n");
            }
            for line in 0..6 {
                text.push_str(FILLER[(chapter + line * 5 + scene) % 6]);
                text.push_str("\n\n");
                if line == 2 {
                    text.push_str(ASKED[place].said);
                    text.push_str("\n\n");
                }
            }
        }
        let path = temp.path().join(format!("{:02}.md", chapter + 1));
        fs::write(&path, &text)?;
        project.import(&path)?;
        offers.push(Offer {
            recorded_at_unix_ms: 0,
            ordinal: chapter + 1,
            text,
            summary: None,
            until_scene: None,
            paragraphs: Vec::new(),
        });
    }
    let mut kinds: BTreeMap<&'static str, Found> = BTreeMap::new();
    for (place, asked) in ASKED.iter().enumerate() {
        let call = ToolCall {
            id: "c".into(),
            name: "search_manuscript".into(),
            arguments: json!({ "query": asked.query }).to_string(),
        };
        let result: Value = serde_json::from_str(&call_research_tool(&project, &call).text)?;
        let words: Vec<_> = folded_words(asked.query)
            .into_iter()
            .map(|it| it.key)
            .collect();
        let relevance = Relevance {
            anchor: None,
            query: &words,
            passage: "",
            nearness: 0.0,
        };
        let none: &[Treatment] = &[];
        let supplied = supply(&offers, &relevance, none, |supply| {
            Ok::<_, Infallible>(supply.ordinals.len() <= 3)
        })?;
        let chapter = place % half + 1;
        let found = kinds.entry(asked.kind).or_default();
        found.asked += 1;
        let hits = result["hits"].to_string();
        let said = json!(asked.said).to_string();
        found.by_search += usize::from(hits.contains(said.trim_matches('"')));
        let has_words = supplied.is_some_and(|it| it.ordinals.contains(&chapter));
        found.chapter_supplied += usize::from(has_words);
    }
    Ok(kinds)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A question of these kinds that shares a word with its sentence would be too easy.
    #[test]
    fn a_paraphrase_shares_no_telling_word_with_what_it_asks_for() {
        for asked in ASKED
            .iter()
            .filter(|it| ["paraphrase", "theme"].contains(&it.kind))
        {
            let words = |text: &str| -> Vec<String> {
                let words = folded_words(text).into_iter().map(|it| it.key);
                words.filter(|it| it.chars().count() > 3).collect()
            };
            let said = words(asked.said);
            for word in words(asked.query) {
                assert!(!said.contains(&word), "{word}: {}", asked.said);
            }
        }
    }

    #[test]
    fn each_question_on_a_document_has_its_answer_once() {
        let (sections, asked) = document(3);
        for fact in asked {
            let sections = sections.iter();
            let there = sections.filter(|it| it.text.contains(&fact.sentence));
            assert_eq!(there.count(), 1, "{}", fact.sentence);
        }
    }
}
