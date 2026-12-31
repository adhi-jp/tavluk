//! Changes in the text of a TOML file. The parser says where something stands,
//! and only that place is exchanged: all the rest stays as the user wrote it.
//! Every text here has `\n` as its line end and no byte order mark.

use crate::settings::invalid;
use std::{collections::BTreeSet, ops::Range};
use toml_edit::{ArrayOfTables, Document, InlineTable, Item, Key, Table, Value};

/// The order in the template.
const SECTIONS: [&str; 10] = [
    "app",
    "terminal",
    "new_tab",
    "profiles",
    "keys",
    "links",
    "update",
    "agents",
    "notifications",
    "notifications.ai",
];

#[derive(Clone, Copy)]
enum Node<'a> {
    Table(&'a Table),
    Inline(&'a InlineTable),
    Tables(&'a ArrayOfTables),
    Value(&'a Value),
}

impl<'a> From<&'a Value> for Node<'a> {
    fn from(value: &'a Value) -> Self {
        match value {
            Value::InlineTable(table) => Self::Inline(table),
            value => Self::Value(value),
        }
    }
}

impl<'a> Node<'a> {
    fn item(item: &'a Item) -> Option<Self> {
        Some(match item {
            Item::None => return None,
            Item::Value(value) => value.into(),
            Item::Table(table) => Self::Table(table),
            Item::ArrayOfTables(tables) => Self::Tables(tables),
        })
    }

    /// `name` is an index in a list.
    fn get(self, name: &str) -> Option<Self> {
        match self {
            Self::Table(table) => table.get(name).and_then(Self::item),
            Self::Inline(table) => table.get(name).map(Self::from),
            Self::Tables(tables) => tables.get(name.parse().ok()?).map(Self::Table),
            Self::Value(value) => value.as_array()?.get(name.parse().ok()?).map(Self::from),
        }
    }

    /// Whether this table only exists as a part of the keys in another one.
    fn is_dotted(self) -> bool {
        match self {
            Self::Table(table) => table.is_dotted(),
            Self::Inline(table) => table.is_dotted(),
            _ => false,
        }
    }

    fn entries(self) -> Vec<Entry<'a>> {
        let values = match self {
            Self::Table(table) => table.get_values(),
            Self::Inline(table) => table.get_values(),
            _ => vec![],
        };
        let mut entries: Vec<_> = values
            .into_iter()
            .map(|(keys, value)| Entry {
                keys,
                value: value.span().unwrap(),
            })
            .collect();
        entries.sort_by_key(|entry| entry.value.start);
        entries
    }
}

struct Entry<'a> {
    keys: Vec<&'a Key>,
    value: Range<usize>,
}

impl Entry<'_> {
    fn below(&self, path: &[&str]) -> bool {
        self.keys.len() > path.len()
            && self
                .keys
                .iter()
                .zip(path)
                .all(|(key, name)| key.get() == *name)
    }

    fn key(&self) -> usize {
        self.keys.last().unwrap().span().unwrap().start
    }
}

struct Place<'a> {
    /// The table in which the text of the entry stands, and how many names lead to it.
    host: (Node<'a>, usize),
    /// The last part of the path that is there, and how many names lead to it.
    node: Node<'a>,
    found: usize,
}

fn parse(text: &str) -> Result<Document<&str>, String> {
    Document::parse(text).map_err(|e| invalid(e.message()))
}

fn locate<'a>(doc: &'a Document<&str>, path: &[&str]) -> Result<Place<'a>, String> {
    let mut node = Node::Table(doc.as_table());
    let mut host = (node, 0);
    for (depth, name) in path.iter().enumerate() {
        let profile = path[0] == "profiles" && depth == 1;
        if !profile && !matches!(node, Node::Table(_) | Node::Inline(_)) {
            return Err(invalid(&path[..depth].join(".")));
        }
        let Some(next) = node.get(name) else {
            return Ok(Place {
                host,
                node,
                found: depth,
            });
        };
        node = next;
        if !node.is_dotted() && depth + 1 < path.len() {
            host = (node, depth + 1);
        }
    }
    Ok(Place {
        host,
        node,
        found: path.len(),
    })
}

fn value_at(place: &Place, path: &[&str]) -> Result<Range<usize>, String> {
    match place.node {
        Node::Value(value) => value.span(),
        Node::Inline(table) if !table.is_dotted() => table.span(),
        _ => None,
    }
    .ok_or_else(|| invalid(&path.join(".")))
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |end| end + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |end| at + end + 1)
}

fn add_line(text: &str, at: usize, line: &str) -> String {
    let (before, after) = text.split_at(at);
    let end = if before.is_empty() || before.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{before}{end}{line}\n{after}")
}

/// Gives the entry this value, in the form in which it or its table stands there.
pub fn put(text: &str, path: &[&str], value: &str) -> Result<String, String> {
    let doc = parse(text)?;
    let place = locate(&doc, path)?;
    if place.found == path.len() {
        let old = value_at(&place, path)?;
        return Ok(format!("{}{value}{}", &text[..old.start], &text[old.end..]));
    }
    let rest = &path[place.found..];
    let (host, depth) = place.host;
    let entries = host.entries();
    let parent = &path[depth..place.found];
    let last = entries.iter().rposition(|entry| entry.below(parent));
    match (host, place.node) {
        (Node::Inline(table), node) => {
            let mut list = List::new(text, table.span().unwrap(), &entries);
            let new = if node.is_dotted() {
                let first = entries.iter().position(|e| e.below(parent)).unwrap();
                let prefix = list.items[first].body.as_str();
                let end = entries[first].keys[parent.len()].span().unwrap().start;
                let prefix = &prefix[..end - list.items[first].start];
                format!("{prefix}{} = {value}", rest.join("."))
            } else {
                let (name, inner) = rest.split_first().unwrap();
                match inner {
                    [] => format!("{name} = {value}"),
                    inner => format!("{name} = {{ {} = {value} }}", inner.join(".")),
                }
            };
            let after = last.map_or(0, |last| last + 1);
            let mut order: Vec<_> = (0..entries.len()).map(Slot::Old).collect();
            order.insert(after, Slot::New(new));
            Ok(list.arrange(text, &order, " "))
        }
        (_, node) if node.is_dotted() => {
            let first = entries.iter().find(|e| e.below(parent)).unwrap();
            let next = first.keys[parent.len()].span().unwrap().start;
            let prefix = &text[line_start(text, first.key())..next];
            let line = format!("{prefix}{} = {value}", rest.join("."));
            Ok(add_line(
                text,
                line_end(text, entries[last.unwrap()].value.end),
                &line,
            ))
        }
        (_, Node::Table(table)) if rest.len() == 1 && !table.is_implicit() => {
            let line = format!("{} = {value}", rest[0]);
            let Some(last) = last else {
                let header = table.span().unwrap().end;
                return Ok(add_line(text, line_end(text, header), &line));
            };
            let start = line_start(text, entries[last].key());
            let indent = text[start..].len() - text[start..].trim_start_matches([' ', '\t']).len();
            let line = format!("{}{line}", &text[start..start + indent]);
            Ok(add_line(
                text,
                line_end(text, entries[last].value.end),
                &line,
            ))
        }
        _ => {
            let (name, section) = path.split_last().unwrap();
            let section = section.join(".");
            let block = format!("[{section}]\n{name} = {value}\n");
            Ok(add_section(text, &doc, &section, block))
        }
    }
}

/// Removes the entry with its line, or from its inline table.
pub fn take(text: &str, path: &[&str]) -> Result<String, String> {
    let doc = parse(text)?;
    let place = locate(&doc, path)?;
    if place.found < path.len() {
        return Ok(text.into());
    }
    let value = value_at(&place, path)?;
    let host = place.host.0;
    let entries = host.entries();
    let index = entries.iter().position(|e| e.value == value).unwrap();
    // Clearing artwork leaves the user's comments in place, including those
    // between inline entries. Remove only the key/value and one separator.
    if matches!(path, ["profiles", _, "icon"])
        && (matches!(host, Node::Inline(_))
            || is_comment(&text[value.end..line_end(text, value.end)]))
    {
        let start = entries[index].key();
        let mut result = text.to_owned();
        let separator = if let Node::Inline(table) = host {
            let end = entries
                .get(index + 1)
                .map_or_else(|| table.span().unwrap().end, Entry::key);
            comma(text, value.end, end).or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|i| comma(text, entries[i].value.end, start))
            })
        } else {
            None
        };
        if let Some(at) = separator.filter(|at| *at >= value.end) {
            result.remove(at);
        }
        result.replace_range(start..value.end, "");
        if let Some(at) = separator.filter(|at| *at < start) {
            result.remove(at);
        }
        return Ok(result);
    }
    if let Node::Inline(table) = host {
        let order: Vec<_> = (0..entries.len())
            .filter(|&i| i != index)
            .map(Slot::Old)
            .collect();
        let mut list = List::new(text, table.span().unwrap(), &entries);
        return Ok(list.arrange(text, &order, " "));
    }
    let start = line_start(text, entries[index].key());
    Ok(format!(
        "{}{}",
        &text[..start],
        &text[line_end(text, value.end)..]
    ))
}

pub enum Slot<T> {
    Old(usize),
    New(T),
}

pub type Fields = Vec<(&'static str, String)>;

/// Puts the profiles into this order. An old one that is not in it goes away
/// with the comments directly before it.
pub fn arrange(text: &str, order: &[Slot<Fields>]) -> Result<String, String> {
    let doc = parse(text)?;
    let block = |fields: &Fields| {
        let lines = fields
            .iter()
            .map(|(name, value)| format!("{name} = {value}\n"));
        format!("[[profiles]]\n{}", lines.collect::<String>())
    };
    match Node::Table(doc.as_table()).get("profiles") {
        None => {
            let blocks: Vec<_> = order
                .iter()
                .filter_map(|slot| match slot {
                    Slot::Old(_) => None,
                    Slot::New(fields) => Some(block(fields)),
                })
                .collect();
            if blocks.is_empty() {
                return Ok(text.into());
            }
            Ok(add_section(text, &doc, "profiles", blocks.join("\n")))
        }
        Some(Node::Tables(tables)) => {
            if order.len() == tables.len() && is_same(order) {
                return Ok(text.into());
            }
            let order: Vec<_> = order
                .iter()
                .map(|slot| match slot {
                    Slot::Old(index) => Slot::Old(*index),
                    Slot::New(fields) => Slot::New(block(fields)),
                })
                .collect();
            Ok(arrange_blocks(chunks(text, &doc), &order))
        }
        Some(Node::Value(Value::Array(array))) => {
            if order.len() == array.len() && is_same(order) {
                return Ok(text.into());
            }
            let entries: Vec<_> = array
                .iter()
                .map(|value| Entry {
                    keys: vec![],
                    value: value.span().unwrap(),
                })
                .collect();
            let order: Vec<_> = order
                .iter()
                .map(|slot| match slot {
                    Slot::Old(index) => Slot::Old(*index),
                    Slot::New(fields) => {
                        let fields: Vec<_> = fields
                            .iter()
                            .map(|(name, value)| format!("{name} = {value}"))
                            .collect();
                        Slot::New(format!("{{ {} }}", fields.join(", ")))
                    }
                })
                .collect();
            Ok(List::new(text, array.span().unwrap(), &entries).arrange(text, &order, ""))
        }
        Some(_) => Err(invalid("profiles")),
    }
}

fn is_same<T>(order: &[Slot<T>]) -> bool {
    order
        .iter()
        .enumerate()
        .all(|(index, slot)| matches!(slot, Slot::Old(old) if *old == index))
}

/// A header with everything that belongs to it, and what separates it from the next one.
#[derive(Default)]
struct Chunk {
    text: String,
    gap: String,
    path: String,
    profile: Option<usize>,
}

struct Header {
    span: Range<usize>,
    path: String,
    profile: Option<usize>,
}

fn collect(
    table: &Table,
    path: Option<&str>,
    profile: Option<usize>,
    headers: &mut Vec<Header>,
    ends: &mut Vec<usize>,
) {
    ends.extend(
        table
            .get_values()
            .iter()
            .map(|(_, value)| value.span().unwrap().end),
    );
    for (name, item) in table {
        let path = path.map_or_else(|| name.to_owned(), |path| format!("{path}.{name}"));
        let mut add = |table: &Table, profile| {
            if !table.is_dotted() && !table.is_implicit() {
                headers.push(Header {
                    span: table.span().unwrap(),
                    path: path.clone(),
                    profile,
                });
            }
            collect(table, Some(&path), profile, headers, ends);
        };
        match item {
            Item::Table(table) => add(table, profile),
            Item::ArrayOfTables(tables) => {
                for (index, table) in tables.iter().enumerate() {
                    add(
                        table,
                        if path == "profiles" {
                            Some(index)
                        } else {
                            profile
                        },
                    );
                }
            }
            _ => (),
        }
    }
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

fn chunks(text: &str, doc: &Document<&str>) -> Vec<Chunk> {
    let mut headers = vec![];
    let mut ends = vec![];
    collect(doc.as_table(), None, None, &mut headers, &mut ends);
    headers.sort_by_key(|header| header.span.start);
    // Where the lines of a header with its values end. A line inside a value can look like a comment.
    let content_end = |from: usize, to: usize| {
        let last = ends.iter().filter(|&&end| from < end && end <= to).max();
        last.map_or(from, |&end| line_end(text, end))
    };
    let mut starts = vec![];
    let mut previous = 0;
    let mut in_profiles = false;
    for header in &headers {
        let least = content_end(previous, header.span.start);
        let mut start = line_start(text, header.span.start);
        while start > least {
            let before = line_start(text, start - 1);
            if before < least || !is_comment(&text[before..start]) {
                break;
            }
            start = before;
        }
        if start == least && !(in_profiles && header.profile.is_some()) {
            // Without a free line, they can just as well be examples of the section above.
            start = line_start(text, header.span.start);
        }
        in_profiles = header.profile.is_some();
        starts.push(start);
        previous = line_end(text, header.span.end);
    }
    let mut list = vec![Chunk::default()];
    list[0].text = text[..starts.first().copied().unwrap_or(text.len())].into();
    for (index, header) in headers.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(text.len());
        let mut chunk = Chunk {
            text: text[starts[index]..end].into(),
            path: header.path.clone(),
            profile: header.profile,
            ..Chunk::default()
        };
        if chunk.profile.is_some() {
            // Comments that stand apart behind a profile are not a part of it.
            let mut own = content_end(line_end(text, header.span.end), end);
            while own < end && is_comment(&text[own..line_end(text, own)]) {
                own = line_end(text, own);
            }
            chunk.text = text[starts[index]..own].into();
            chunk.gap = text[own..end].into();
        }
        list.push(chunk);
    }
    for chunk in &mut list {
        if chunk.profile.is_none() {
            let end = match chunk.text.trim_end().len() {
                0 => 0,
                lines => line_end(&chunk.text, lines),
            };
            chunk.gap = chunk.text.split_off(end);
        }
    }
    let last = list.last_mut().unwrap();
    let end = if last.gap.is_empty() {
        &mut last.text
    } else {
        &mut last.gap
    };
    if !end.is_empty() && !end.ends_with('\n') {
        end.push('\n');
    }
    list
}

fn join(chunks: &[Chunk]) -> String {
    chunks
        .iter()
        .flat_map(|chunk| [chunk.text.as_str(), chunk.gap.as_str()])
        .collect()
}

/// Writes a block behind these chunks. A free line keeps the comments before it from
/// becoming a part of it.
fn append(chunks: &mut Vec<Chunk>, text: String, last: bool) {
    let before = chunks.last_mut().unwrap();
    if before.gap.contains('#') {
        if !before.gap.ends_with("\n\n") {
            before.gap.push('\n');
        }
    } else if before.gap.is_empty() && !before.text.is_empty() {
        before.gap = "\n".into();
    }
    chunks.push(Chunk {
        text,
        gap: if last { "" } else { "\n" }.into(),
        ..Chunk::default()
    });
}

fn add_section(text: &str, doc: &Document<&str>, name: &str, block: String) -> String {
    let mut list = chunks(text, doc);
    let order = SECTIONS.iter().position(|section| *section == name);
    let at = SECTIONS[..order.unwrap_or(0)]
        .iter()
        .rev()
        .find_map(|section| {
            list.iter().rposition(|chunk| {
                let below = chunk.path.strip_prefix(section);
                below.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
        })
        .unwrap_or(list.len() - 1);
    let after = list.split_off(at + 1);
    append(&mut list, block, after.is_empty());
    list.extend(after);
    join(&list)
}

fn arrange_blocks(list: Vec<Chunk>, order: &[Slot<String>]) -> String {
    let count = list.iter().filter_map(|chunk| chunk.profile).max().unwrap() + 1;
    // A profile can have tables of its own, even behind another section.
    let mut blocks = vec![(String::new(), String::new()); count];
    for chunk in &list {
        if let Some(index) = chunk.profile {
            let (text, gap) = &mut blocks[index];
            text.push_str(gap);
            text.push_str(&chunk.text);
            gap.clone_from(&chunk.gap);
        }
    }
    let first = order.iter().position(|slot| matches!(slot, Slot::Old(_)));
    let (head, rest) = order.split_at(first.unwrap_or(order.len()));
    let kept: BTreeSet<_> = rest
        .iter()
        .filter_map(|slot| match slot {
            Slot::Old(index) => Some(*index),
            Slot::New(_) => None,
        })
        .collect();
    let mut rest = rest.iter().peekable();
    let mut head = Some(head);
    let mut done = BTreeSet::new();
    let mut out: Vec<Chunk> = vec![];
    let total = list.len();
    for (position, chunk) in list.into_iter().enumerate() {
        let last = position + 1 == total;
        let Some(index) = chunk.profile else {
            out.push(chunk);
            continue;
        };
        if !done.insert(index) {
            continue;
        }
        let gap = std::mem::take(&mut blocks[index].1);
        let keeps = kept.contains(&index);
        if keeps || kept.is_empty() {
            for slot in head.take().unwrap_or_default() {
                if let Slot::New(text) = slot {
                    append(&mut out, text.clone(), false);
                }
            }
        }
        if !keeps {
            let before = out.last_mut().unwrap();
            before.gap = merge(&before.gap, &gap, last);
            if before.text.is_empty() {
                before.gap = before.gap.trim_start_matches('\n').into();
            }
            continue;
        }
        if let Some(Slot::Old(next)) = rest.next() {
            out.push(Chunk {
                text: std::mem::take(&mut blocks[*next].0),
                gap,
                ..Chunk::default()
            });
        }
        while let Some(Slot::New(text)) = rest.next_if(|slot| matches!(slot, Slot::New(_))) {
            append(&mut out, text.clone(), last);
        }
    }
    join(&out)
}

/// What stays between two chunks when the one between them goes.
fn merge(before: &str, after: &str, last: bool) -> String {
    let free = before == "\n" || before.ends_with("\n\n");
    let after = if free {
        after.strip_prefix('\n').unwrap_or(after)
    } else {
        after
    };
    let all = format!("{before}{after}");
    if !last {
        all
    } else if all.contains('#') {
        format!("{}\n", all.trim_end())
    } else {
        String::new()
    }
}

/// What stands between the brackets of an array or an inline table.
struct List {
    span: Range<usize>,
    /// A comment behind the opening bracket.
    open: String,
    items: Vec<Piece>,
    comma: bool,
    close: String,
}

struct Piece {
    /// Where `body` starts in the text.
    start: usize,
    space: String,
    /// Comments directly before the entry.
    lead: String,
    body: String,
    /// A comment behind it in the same line.
    tail: String,
}

/// Splits off a comment in the rest of the line.
fn same_line(gap: &str) -> (&str, &str) {
    let end = gap.find('\n').unwrap_or(gap.len());
    if is_comment(&gap[..end]) {
        gap.split_at(end)
    } else {
        ("", gap)
    }
}

/// The position of the comma that follows, not counting the ones in comments.
fn comma(text: &str, from: usize, to: usize) -> Option<usize> {
    let mut comment = false;
    text[from..to].char_indices().find_map(|(at, c)| {
        match c {
            '#' => comment = true,
            '\n' => comment = false,
            ',' if !comment => return Some(from + at),
            _ => (),
        }
        None
    })
}

/// The length of the free space and the comments at the start.
fn blank(text: &str) -> usize {
    let mut at = 0;
    loop {
        at += text[at..].len() - text[at..].trim_start().len();
        if !text[at..].starts_with('#') {
            return at;
        }
        at = line_end(text, at);
    }
}

impl List {
    fn new(text: &str, span: Range<usize>, entries: &[Entry]) -> Self {
        let end = span.end - 1;
        let (open, _) = same_line(&text[span.start + 1..end]);
        let mut list = Self {
            open: open.into(),
            items: vec![],
            comma: false,
            close: String::new(),
            span: span.clone(),
        };
        let mut at = span.start + 1 + open.len();
        for entry in entries {
            let start = at + blank(&text[at..end]);
            let gap = &text[at..start];
            let mut lead = gap.len();
            loop {
                let line = line_start(gap, lead);
                if line == 0 || !is_comment(&gap[line_start(gap, line - 1)..line]) {
                    break;
                }
                let before = line_start(gap, line - 1);
                lead = before + gap[before..].find('#').unwrap();
            }
            let comma = comma(text, entry.value.end, end);
            let body = comma.unwrap_or(entry.value.end);
            at = comma.map_or(body, |comma| comma + 1);
            let (tail, _) = same_line(&text[at..end]);
            at += tail.len();
            list.comma = comma.is_some();
            list.items.push(Piece {
                start,
                space: gap[..lead].into(),
                lead: gap[lead..].into(),
                body: text[start..body].into(),
                tail: tail.into(),
            });
        }
        list.close = text[at..end].into();
        list
    }

    fn arrange(&mut self, text: &str, order: &[Slot<String>], pad: &str) -> String {
        let plain = |space: &str| match space.rfind('\n') {
            Some(line) => space[line..].to_owned(),
            None => space.to_owned(),
        };
        let mut first = self.items.first().map_or(pad.into(), |p| plain(&p.space));
        let between = match self.items.get(1) {
            Some(piece) => plain(&piece.space),
            None if first.contains('\n') => first.clone(),
            None => " ".into(),
        };
        if self.items.is_empty() {
            if self.close.contains('#') {
                first = std::mem::take(&mut self.close);
            } else {
                self.close = pad.into();
            }
        }
        let kept: BTreeSet<_> = order
            .iter()
            .filter_map(|slot| match slot {
                Slot::Old(index) => Some(*index),
                Slot::New(_) => None,
            })
            .collect();
        let mut slots = kept.iter();
        // Comments that stand apart stay when an entry goes.
        let mut gone = (0..self.items.len())
            .filter(|index| !kept.contains(index))
            .map(|index| (index, self.items[index].space.trim_end()))
            .filter(|(_, space)| !space.is_empty())
            .peekable();
        let mut inner = std::mem::take(&mut self.open);
        let mut comment = !inner.is_empty();
        for (position, slot) in order.iter().enumerate() {
            let usual = if position == 0 { &first } else { &between };
            let (space, lead, body, tail) = match slot {
                Slot::Old(index) => {
                    let place = *slots.next().unwrap();
                    while let Some((_, apart)) = gone.next_if(|(index, _)| *index < place) {
                        inner += apart;
                        comment = true;
                    }
                    let own = &self.items[place].space;
                    let moved = (place == 0) != (position == 0);
                    let space = if moved && !own.contains('#') {
                        usual
                    } else {
                        own
                    };
                    let piece = &self.items[*index];
                    (space, &*piece.lead, &*piece.body, &*piece.tail)
                }
                Slot::New(body) => (usual, "", body.as_str(), ""),
            };
            if comment && !space.contains('\n') {
                inner.push('\n');
            }
            inner = inner + space + lead + body;
            if position + 1 < order.len() || self.comma {
                inner.push(',');
            }
            inner += tail;
            comment = !tail.is_empty();
        }
        for (_, apart) in gone {
            inner += apart;
            comment = true;
        }
        if comment && !self.close.contains('\n') {
            inner.push('\n');
        }
        format!(
            "{}{inner}{}{}",
            &text[..=self.span.start],
            self.close,
            &text[self.span.end - 1..]
        )
    }
}
