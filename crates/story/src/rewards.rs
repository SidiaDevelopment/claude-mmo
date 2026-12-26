//! What all quests give, as a table: to be looked at, changed, and taken to a
//! spreadsheet and back.

use std::collections::{BTreeMap, BTreeSet};

use crate::file::{Kind, QuestInfo, StoryFile};
use crate::{
    outline, questlines, BuiltIn, Held, Inside, Names, NodeId, SlotAt, StoryEdit, Titles, Words,
};

/// One reward of one quest, see [`rewards_table`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewardRow {
    /// The key of the story.
    pub story: String,
    pub name: String,
    /// The storyline, "" for none, and the place in it.
    pub line: String,
    pub order: u32,
    /// What it is meant for, 0 if not said. The same in all rows of a quest.
    pub level: u32,
    /// None: the quest gives nothing where it is done.
    pub at: Option<RewardAt>,
    pub gold: Cell,
    pub experience: Cell,
    pub items: Vec<ItemCell>,
}

/// The `exchange` that gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewardAt {
    /// The box in the story: the `exchange`, or the `piece` that has it.
    pub node: NodeId,
    /// "19", or "22/5" for box 5 of the piece that box 22 uses.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cell {
    /// None: it is worked out while the story runs.
    pub number: Option<i64>,
    /// The number, or how it is worked out.
    pub text: String,
    /// The slot in the story in which it is written as a plain number, so that
    /// [`set_reward`] can change it. None: something else gives it, or a piece
    /// has it and not the story.
    pub edit: Option<(NodeId, SlotAt)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemCell {
    /// Its key. "" if it is not known.
    pub item: String,
    pub name: String,
    pub count: Cell,
}

/// All quests with what they give where they are done. Several rows of a quest
/// are alternatives, or come one after the other. By storyline, those without
/// one last, and in its order.
pub fn rewards_table<'a>(
    stories: impl IntoIterator<Item = &'a StoryFile>,
    names: &Names,
    titles: &Titles,
) -> Vec<RewardRow> {
    let mut rows = Vec::new();
    for story in stories {
        let Some(quest) = &story.quest else {
            continue;
        };
        let row = RewardRow {
            story: story.key.clone(),
            name: story.name.clone(),
            line: quest.line.trim().to_owned(),
            order: quest.order,
            level: quest.level,
            at: None,
            gold: Cell::none(),
            experience: Cell::none(),
            items: Vec::new(),
        };
        let table = Table {
            story,
            built: story.built_in(names),
            names,
            titles,
        };
        let before = rows.len();
        for node in rewarding(&table.built.story, titles) {
            rows.extend(table.row(&row, node));
        }
        if rows.len() == before {
            rows.push(row);
        }
    }
    // Stable: the rewards of a quest stay in their order.
    rows.sort_by(|a, b| {
        let key = |row: &RewardRow| (row.line.is_empty(), row.line.clone(), row.order);
        (key(a), &a.story).cmp(&(key(b), &b.story))
    });
    rows
}

/// The exchanges that give what is given where the quest is done.
fn rewarding(story: &StoryFile, titles: &Titles) -> Vec<NodeId> {
    let rewards = questlines::rewards(story, &outline(story, titles), titles);
    rewards.into_iter().map(|reward| reward.node).collect()
}

struct Table<'a> {
    story: &'a StoryFile,
    built: BuiltIn,
    names: &'a Names,
    titles: &'a Titles,
}

impl Table<'_> {
    fn row(&self, row: &RewardRow, id: NodeId) -> Option<RewardRow> {
        let node = self.built.story.node(id)?;
        let Kind::Exchange { give, .. } = &node.kind else {
            return None;
        };
        let words = Words::new(&self.built.story, self.titles);
        let items = give.iter().enumerate().map(|(i, stack)| ItemCell {
            item: self
                .built
                .story
                .key_in(&stack.item)
                .unwrap_or("")
                .to_owned(),
            name: words.thing(&stack.item, crate::SlotType::Item),
            count: self.cell(&words, id, SlotAt::GiveCount(i)),
        });
        let inside = self.built.inside.get(&id);
        let at = RewardAt {
            node: self.built.in_file(id),
            name: inside.map_or_else(|| id.to_string(), Inside::to_string),
        };
        Some(RewardRow {
            at: Some(at),
            gold: self.cell(&words, id, SlotAt::GiveGold),
            experience: self.cell(&words, id, SlotAt::GiveXp),
            items: items.collect(),
            ..row.clone()
        })
    }

    fn cell(&self, words: &Words, id: NodeId, at: SlotAt) -> Cell {
        let slot = self.built.story.node(id).and_then(|n| n.kind.slot(at));
        let Some(slot) = slot else {
            return Cell::none();
        };
        let number = match slot.holds {
            Held::Number(number) => Some(number),
            Held::Box(from) => match self.built.story.node(from).map(|n| &n.kind) {
                Some(Kind::Number { value }) => Some(*value),
                _ => None,
            },
            _ => None,
        };
        Cell {
            number,
            text: number.map_or_else(|| words.slot(&slot), |number| number.to_string()),
            edit: self.written(id, at),
        }
    }

    /// Where in the story the plain number stands that is in this slot: from
    /// the piece outwards as long as an input gives it.
    fn written(&self, id: NodeId, mut at: SlotAt) -> Option<(NodeId, SlotAt)> {
        let is_plain = |node: NodeId, at| {
            let slot = self.story.node(node)?.kind.slot(at)?;
            matches!(slot.holds, Held::Number(_)).then_some((node, at))
        };
        let Some(inside) = self.built.inside.get(&id) else {
            return is_plain(id, at);
        };
        for (level, (key, node)) in inside.path.iter().enumerate().rev() {
            let piece = self.names.pieces.get(key)?;
            let boxed = |id: NodeId| piece.nodes.iter().find(|node| node.id == id);
            let Held::Box(from) = boxed(*node)?.kind.slot(at)?.holds else {
                return None;
            };
            let Kind::PieceInput { input, .. } = boxed(from)?.kind else {
                return None;
            };
            // The box that uses this piece: in the piece around it, or in the
            // story.
            let user = match level.checked_sub(1) {
                Some(outer) => {
                    let (key, node) = inside.path.get(outer)?;
                    let mut nodes = self.names.pieces.get(key)?.nodes.iter();
                    nodes.find(|n| n.id == *node)?
                }
                None => self.story.node(inside.at)?,
            };
            let Kind::Piece { slots, .. } = &user.kind else {
                return None;
            };
            at = SlotAt::Piece(slots.iter().position(|slot| slot.input == input)?);
        }
        is_plain(inside.at, at)
    }
}

impl Cell {
    fn none() -> Self {
        Self {
            number: Some(0),
            text: "0".into(),
            edit: None,
        }
    }

    pub fn is_computed(&self) -> bool {
        self.number.is_none()
    }
}

/// Writes another number into a [`Cell::edit`]. Err: in words, why not.
pub fn set_reward(
    story: &StoryFile,
    (node, at): (NodeId, SlotAt),
    number: i64,
) -> Result<StoryEdit, String> {
    let mut edit = StoryEdit::default();
    write(&mut edit, story, (node, at), number)?;
    Ok(edit)
}

fn write(
    edit: &mut StoryEdit,
    story: &StoryFile,
    (id, at): (NodeId, SlotAt),
    number: i64,
) -> Result<(), String> {
    let least = i64::from(matches!(at, SlotAt::GiveCount(_)));
    let most = match at {
        SlotAt::GiveCount(_) => u16::MAX.into(),
        _ => u32::MAX.into(),
    };
    if !(least..=most).contains(&number) {
        return Err(format!("{number} is not between {least} and {most}"));
    }
    let slot = story.node(id).and_then(|node| node.kind.slot(at));
    if !matches!(slot.map(|slot| slot.holds), Some(Held::Number(_))) {
        return Err(format!("no plain number is written in {at} of box {id}"));
    }
    let node = edit.node(story, id).ok_or("the box is not there")?;
    node.kind.put(at, Held::Number(number));
    Ok(())
}

/// The quest as it is with another level. None if the story has none.
pub fn set_level(story: &StoryFile, level: u32) -> Option<QuestInfo> {
    let quest = story.quest.as_ref()?;
    Some(QuestInfo {
        level,
        ..quest.clone()
    })
}

/// What a storyline gives altogether: from the quests' smallest rewards to
/// their greatest.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineSum {
    /// "" for the quests without a storyline.
    pub line: String,
    pub quests: usize,
    pub gold: [i64; 2],
    pub experience: [i64; 2],
    /// The most of each, by key.
    pub items: BTreeMap<String, i64>,
    /// There are numbers that are worked out while a story runs, which are not
    /// counted.
    pub is_open: bool,
}

/// The sums of a [`rewards_table`], in its order.
pub fn line_sums(rows: &[RewardRow]) -> Vec<LineSum> {
    let mut sums: Vec<LineSum> = Vec::new();
    for quest in rows.chunk_by(|a, b| a.story == b.story) {
        let Some(first) = quest.first() else {
            continue;
        };
        if sums.last().is_none_or(|sum| sum.line != first.line) {
            sums.push(LineSum {
                line: first.line.clone(),
                ..LineSum::default()
            });
        }
        let Some(sum) = sums.last_mut() else {
            continue;
        };
        sum.quests += 1;
        let mut items: BTreeMap<&str, i64> = BTreeMap::new();
        for item in quest.iter().flat_map(|row| &row.items) {
            let most = items.entry(&item.item).or_default();
            *most = (*most).max(item.count.number.unwrap_or(0));
            sum.is_open |= item.count.is_computed();
        }
        for (item, count) in items {
            let all = sum.items.entry(item.to_owned()).or_default();
            *all = all.saturating_add(count);
        }
        let mut add = |total: &mut [i64; 2], of: fn(&RewardRow) -> &Cell| {
            sum.is_open |= quest.iter().any(|row| of(row).is_computed());
            let numbers = || quest.iter().map(|row| of(row).number.unwrap_or(0));
            let ends = [numbers().min(), numbers().max()];
            for (total, end) in total.iter_mut().zip(ends) {
                *total = total.saturating_add(end.unwrap_or(0));
            }
        };
        add(&mut sum.gold, |row| &row.gold);
        add(&mut sum.experience, |row| &row.experience);
    }
    sums
}

// ------------------------------------------------------------------ CSV ---

const COLUMNS: [&str; 9] = [
    "story",
    "name",
    "storyline",
    "order",
    "level",
    "reward",
    "gold",
    "experience",
    "items",
];

/// The table as text for a spreadsheet: always the same for the same table.
/// Items are `iron_helm*1 | health_potion*3`.
pub fn rewards_to_csv(rows: &[RewardRow]) -> String {
    let mut text = COLUMNS.join(",") + "\n";
    for row in rows {
        let fields = fields(row).map(|field| quoted(&field));
        text += &fields.join(",");
        text.push('\n');
    }
    text
}

fn fields(row: &RewardRow) -> [String; 9] {
    let at = row.at.as_ref();
    let items = row.items.iter();
    let items = items.map(|item| format!("{}*{}", item.item, item.count.text));
    [
        row.story.clone(),
        row.name.clone(),
        row.line.clone(),
        row.order.to_string(),
        row.level.to_string(),
        at.map(|at| at.name.clone()).unwrap_or_default(),
        row.gold.text.clone(),
        row.experience.text.clone(),
        items.collect::<Vec<_>>().join(ITEMS),
    ]
}

const ITEMS: &str = " | ";

fn quoted(field: &str) -> String {
    if field.contains([',', ';', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

/// The changes that a table from a spreadsheet makes, by the key of the story.
/// Rows can be missing or in another order.
///
/// Level, gold, experience and the counts of items can be changed where they
/// are plain numbers in the story. Err: everything that does not fit, with the
/// line; then nothing is to be changed.
pub fn rewards_from_csv<'a>(
    text: &str,
    stories: impl IntoIterator<Item = &'a StoryFile>,
    names: &Names,
    titles: &Titles,
) -> Result<BTreeMap<String, StoryEdit>, Vec<String>> {
    let stories: BTreeMap<&str, &StoryFile> = stories
        .into_iter()
        .map(|story| (story.key.as_str(), story))
        .collect();
    let rows = rewards_table(stories.values().copied(), names, titles);
    let mut lines = records(text).map_err(|reason| vec![reason])?.into_iter();
    let head = lines.next().map(|(_, fields)| fields).unwrap_or_default();
    if head != COLUMNS {
        let columns = COLUMNS.join(", ");
        return Err(vec![format!("line 1: the columns must be {columns}")]);
    }
    let mut problems = Vec::new();
    let mut edits: BTreeMap<String, StoryEdit> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut levels: BTreeMap<&str, u32> = BTreeMap::new();
    for (line, new) in lines {
        let mut wrong = |reason: String| problems.push(format!("line {line}: {reason}"));
        if new.len() != COLUMNS.len() {
            let (is, must) = (new.len(), COLUMNS.len());
            wrong(format!("there are {is} fields and not {must}"));
            continue;
        }
        let row = rows.iter().find(|row| {
            let at = row.at.as_ref().map_or("", |at| at.name.as_str());
            row.story == new[0] && at == new[5]
        });
        let (Some(row), Some(story)) = (row, stories.get(new[0].as_str())) else {
            wrong(format!(
                "there is no reward {:?} of a quest {:?}",
                new[5], new[0]
            ));
            continue;
        };
        if !seen.insert((new[0].clone(), new[5].clone())) {
            wrong("this reward is there twice".into());
            continue;
        }
        let old = fields(row);
        for column in [1, 2, 3] {
            if new[column] != old[column] {
                let name = COLUMNS[column];
                wrong(format!(
                    "the {name} cannot be changed here: it is {:?}",
                    old[column]
                ));
            }
        }
        // All rows of a quest have it: the one that differs is the new one.
        match new[4].parse::<u32>() {
            Err(_) => wrong(format!("the level {:?} is not a number from 0 on", new[4])),
            Ok(level) if level != row.level => {
                let known = *levels.entry(&row.story).or_insert(level);
                if known != level {
                    wrong(format!("the quest has the levels {known} and {level}"));
                }
            }
            Ok(_) => {}
        }
        let mut cells = vec![("gold", &row.gold, new[6].clone())];
        cells.push(("experience", &row.experience, new[7].clone()));
        let items: Vec<&str> = new[8].split(ITEMS.trim()).map(str::trim).collect();
        let items: Vec<&str> = items.into_iter().filter(|item| !item.is_empty()).collect();
        let pairs = items
            .iter()
            .map(|item| item.split_once('*').unwrap_or((item, "")));
        let keys: Vec<&str> = pairs.clone().map(|(key, _)| key.trim()).collect();
        if keys
            != row
                .items
                .iter()
                .map(|item| item.item.as_str())
                .collect::<Vec<_>>()
        {
            let is = &old[8];
            wrong(format!(
                "only the counts of items can be changed here: there are {is:?}"
            ));
        } else {
            let counts = pairs.zip(&row.items);
            cells.extend(
                counts
                    .map(|((_, count), item)| (item.name.as_str(), &item.count, count.to_owned())),
            );
        }
        for (what, old, new) in cells {
            let new = new.trim();
            if new == old.text {
                continue;
            }
            let Some(edit) = old.edit else {
                let is = &old.text;
                wrong(format!(
                    "{what} cannot be changed here: no plain number gives {is:?}"
                ));
                continue;
            };
            let Ok(number) = new.parse::<i64>() else {
                wrong(format!("{what}: {new:?} is not a whole number"));
                continue;
            };
            let changes = edits.entry(row.story.clone()).or_default();
            // A piece can put the same number into several places.
            if changes.changed.iter().any(|node| {
                let now = node.kind.slot(edit.1).map(|slot| slot.holds);
                node.id == edit.0
                    && now.as_ref()
                        != story
                            .node(edit.0)
                            .and_then(|n| n.kind.slot(edit.1))
                            .map(|s| s.holds)
                            .as_ref()
                    && now != Some(Held::Number(number))
            }) {
                wrong(format!(
                    "{what}: another line changes the same number differently"
                ));
            } else if let Err(reason) = write(changes, story, edit, number) {
                wrong(format!("{what}: {reason}"));
            }
        }
    }
    for (key, level) in levels {
        let quest = stories.get(key).and_then(|story| set_level(story, level));
        edits.entry(key.to_owned()).or_default().quest = quest;
    }
    if problems.is_empty() {
        Ok(edits)
    } else {
        Err(problems)
    }
}

type Records = Vec<(usize, Vec<String>)>;

/// The lines of a table with their numbers. Fields are separated by commas or,
/// as some spreadsheets write them, semicolons.
fn records(text: &str) -> Result<Records, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head = text.lines().next().unwrap_or_default();
    let separator = if head.contains(';') { ';' } else { ',' };
    let mut records = Vec::new();
    let (mut fields, mut field) = (Vec::new(), String::new());
    let (mut line, mut begun, mut is_quoted) = (1, 1, false);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if is_quoted && letters.peek() == Some(&'"') => {
                letters.next();
                field.push('"');
            }
            '"' => is_quoted = !is_quoted,
            '\r' if !is_quoted => {}
            '\n' if !is_quoted => {
                fields.push(std::mem::take(&mut field));
                records.push((begun, std::mem::take(&mut fields)));
                line += 1;
                begun = line;
            }
            letter if letter == separator && !is_quoted => fields.push(std::mem::take(&mut field)),
            letter => {
                line += usize::from(letter == '\n');
                field.push(letter);
            }
        }
    }
    if is_quoted {
        return Err(format!("line {begun}: a \" has no other half"));
    }
    if !field.is_empty() || !fields.is_empty() {
        fields.push(field);
        records.push((begun, fields));
    }
    // An empty line has one empty field.
    records.retain(|(_, fields)| fields.iter().any(|field| !field.is_empty()));
    Ok(records)
}
