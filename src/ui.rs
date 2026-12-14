use std::collections::HashSet;
use std::io::{self, Write};

use anyhow::{Context, Result, anyhow};
use clap::ValueEnum;
use crossterm::style::Stylize;

use crate::model::{Card, CardKind, ExamSession, Grade, UserAnswer};

pub struct PrintlnUi;
pub struct RatatuiUi;

pub enum UI {
    Println(PrintlnUi),
    #[allow(dead_code)]
    Ratatui(RatatuiUi),
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiChoice {
    Println,
    Ratatui,
}

fn parse_choice_indices(input: &str, option_count: usize) -> Result<Vec<usize>> {
    let mut indices = Vec::new();
    let mut seen = HashSet::new();

    for token in input
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
    {
        let idx: usize = token
            .parse()
            .map_err(|_| anyhow!("Invalid option number '{}'", token))?;
        if idx == 0 || idx > option_count {
            return Err(anyhow!(
                "Option '{}' is out of range (1..={})",
                idx,
                option_count
            ));
        }
        if !seen.insert(idx) {
            return Err(anyhow!("Duplicate option '{}'", idx));
        }
        indices.push(idx);
    }

    if indices.is_empty() {
        return Err(anyhow!("Please enter at least one option number"));
    }

    Ok(indices)
}

impl UI {
    pub fn ask_card(&self, card: &Card) -> Result<UserAnswer> {
        match self {
            UI::Println(_) => {
                println!("-----------------");
                println!("  {} {}", "Question".blue().bold(), card.prompt());
                match &card.kind {
                    CardKind::Qa { .. } | CardKind::FillBlank { .. } => {
                        let mut answer = String::new();
                        print!("    {} ", "Answer".blue().bold());

                        io::stdout()
                            .flush()
                            .with_context(|| anyhow!("Failed to flush stdout for card {}", card.id()))?;
                        io::stdin()
                            .read_line(&mut answer)
                            .with_context(|| anyhow!("Failed to read answer for card {}", card.id()))?;
                        Ok(UserAnswer::Text(answer))
                    }
                    CardKind::MultipleChoice { options, .. } => {
                        for (opt_i, opt) in options.iter().enumerate() {
                            println!("       [{}] {}", format!("{}", opt_i + 1).bold(), opt);
                        }
                        loop {
                            let mut input = String::new();
                            print!("    {} ", "Answer".blue().bold());

                            io::stdout()
                                .flush()
                                .with_context(|| anyhow!("Failed to flush stdout for card {}", card.id()))?;
                            io::stdin()
                                .read_line(&mut input)
                                .with_context(|| anyhow!("Failed to read answer for card {}", card.id()))?;

                            match parse_choice_indices(&input, options.len()) {
                                Ok(indices) => {
                                    let selected = indices
                                        .into_iter()
                                        .map(|idx| options[idx - 1].clone())
                                        .collect();
                                    return Ok(UserAnswer::Choices(selected));
                                }
                                Err(e) => {
                                    println!("    {} {}", "Error!".red().bold(), e);
                                }
                            }
                        }
                    }
                }
            }
            UI::Ratatui(_) => match &card.kind {
                CardKind::Qa { .. } | CardKind::FillBlank { .. } => {
                    Ok(UserAnswer::Text(String::new()))
                }
                CardKind::MultipleChoice { .. } => Ok(UserAnswer::Choices(Vec::new())),
            },
        }
    }

    pub fn show_result(&self, card: &Card, answer: &UserAnswer) -> Result<()> {
        if card.is_answer_correct(answer) {
            println!("   {}", "Correct".green().bold());
        } else {
            match self {
                UI::Println(_) => {
                    match &card.kind {
                        CardKind::Qa { answer: expected }
                        | CardKind::FillBlank { answer: expected } => {
                            println!("    {} {}", "Wrong!".red().bold(), expected);
                        }
                        CardKind::MultipleChoice {
                            answer: expected_answers,
                            ..
                        } => {
                            if expected_answers.len() == 1 {
                                println!("    {} {}", "Wrong!".red().bold(), expected_answers[0]);
                            } else {
                                println!("    {}", "Wrong!".red().bold());
                                for expected in expected_answers {
                                    println!("      - {}", expected.replace('\n', "\n        "));
                                }
                            }
                        }
                    }

                    io::stdout()
                        .flush()
                        .with_context(|| anyhow!("Failed to flush stdout for card {}", card.id()))?;
                }
                UI::Ratatui(_) => {}
            }
        }

        Ok(())
    }

    pub fn ask_grade(&self) -> Result<Grade> {
        match self {
            UI::Println(_) => {
                loop {
                    println!();
                    println!("  {}", "Please grade 1 (Again), 2 (Hard), 3 (Good), or 4 (Easy)".grey());
                    print!("     {} ", "Grade".yellow().bold());
                    io::stdout().flush()
                        .with_context(|| anyhow!("Failed to flush stdout for card"))?;
    
                    let mut answer = String::new();
                    io::stdin()
                        .read_line(&mut answer)
                        .with_context(|| anyhow!("Failed to read answer for grade"))?;

                    if let Ok(grade) = answer.trim().parse::<Grade>() {
                        return Ok(grade)
                    }
                }
            }
            UI::Ratatui(_) => {
                Ok(Grade::Again)
            }
        }
    }

    pub fn print_exam_result(&self, exam_session: &ExamSession) -> Result<()> {
        match self {
            UI::Println(_) => {
                let score = exam_session.score();
                println!("-----------------");
                println!();
                println!("    {}", "Result".green().bold());
                println!("   {} {}/{}", "Correct".blue().bold(), exam_session.correct_cards, exam_session.total_cards);
                println!("     {} {}", "Score".blue().bold(), if score >= 90 {
                    format!("{}%", score).green().bold()
                } else if score >= 50 {
                    format!("{}%", score).yellow().bold()
                } else {
                    format!("{}%", score).red().bold()
                });
            }
            UI::Ratatui(_) => {}
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_choice_indices_valid() {
        assert_eq!(parse_choice_indices("2\n", 4).unwrap(), vec![2]);
        assert_eq!(parse_choice_indices("1, 3, 4\n", 4).unwrap(), vec![1, 3, 4]);
        assert_eq!(parse_choice_indices("4 1 3", 4).unwrap(), vec![4, 1, 3]);
        assert_eq!(parse_choice_indices(" 1,2  4 ", 4).unwrap(), vec![1, 2, 4]);
    }

    #[test]
    fn test_parse_choice_indices_invalid() {
        assert!(parse_choice_indices("   \n", 4).is_err());
        assert!(parse_choice_indices(", ,", 4).is_err());
        assert!(parse_choice_indices("0", 4).is_err());
        assert!(parse_choice_indices("5", 4).is_err());
        assert!(parse_choice_indices("1, two", 4).is_err());
        assert!(parse_choice_indices("2, 2", 4).is_err());
    }
}

