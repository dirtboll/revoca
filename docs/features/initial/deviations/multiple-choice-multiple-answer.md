# Plan: Unify `multiple_choice` to Support Single and Multiple Answers

## Overview

Instead of introducing a fourth `multiple_choice_multiple_answer` card variant, refactor `multiple_choice` so its `answer` field is always a list of strings (`Vec<String>`):

- **Single-answer multiple choice:** `answer` is a 1-element YAML sequence (`answer: [One]`).
- **Multi-answer multiple choice:** `answer` is an N-element YAML sequence (`answer: [kube-scheduler, etcd, kube-apiserver]`).

At the same time, replace `BaseCard` + enum-level field matching in [src/model.rs](./src/model.rs) with a flat `Card` struct containing shared metadata (`id`, `prompt`, `deck_file`) and a flattened `CardKind` enum (`Qa`, `FillBlank`, `MultipleChoice`), paired with a minimal `UserAnswer` enum (`Text(String)` / `Choices(Vec<String>)`).

### Why This Keeps the Model Lean

- **Still 3 card types (`qa`, `fill_blank`, `multiple_choice`):** Validation, option rendering, index parsing, answer checking, and result display each have one `MultipleChoice` code path instead of two nearly identical ones.
- **Less boilerplate in `src/model.rs`:** Eliminating `BaseCard` removes repeated `match` arms in `id()`, `prompt()`, `deck_path()`, and `DeckFile::load_from_file()`.
- **Strict Serde type safety without custom deserializers:** `Qa` and `FillBlank` still require scalar `String` answers in YAML, while `MultipleChoice` requires `Vec<String>` for both `options` and `answer`.
- **Zero SQLite schema migrations:** `scheduler_state`, `review_logs`, `exam_sessions`, and `exam_answers` remain unchanged (`PRAGMA user_version = 2`).
- **Zero orchestration changes:** [src/scheduler.rs](./src/scheduler.rs), [src/storage.rs](./src/storage.rs), [src/main.rs](./src/main.rs), and [src/app.rs](./src/app.rs) keep their existing control flow.

---

## 1. YAML Contract & Validation Rules

### YAML Shape

```yaml
cards:
  - id: immutable-binding-keyword
    type: qa
    prompt: What keyword creates a binding that is immutable by default?
    answer: let

  - id: owner-blank
    type: fill_blank
    prompt: Each value in Rust has an _____.
    answer: owner

  - id: valid-owner-count
    type: multiple_choice
    prompt: How many owners can a value have at one time under the basic ownership rule?
    options:
      - Zero
      - One
      - Unlimited
    answer:
      - One

  - id: v2-ma-control-plane
    type: multiple_choice
    prompt: Which are control plane components? (Choose three.)
    options:
      - kube-scheduler
      - etcd
      - kubelet
      - kube-apiserver
      - kube-proxy
    answer:
      - kube-scheduler
      - etcd
      - kube-apiserver
```

### Validation Rules in [src/deck.rs](./src/deck.rs)

For every card in `DeckFile`:

1. `id.trim()` is non-empty and unique within the deck file.
2. `prompt.trim()` is non-empty.
3. Variant-specific validation:
   - **`Qa` / `FillBlank`:** `answer.trim()` is non-empty.
   - **`MultipleChoice`:**
     - `options` contains at least 2 entries (`options.len() >= 2`).
     - Every option is non-empty after `trim()` and exact-unique across `options` (reject both whitespace-only options and duplicate options).
     - `answer` contains at least 1 entry (`!answer.is_empty()`).
     - Every entry in `answer` is non-empty after `trim()`, exact-unique within `answer` (reject duplicate expected answers such as `[One, One]`), and matches an option in `options` by exact string comparison.

---

## 2. Data Model Refactoring ([src/model.rs](./src/model.rs))

### Types

Replace `BaseCard` and `Card` with:

```rust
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
```

*(Verified with `serde_yaml 0.9.34`: `#[serde(flatten)]` on `Card::kind` with `#[serde(tag = "type", rename_all = "snake_case")]` on `CardKind` round-trips cleanly, ignores unknown top-level deck metadata, rejects bare top-level lists, and rejects mismatched scalar/sequence `answer` types.)*

### `Card` & `UserAnswer` Methods

- **Metadata accessors (no `match` needed):**
  - `Card::id(&self) -> &str` returns `&self.id`.
  - `Card::prompt(&self) -> &str` returns `&self.prompt`.
  - `Card::deck_path(&self) -> &str` returns `&self.deck_file`.
  - `Card::type_string(&self) -> String` returns `"Qa"`, `"FillBlank"`, or `"MultipleChoice"`.
- **Deck path hydration:**
  - In `DeckFile::load_from_file` (and `#[cfg(test)] DeckFile::new`), assign `card.deck_file = path.clone()` directly in a simple loop, fixing the pre-existing `deck_file` mismatch in `deck::tests::test_valid_deck`.
- **Answer matching (`Card::is_answer_correct(&self, response: &UserAnswer) -> bool`):**
  - **`Qa` / `FillBlank` + `UserAnswer::Text(resp)`:** Trim surrounding whitespace and compare with Unicode-aware `to_lowercase()` (`resp.trim().to_lowercase() == answer.trim().to_lowercase()`).
  - **`MultipleChoice` + `UserAnswer::Choices(selected)`:** All-or-nothing, order-independent exact set match:
    1. Require `selected.len() == answer.len()`.
    2. Build `HashSet<&str>` from `selected.iter().map(|s| s.trim())` and `answer.iter().map(|s| s.trim())`.
    3. Require `selected_set.len() == expected_set.len() && selected_set == expected_set`.
    - *Why exact (non-lowercased) option comparison for `MultipleChoice`:* Options come directly from `options[idx - 1]` and are validated against `options` by exact string match. Keeping option comparison case-sensitive preserves distinct CLI/technical options (e.g. `-v` vs `-V`) while remaining order-independent.
  - Any mismatched `(CardKind, UserAnswer)` pair returns `false`.
- **Snapshot serialization for `ExamAnswer`:**
  - Update `ExamAnswer::new` to accept `answer: &UserAnswer` instead of `answer: &str`.
  - Add a shared helper `format_choices_snapshot(items: &[String]) -> String` that formats each choice as a bullet item (`- <item>`) and indents any embedded newlines within a choice (`item.replace('\n', "\n  ")`), joining items with `"\n"`.
    - Example for `["Line 1\nLine 2", "Other"]`:
      ```text
      - Line 1
        Line 2
      - Other
      ```
  - `UserAnswer::to_snapshot_string(&self) -> String`:
    - `Text(s)` -> `s.clone()`
    - `Choices(items)` -> `format_choices_snapshot(items)`
  - `Card::expected_snapshot_string(&self) -> String`:
    - `Qa { answer } | FillBlank { answer }` -> `answer.clone()`
    - `MultipleChoice { answer, .. }` -> `format_choices_snapshot(answer)`
  - *Why bulleted + indented continuations:* Prefixing every choice with `- ` (and indenting internal newlines) keeps option boundaries unambiguous in SQLite snapshots and exam-history displays even when a choice contains commas or multi-line text.

---

## 3. Terminal UI Updates ([src/ui.rs](./src/ui.rs))

Both `study` and `exam` call `ui.ask_card(card)` and `ui.show_result(card, &answer)`, so updating `UI::Println` covers both modes automatically.

### Input Collection (`UI::ask_card(&self, card: &Card) -> Result<UserAnswer>`)

- **`CardKind::Qa` / `CardKind::FillBlank`:** Read one line from `stdin` and return `Ok(UserAnswer::Text(answer))`.
- **`CardKind::MultipleChoice { options, .. }`:**
  1. Display numbered options `[1] ...` through `[N] ...`.
  2. Prompt for `Answer` (accepting one or more 1-based option numbers separated by commas and/or whitespace, e.g. `2`, `1, 3, 4`, or `1 3 4`).
  3. Extract a pure helper `parse_choice_indices(input: &str, option_count: usize) -> Result<Vec<usize>>`:
     - Split `input` on `','` and whitespace, filtering empty tokens.
     - Error if no tokens were provided.
     - Parse each token as `usize`; error if invalid or outside `1..=option_count` (also fixing the current `0 - 1` underflow bug when `0` is entered).
     - Error if an index is repeated in the same submission (e.g. `1, 1`), preventing accidental duplicate typos.
  4. On error, print `Error! <reason>` and re-prompt; on success, map indices to `options[idx - 1].clone()` and return `Ok(UserAnswer::Choices(selected))`.
  - *Note:* Do not enforce `selected.len() == answer.len()` during input parsing so prompts like `"Select all that apply"` do not leak the expected answer count via input validation errors.

### Result Feedback (`UI::show_result(&self, card: &Card, answer: &UserAnswer) -> Result<()>`)

- If `card.is_answer_correct(answer)` is `true`: print `Correct` in green bold (unchanged).
- If `false`:
  - For `Qa`, `FillBlank`, and 1-answer `MultipleChoice`: print inline `Wrong! <expected>` (unchanged).
  - For multi-answer `MultipleChoice` (`answer.len() > 1`): print `Wrong!` followed by indented `- <option>` lines for each expected answer so multi-option answers stay readable.

---

## 4. Persistence & Orchestration Impact

- **[src/app.rs](./src/app.rs):** `study()` and `exam()` already let Rust infer `let answer = ui.ask_card(card)?` and pass `&answer` to `card.is_answer_correct(&answer)`, `ui.show_result(card, &answer)`, and `ExamAnswer::new(..., &answer, ...)`. No structural changes are needed.
- **[src/storage.rs](./src/storage.rs) & [src/scheduler.rs](./src/scheduler.rs):** Unchanged. `ExamSession.correct_cards` and `ExamAnswer.is_correct` remain integer/boolean all-or-nothing counts, and `(deck_path, card_id)` scheduler keys are unaffected.

---

## 5. Deck Migration & Documentation

1. **Migrate existing `multiple_choice` decks under `decks/`:**
   - Currently ~3,170 `type: multiple_choice` cards across 30 exam YAML files use scalar `answer: "<option>"`.
   - Convert scalar `answer` values on `type: multiple_choice` cards to 1-element YAML sequences (`answer:\n  - "<option>"`) while preserving file paths, card order, `id`s, `prompt`s, and `options` so existing SQLite scheduler/review states remain intact.
   - Convert [decks/kcna/exam/01-multiple-answer.yaml.bak](./decks/kcna/exam/01-multiple-answer.yaml.bak) from `type: multiple_choice_multiple_answer` to `type: multiple_choice` when ready to activate those cards.
2. **Update [AGENTS.md](./AGENTS.md):**
   - Update the **Multiple Choice**, **Complete Example**, **Validation Constraints**, and **Normal Study and Exam Design** sections to document `answer` as a sequence of one or more exact option strings, numbered multi-selection input, and all-or-nothing set matching.

---

## 6. Implementation & Verification Steps

1. **Refactor [src/model.rs](./src/model.rs):**
   - Replace `BaseCard` + `Card` with `Card` + `CardKind` + `UserAnswer`.
   - Implement `Card::is_answer_correct`, snapshot formatting helpers, and update `ExamAnswer::new` and `DeckFile::load_from_file` / `DeckFile::new`.
   - Add unit tests in `model::tests` covering:
     - YAML deserialization & round-trip for `qa`, `fill_blank`, 1-answer `multiple_choice`, and multi-answer `multiple_choice`.
     - Rejection of scalar `answer` on `multiple_choice` and sequence `answer` on `qa`.
     - Case-insensitive matching for `qa`/`fill_blank`.
     - Order-independent all-or-nothing matching for `multiple_choice` (exact match in different order, missing one answer, extra wrong answer, case-distinct options like `-v` vs `-V`).
     - Snapshot formatting for `UserAnswer::Choices` and `CardKind::MultipleChoice`, including choices containing embedded newlines.
2. **Update validation in [src/deck.rs](./src/deck.rs):**
   - Update `validate_deck` for `CardKind::MultipleChoice { options, answer }`.
   - Update existing `deck::tests` fixtures to `answer: vec![...]` and add focused negative tests for empty `answer` list (`[]`), whitespace-only entry in `answer`, duplicate entries in `answer`, duplicate entries in `options`, and an `answer` item missing from `options`.
3. **Update terminal interaction in [src/ui.rs](./src/ui.rs):**
   - Update `UI::ask_card` and `UI::show_result` for `CardKind` and `UserAnswer`.
   - Add `parse_choice_indices` and unit tests in `ui::tests` for single index (`"2"`), comma/space-separated indices (`"1, 3, 4"`, `"1 3"`), empty input, `"0"`, out-of-bounds index, non-numeric input, and duplicate indices (`"2, 2"`).
4. **Migrate decks & update docs:**
   - Migrate `multiple_choice` cards in `decks/` to single-item `answer` arrays.
   - Update [AGENTS.md](./AGENTS.md) to reflect the unified `multiple_choice` schema and matching behavior.
5. **Run verification:**
   - `cargo test`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo run -- validate decks`
