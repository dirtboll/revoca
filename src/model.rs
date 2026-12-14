use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, absolute};
use std::str::FromStr;

use anyhow::{Context, Error, Result, anyhow};
use serde::{Deserialize, Serialize, Serializer};
use smart_default::SmartDefault;
use uuid::Uuid;

pub fn format_choices_snapshot(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("- {}", item.replace('\n', "\n  ")))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Card {
    pub id: String,
    pub prompt: String,
    #[serde(skip)]
    pub deck_file: String,
    #[serde(flatten)]
    pub kind: CardKind,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CardKind {
    Qa {
        answer: String,
    },
    FillBlank {
        answer: String,
    },
    MultipleChoice {
        options: Vec<String>,
        answer: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserAnswer {
    Text(String),
    Choices(Vec<String>),
}

impl UserAnswer {
    pub fn to_snapshot_string(&self) -> String {
        match self {
            UserAnswer::Text(s) => s.clone(),
            UserAnswer::Choices(items) => format_choices_snapshot(items),
        }
    }
}

impl Card {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn prompt(&self) -> &str {
        &self.prompt
    }
    pub fn deck_path(&self) -> &str {
        &self.deck_file
    }
    pub fn expected_snapshot_string(&self) -> String {
        match &self.kind {
            CardKind::Qa { answer } | CardKind::FillBlank { answer } => answer.clone(),
            CardKind::MultipleChoice { answer, .. } => format_choices_snapshot(answer),
        }
    }
    pub fn is_answer_correct(&self, response: &UserAnswer) -> bool {
        match (&self.kind, response) {
            (CardKind::Qa { answer } | CardKind::FillBlank { answer }, UserAnswer::Text(resp)) => {
                resp.trim().to_lowercase() == answer.trim().to_lowercase()
            }
            (CardKind::MultipleChoice { answer, .. }, UserAnswer::Choices(selected)) => {
                if answer.is_empty() || selected.len() != answer.len() {
                    return false;
                }
                let selected_set: HashSet<&str> = selected.iter().map(|s| s.trim()).collect();
                let expected_set: HashSet<&str> = answer.iter().map(|s| s.trim()).collect();
                selected_set.len() == expected_set.len() && selected_set == expected_set
            }
            _ => false,
        }
    }
    pub fn type_string(&self) -> String {
        let type_str = match self.kind {
            CardKind::Qa { .. } => "Qa",
            CardKind::FillBlank { .. } => "FillBlank",
            CardKind::MultipleChoice { .. } => "MultipleChoice",
        };
        type_str.to_string()
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct DeckFile {
    pub cards: Vec<Card>,

    #[serde(skip)]
    path: String,
}

impl DeckFile {
    #[cfg(test)]
    pub fn new<P: AsRef<Path>>(path: P, mut cards: Vec<Card>) -> Self {
        let abs_path = absolute(path.as_ref()).unwrap();
        let path_string = abs_path.into_string().unwrap();
        for card in &mut cards {
            card.deck_file = path_string.clone();
        }
        DeckFile {
            cards,
            path: path_string,
        }
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn load_from_file<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path_ref = path.as_ref();
        let abs_path = absolute(path_ref).with_context(|| {
            anyhow!(
                "Failed to retrieve absolute path of deck '{}'",
                path_ref.display()
            )
        })?;
        let abs_path_str = abs_path.clone().into_string().map_err(|_| {
            anyhow!(
                "Failed to convert deck '{}' path to string",
                abs_path.display()
            )
        })?;
        let fd = File::open(&abs_path)
            .with_context(|| anyhow!("Failed to open file '{}'", abs_path.display()))?;
        let mut deck: Self = serde_yaml::from_reader(fd)
            .with_context(|| anyhow!("Failed to parse YAML file '{}'", abs_path.display()))?;
        for card in &mut deck.cards {
            card.deck_file = abs_path_str.clone();
        }
        deck.path = abs_path_str;
        Ok(deck)
    }
}

#[derive(Debug)]
pub struct DeckManager {
    root: String,
    decks: HashMap<String, DeckFile>,
    relationships: HashMap<String, HashSet<String>>,
}

impl DeckManager {
    pub fn new<P: AsRef<Path>>(root: P) -> Result<Self> {
        let root_ref = root.as_ref();
        let root_absolute = absolute(root_ref)
            .with_context(|| anyhow!("Failed to change deck manager root path '{}' to absolute", root_ref.display()))?;
        let root_absolute_string = root_absolute.into_string()
            .map_err(|_| anyhow!("Failed to parse root path '{}' to string", root_ref.display()))?;
        Ok(DeckManager{ root: root_absolute_string.clone(), decks: HashMap::new(), relationships: HashMap::new() })
    }
    pub fn len(&self) -> usize {
        self.decks.len()
    }
    pub fn decks(&self) -> &HashMap<String, DeckFile> {
        &self.decks
    }
    pub fn root(&self) -> &String {
        &self.root
    } 
    pub fn add_deck(&mut self, deck: DeckFile) -> Result<()> {
        let deck_path = deck.path();

        if !deck_path.starts_with(&self.root) {
            return Err(anyhow!("Deck '{}' is not inside manager's root '{}'", deck.path(), self.root))
        }

        let rel_path = deck_path
            .strip_prefix(&self.root)
            .map(|p| p.strip_prefix("/").unwrap_or(p))
            .map(|p| Path::new(".").join(p))
            .with_context(|| anyhow!("Failed to transform deck '{}' path to relative", deck.path()))?;
        let rel_path_string = rel_path.to_str()
            .with_context(|| anyhow!("Failed to get string representation of root path '{}'", rel_path.display()))?
            .to_string();

        self.decks.insert(rel_path_string, deck);

        let deck_ancestors: Vec<&str> = rel_path.ancestors().filter_map(|a| a.to_str()).collect();
        for folder_i in (1..deck_ancestors.len()).rev() {
            let parent_folder = deck_ancestors[folder_i];
            if Path::new(parent_folder).eq(Path::new("")) { continue };
            
            let child_folder = deck_ancestors[folder_i-1];
            let folder_children = self.relationships
                .entry(parent_folder.to_string())
                .or_default();
            folder_children.insert(child_folder.to_string());
        }

        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, SmartDefault)]
pub struct Schedule {
    #[default = 0]
    pub due_at: i64,
    #[default = 0]
    pub interval_seconds: i64,
    #[default = 2.5]
    pub ease: f64,
    #[default = 0]
    pub repetitions: i32,
}

impl Schedule {
    pub fn from(state: &SchedulerState) -> Self {
        Schedule{
            due_at: state.schedule.due_at,
            interval_seconds: state.schedule.interval_seconds,
            ease: state.schedule.ease,
            repetitions: state.schedule.repetitions
        }
    }
}



#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct SchedulerState {
    pub deck_path: String,
    pub card_id: String,
    
    #[serde(flatten)]
    pub schedule: Schedule,
}

#[repr(u8)] 
#[derive(Debug, Serialize, Deserialize, PartialEq, Clone)]
pub enum Grade {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4
}

fn serialize_grade<S>(grade: &Grade, serializer: S) -> Result<S::Ok, S::Error>
where 
    S: Serializer 
{
    let grade_int = grade.clone() as u8;
    serializer.serialize_u8(grade_int)
}

impl TryFrom<u8> for Grade {
    type Error = anyhow::Error;

    fn try_from(v: u8) -> std::prelude::v1::Result<Self, Self::Error> {
        match v {
            v if v == Grade::Again as u8 => Ok(Grade::Again),
            v if v == Grade::Hard as u8 => Ok(Grade::Hard),
            v if v == Grade::Good as u8 => Ok(Grade::Good),
            v if v == Grade::Easy as u8 => Ok(Grade::Easy),
            _ => Err(anyhow!("Int {} can't be parsed to grade", v)),
        }
    }
}

impl FromStr for Grade {
    type Err = Error;

    fn from_str(s: &str) -> std::prelude::v1::Result<Self, Self::Err> {
        let parse_int = s.parse::<u8>()
            .map_err(|_| anyhow!("String '{}' can't be parsed to u8", s))?;

        Grade::try_from(parse_int)
            .map_err(|_| anyhow!("String '{}' can't be parsed to grade", s))
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ReviewLog {
    pub id: String,
    pub deck_path: String,
    pub card_id: String,
    #[serde(serialize_with = "serialize_grade")]
    pub grade: Grade,
    pub reviewed_at: i64,
    pub resulting_due_at: i64,
    pub resulting_interval_seconds: i64,
    pub resulting_ease: f64,
    pub resulting_repetitions: i32,
}

impl ReviewLog {
    pub fn new(state: &SchedulerState, grade: Grade, reviewed_at_ts: i64) -> ReviewLog {
        ReviewLog { 
            id: Uuid::now_v7().to_string(), 
            deck_path: state.deck_path.to_string(), 
            card_id: state.card_id.to_string(), 
            grade: grade, 
            reviewed_at: reviewed_at_ts, 
            resulting_due_at: state.schedule.due_at, 
            resulting_interval_seconds: state.schedule.interval_seconds, 
            resulting_ease: state.schedule.ease, 
            resulting_repetitions: state.schedule.repetitions
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ExamSession {
    id: String,
    pub selected_deck_path: String,
    pub started_at: i64,
    pub completed_at: i64,
    pub total_cards: i64,
    pub correct_cards: i64
}

impl ExamSession {
    pub fn new(selected_deck_path: &str, started_at: i64, completed_at: i64, total_cards: i64, correct_cards: i64) -> ExamSession {
        ExamSession {
            id: Uuid::now_v7().to_string(),
            selected_deck_path: selected_deck_path.to_string(),
            started_at: started_at,
            completed_at: completed_at,
            total_cards: total_cards,
            correct_cards: correct_cards,
        }
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn score(&self) -> i64 {
        ((self.correct_cards as f64 / self.total_cards as f64) * 100_f64) as i64
    }
}

fn serialize_bool<S>(boolean: &bool, serializer: S) -> Result<S::Ok, S::Error>
where 
    S: Serializer 
{
    let boolean_int: u8 = if *boolean { 1 } else { 0 };
    serializer.serialize_u8(boolean_int)
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ExamAnswer {
    id: String,
    pub exam_session_id: String,
    pub position: i64, // Numerical order of the cards when shown in exam mode
    pub deck_path: String,
    pub card_id: String,
    pub card_type: String,
    pub prompt: String,
    pub typed_response: String,
    pub expected_answer: String,
    #[serde(serialize_with = "serialize_bool")]
    pub is_correct: bool,
    pub answered_at: i64,
}

impl ExamAnswer {
    pub fn new(
        exam_session: &ExamSession,
        position: i64,
        card: &Card,
        answer: &UserAnswer,
        is_correct: bool,
        answered_at: i64,
    ) -> ExamAnswer {
        ExamAnswer {
            id: Uuid::now_v7().to_string(),
            exam_session_id: exam_session.id.to_string(),
            position,
            deck_path: card.deck_path().to_string(),
            card_id: card.id().to_string(),
            card_type: card.type_string(),
            prompt: card.prompt().to_string(),
            typed_response: answer.to_snapshot_string(),
            expected_answer: card.expected_snapshot_string(),
            is_correct,
            answered_at,
        }
    }
    pub fn id(&self) -> &str {
        &self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qa_card(answer: &str) -> Card {
        Card {
            id: "qa-1".to_string(),
            prompt: "Prompt?".to_string(),
            deck_file: "deck.yaml".to_string(),
            kind: CardKind::Qa {
                answer: answer.to_string(),
            },
        }
    }

    fn mc_card(options: &[&str], answer: &[&str]) -> Card {
        Card {
            id: "mc-1".to_string(),
            prompt: "Choose:".to_string(),
            deck_file: "deck.yaml".to_string(),
            kind: CardKind::MultipleChoice {
                options: options.iter().map(|s| s.to_string()).collect(),
                answer: answer.iter().map(|s| s.to_string()).collect(),
            },
        }
    }

    #[test]
    fn test_yaml_roundtrip_all_card_kinds() {
        let yaml = r#"
cards:
  - id: q1
    type: qa
    prompt: What keyword creates an immutable binding?
    answer: let
  - id: fb1
    type: fill_blank
    prompt: Each value in Rust has an _____.
    answer: owner
  - id: mc-single
    type: multiple_choice
    prompt: How many owners can a value have?
    options:
      - Zero
      - One
      - Unlimited
    answer:
      - One
  - id: mc-multi
    type: multiple_choice
    prompt: Which are control plane components?
    options:
      - kube-scheduler
      - etcd
      - kubelet
      - kube-apiserver
    answer:
      - kube-scheduler
      - etcd
      - kube-apiserver
"#;
        let parsed: DeckFile = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(parsed.cards.len(), 4);

        let serialized = serde_yaml::to_string(&parsed).unwrap();
        let roundtripped: DeckFile = serde_yaml::from_str(&serialized).unwrap();
        assert_eq!(parsed, roundtripped);
    }

    #[test]
    fn test_yaml_rejects_mismatched_answer_shapes() {
        let scalar_mc = r#"
cards:
  - id: mc1
    type: multiple_choice
    prompt: Pick one
    options: [A, B]
    answer: A
"#;
        assert!(serde_yaml::from_str::<DeckFile>(scalar_mc).is_err());

        let sequence_qa = r#"
cards:
  - id: q1
    type: qa
    prompt: Question?
    answer: [a, b]
"#;
        assert!(serde_yaml::from_str::<DeckFile>(sequence_qa).is_err());
    }

    #[test]
    fn test_qa_unicode_case_insensitive_matching() {
        let card = qa_card("Straße");
        assert!(card.is_answer_correct(&UserAnswer::Text("  straße  ".to_string())));
        assert!(!card.is_answer_correct(&UserAnswer::Text("strasse".to_string())));
        assert!(!card.is_answer_correct(&UserAnswer::Choices(vec!["Straße".to_string()])));
    }

    #[test]
    fn test_multiple_choice_set_matching() {
        let multi = mc_card(
            &["kube-scheduler", "etcd", "kubelet", "kube-apiserver"],
            &["kube-scheduler", "etcd", "kube-apiserver"],
        );

        assert!(multi.is_answer_correct(&UserAnswer::Choices(vec![
            "kube-apiserver".to_string(),
            "kube-scheduler".to_string(),
            "etcd".to_string(),
        ])));
        assert!(!multi.is_answer_correct(&UserAnswer::Choices(vec![
            "kube-scheduler".to_string(),
            "etcd".to_string(),
        ])));
        assert!(!multi.is_answer_correct(&UserAnswer::Choices(vec![
            "kube-scheduler".to_string(),
            "etcd".to_string(),
            "kube-apiserver".to_string(),
            "kubelet".to_string(),
        ])));
        assert!(!multi.is_answer_correct(&UserAnswer::Choices(vec![
            "kube-scheduler".to_string(),
            "etcd".to_string(),
            "etcd".to_string(),
        ])));

        let case_sensitive = mc_card(&["-v", "-V"], &["-V"]);
        assert!(case_sensitive.is_answer_correct(&UserAnswer::Choices(vec!["-V".to_string()])));
        assert!(!case_sensitive.is_answer_correct(&UserAnswer::Choices(vec!["-v".to_string()])));
    }

    #[test]
    fn test_choices_snapshot_formatting() {
        let card = mc_card(&["Line 1\nLine 2", "Other", "Third"], &["Line 1\nLine 2", "Other"]);
        let session = ExamSession::new("decks", 100, 200, 1, 1);
        let answer = UserAnswer::Choices(vec!["Line 1\nLine 2".to_string(), "Other".to_string()]);
        let exam_answer = ExamAnswer::new(&session, 0, &card, &answer, true, 150);

        let expected = "- Line 1\n  Line 2\n- Other";
        assert_eq!(exam_answer.typed_response, expected);
        assert_eq!(exam_answer.expected_answer, expected);
    }
}