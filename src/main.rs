use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod storage;
mod model;
mod deck;
mod scheduler;
mod app;
mod ui;

use crate::deck::{validate, collect_decks};
use crate::storage::Storage;
use crate::app::{AppContext, study, exam};
use crate::ui::{UI,UiChoice, PrintlnUi};

#[derive(Parser)]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(global(true), short, long, default_value = ".flashcards.db")]
    db: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    #[command(about("Validate deck(s) under specified root path"), long_about = None)]
    Validate {
        #[arg(help("The root path to validate"))]
        root: PathBuf,
    },
    #[command(about("Start study session"), long_about = None)]
    Study {
        #[arg(help("The root path to load the decks from"), default_value = "./decks")]
        root: PathBuf,

        #[arg(help("The UI to use"), default_value = "println", short, long, default_value = "println")]
        ui: UiChoice,

        #[arg(help("Whether to study all cards instead of undue + unseen"), default_value = "false", short, long)]
        all: bool,

        #[arg(help("Number of cards to pull from decks, 0 means all"), default_value = "0", short, long)]
        num_cards: u32,
    },
    #[command(about("Start exam session"), long_about = None)]
    Exam {
        #[arg(help("The root path to load the decks from"), default_value = "./decks")]
        root: PathBuf,

        #[arg(help("The UI to use"), default_value = "println", short, long)]
        ui: UiChoice,

        #[arg(help("Number of cards to pull from decks, 0 means all"), default_value = "0", short, long)]
        num_cards: u32,
    }
}


fn main() -> Result<()> {
    let args = Args::parse();
    let db = args.db;

    match &args.command {
        Commands::Validate { root } => {
            validate(root)?;
            println!("Validate success!");
        }
        Commands::Study { root , ui, all, num_cards} => {
            let mut storage = Storage::new(&db)
                .with_context(|| anyhow!("Failed to create storage"))?;
            storage.migrate()
                .with_context(|| anyhow!("Failed to migrate storage"))?;
            let (deck_manager, _) = collect_decks(&root)?;
            let mut ctx = AppContext{
                storage: storage,
                deck_manager: deck_manager,
                is_all_card: *all,
                num_cards: *num_cards
            };
            match ui {
                UiChoice::Println => {
                    let mut ui_obj = UI::Println(PrintlnUi{});
                    study(&mut ctx, &mut ui_obj)?
                }
                UiChoice::Ratatui => {}
            }
        }
        Commands::Exam { root, ui , num_cards} => {
            let mut storage = Storage::new(&db)
                .with_context(|| anyhow!("Failed to create storage"))?;
            storage.migrate()
                .with_context(|| anyhow!("Failed to migrate storage"))?;
            let (deck_manager, _) = collect_decks(&root)?;
            let mut ctx = AppContext{
                storage: storage,
                deck_manager: deck_manager,
                is_all_card: true,
                num_cards: *num_cards
            };
            match ui {
                UiChoice::Println => {
                    let mut ui_obj = UI::Println(PrintlnUi{});
                    exam(&mut ctx, &mut ui_obj)?
                }
                UiChoice::Ratatui => {}
            }
        }
    }

    Ok(())
}
