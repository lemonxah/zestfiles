use super::{Config, merge, read};
use crate::{Error, Result};
use toml::{Table, Value};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, TableLike};

pub fn update(text: &str, base: Option<&Config>, config: &Config) -> Result<(String, Config)> {
    let raw: Table = toml::from_str(text).map_err(|error| {
        Error::Invalid(read::describe_syntax(text, error.span(), error.message()))
    })?;
    let mut document: DocumentMut = text.parse().map_err(|error: toml_edit::TomlError| {
        Error::Invalid(read::describe_syntax(text, error.span(), error.message()))
    })?;
    let mut wanted = table(&normal(config))?;
    let current = table(&read::config(raw.clone()).0)?;
    if let Some(base) = base {
        wanted = merge::tables(&table(&normal(base))?, &wanted, &current);
    }
    let stored = read::config(wanted.clone()).0;
    if wanted == current {
        return Ok((text.to_string(), stored));
    }
    keep_header(&mut document);
    let raw = Value::Table(raw);
    let defaults = table(&Config::default())?;
    for (key, wanted) in &wanted {
        let current = current.get(key);
        if current == Some(wanted) {
            continue;
        }
        let present = document.get(key).is_some_and(|item| match wanted {
            Value::Table(_) => item.is_table_like(),
            _ => item.is_array_of_tables() || item.as_array().is_some_and(|list| !list.is_empty()),
        });
        let update = |document: &mut DocumentMut| {
            change(
                document.as_table_mut(),
                key,
                &Change {
                    path: key,
                    raw: raw.get(key),
                    current,
                    wanted: Some(wanted),
                    default: defaults.get(key),
                },
            );
        };
        if present {
            update(&mut document);
        } else {
            add_at_end(&mut document, key, |document| {
                let item = match wanted {
                    Value::Table(_) => Item::Table(toml_edit::Table::new()),
                    _ => Item::ArrayOfTables(ArrayOfTables::new()),
                };
                document.insert(key, item);
                update(document);
            });
        }
    }
    Ok((document.to_string(), stored))
}

fn normal(config: &Config) -> Config {
    let mut config = config.clone();
    config.normalise();
    config
}

pub fn example(config: &Config) -> Result<String> {
    let mut document = DocumentMut::new();
    for (key, group) in table(config)? {
        let Value::Table(group) = group else {
            continue;
        };
        let mut section = toml_edit::Table::new();
        for (key, value) in group {
            let value = match &value {
                Value::Array(values) if values.iter().any(Value::is_table) => {
                    lines(values.iter().map(build).collect())
                }
                value => build(value),
            };
            section.insert(&key, Item::Value(value));
        }
        document.insert(&key, Item::Table(section));
    }
    Ok(document.to_string())
}

fn table(config: &Config) -> Result<Table> {
    let mut table = Table::try_from(config)
        .map_err(|error| Error::Invalid(format!("The settings cannot be stored: {error}")))?;
    for (_, value) in table.iter_mut() {
        tidy(value);
    }
    Ok(table)
}

fn tidy(value: &mut Value) {
    match value {
        Value::Float(number) => {
            let short: f64 = (*number as f32).to_string().parse().unwrap_or(*number);
            *value = if short.fract() == 0.0 && short.abs() < 1e9 {
                Value::Integer(short as i64)
            } else {
                Value::Float(short)
            };
        }
        Value::Array(values) => values.iter_mut().for_each(tidy),
        Value::Table(table) => table.iter_mut().for_each(|(_, value)| tidy(value)),
        _ => {}
    }
}

fn build(value: &Value) -> toml_edit::Value {
    match value {
        Value::String(text) => text.as_str().into(),
        Value::Integer(number) => (*number).into(),
        Value::Float(number) => (*number).into(),
        Value::Boolean(flag) => (*flag).into(),
        Value::Datetime(time) => time.to_string().into(),
        Value::Array(values) => values.iter().map(build).collect::<Array>().into(),
        Value::Table(table) => table
            .iter()
            .map(|(key, value)| (key.as_str(), build(value)))
            .collect::<InlineTable>()
            .into(),
    }
}

fn lines(values: Vec<toml_edit::Value>) -> toml_edit::Value {
    let mut array = Array::new();
    for value in values {
        array.push_formatted(value.decorated("\n    ", ""));
    }
    array.set_trailing("\n");
    array.set_trailing_comma(true);
    array.into()
}

struct Change<'a> {
    path: &'a str,
    raw: Option<&'a Value>,
    current: Option<&'a Value>,
    wanted: Option<&'a Value>,
    default: Option<&'a Value>,
}

fn change(place: &mut dyn TableLike, key: &str, change: &Change) {
    if change.current == change.wanted {
        return;
    }
    let Some(wanted) = change.wanted else {
        place.remove(key);
        return;
    };
    match (wanted, place.get_mut(key)) {
        (Value::Table(wanted), Some(item)) if item.is_table_like() => {
            if let (Some(Value::Table(current)), Some(table)) =
                (change.current, item.as_table_like_mut())
            {
                change_table(
                    table,
                    change.path,
                    change.raw,
                    current,
                    wanted,
                    change.default,
                );
                return;
            }
        }
        (Value::Array(wanted), Some(item)) => {
            let raw = match change.raw {
                Some(Value::Array(raw)) => raw.as_slice(),
                _ => &[],
            };
            if let Some(tables) = item.as_array_of_tables_mut() {
                change_tables(tables, change.path, raw, wanted);
                if tables.is_empty() {
                    if change.path == "tags" {
                        place.insert(key, Item::Value(Array::new().into()));
                    } else {
                        place.remove(key);
                    }
                }
                return;
            }
            if let Some(array) = item.as_array_mut() {
                change_array(array, change.path, raw, wanted);
                if array.is_empty() && matches!(change.path, "servers" | "actions") {
                    place.remove(key);
                }
                return;
            }
        }
        _ => {}
    }
    let value = match (wanted, change.default) {
        (Value::Table(wanted), Some(Value::Table(default))) => {
            Value::Table(differences(wanted, default))
        }
        _ => wanted.clone(),
    };
    replace(place, key, build(&value));
}

fn change_table(
    place: &mut dyn TableLike,
    path: &str,
    raw: Option<&Value>,
    current: &Table,
    wanted: &Table,
    default: Option<&Value>,
) {
    let removed = current.keys().filter(|key| !wanted.contains_key(*key));
    for key in wanted.keys().chain(removed) {
        change(
            place,
            key,
            &Change {
                path: &format!("{path}.{key}"),
                raw: raw.and_then(|raw| raw.get(key)),
                current: current.get(key),
                wanted: wanted.get(key),
                default: default.and_then(|default| default.get(key)),
            },
        );
    }
}

fn differences(wanted: &Table, default: &Table) -> Table {
    wanted
        .iter()
        .filter(|(key, value)| default.get(*key) != Some(*value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn replace(place: &mut dyn TableLike, key: &str, mut value: toml_edit::Value) {
    let mut above = String::new();
    match place.get(key) {
        Some(Item::Value(old)) => {
            if let (true, Some(number)) = (old.is_float(), value.as_integer()) {
                value = (number as f64).into();
            }
            *value.decor_mut() = old.decor().clone();
        }
        Some(Item::Table(old)) => {
            above = comment(old.decor().prefix());
        }
        _ => {}
    }
    match place.get_mut(key) {
        Some(item) => *item = Item::Value(value),
        None => {
            if let Some((_, Item::Value(last))) = place.iter_mut().last()
                && last
                    .decor()
                    .suffix()
                    .and_then(|space| space.as_str())
                    .is_some_and(|space| !space.contains(['#', '\n']))
            {
                last.decor_mut().set_suffix("");
            }
            place.insert(key, Item::Value(value));
        }
    }
    if let (false, Some(mut key)) = (above.is_empty(), place.key_mut(key)) {
        key.leaf_decor_mut().set_prefix(above);
    }
}

fn item_default(path: &str) -> Table {
    let value = match path {
        "servers" => Table::try_from(crate::network::Server::default()),
        "actions" => Table::try_from(crate::actions::Action::default()),
        _ => return Table::new(),
    };
    let mut table = value.unwrap_or_default();
    for key in ["name", "uri", "command"] {
        table.remove(key);
    }
    table
}

fn pair(path: &str, known: &[Option<Value>], wanted: &[Value]) -> Vec<Option<usize>> {
    let mut used: Vec<bool> = known.iter().map(Option::is_none).collect();
    let mut pairs = vec![None; wanted.len()];
    let mut assign = |same: &dyn Fn(usize, &Value, usize, &Value) -> bool| {
        for (index, wanted) in wanted.iter().enumerate() {
            if pairs[index].is_some() {
                continue;
            }
            let found = known.iter().enumerate().position(|(old, known)| {
                !used[old]
                    && known
                        .as_ref()
                        .is_some_and(|known| same(old, known, index, wanted))
            });
            if let Some(old) = found {
                used[old] = true;
                pairs[index] = Some(old);
            }
        }
    };
    let shares = |key: &'static str| {
        move |_: usize, known: &Value, _: usize, wanted: &Value| {
            known.get(key).is_some() && known.get(key) == wanted.get(key)
        }
    };
    assign(&|_, known, _, wanted| known == wanted);
    match path {
        "view.columns" | "view.trash-columns" => assign(&shares("column")),
        "servers" => {
            assign(&shares("name"));
            assign(&shares("uri"));
        }
        "actions" => {
            assign(&shares("name"));
            assign(&shares("command"));
        }
        "tags" => assign(&shares("name")),
        _ => {}
    }
    if matches!(path, "servers" | "actions" | "tags") && known.len() == wanted.len() {
        assign(&|old, _, index, _| old == index);
    }
    pairs
}

fn known_items(path: &str, raw: &[Value]) -> Vec<Option<Value>> {
    let mut known = read::known_items(path, raw.to_vec());
    known.iter_mut().flatten().for_each(tidy);
    known
}

fn change_item(
    place: &mut dyn TableLike,
    path: &str,
    raw: Option<&Value>,
    current: Option<&Value>,
    wanted: &Value,
) {
    if let (Some(Value::Table(current)), Value::Table(wanted)) = (current, wanted) {
        change_table(place, path, raw, current, wanted, None);
    }
}

fn change_tables(tables: &mut ArrayOfTables, path: &str, raw: &[Value], wanted: &[Value]) {
    let known = known_items(path, raw);
    let pairs = pair(path, &known, wanted);
    let old: Vec<toml_edit::Table> = tables.iter().cloned().collect();
    let default = item_default(path);

    let mut list = Vec::new();
    for (wanted, pair) in wanted.iter().zip(&pairs) {
        let table = match pair.and_then(|index| Some((index, old.get(index)?))) {
            Some((index, table)) => {
                let mut table = table.clone();
                let current = known.get(index).and_then(Option::as_ref);
                change_item(&mut table, path, raw.get(index), current, wanted);
                table
            }
            None => {
                let mut table = toml_edit::Table::new();
                if let Value::Table(wanted) = wanted {
                    for (key, value) in differences(wanted, &default) {
                        table.insert(&key, Item::Value(build(&value)));
                    }
                }
                table
            }
        };
        list.push(table);
    }
    for (table, known) in old.iter().zip(&known) {
        if known.is_none() {
            list.push(table.clone());
        }
    }

    let kept: Vec<usize> = pairs.iter().flatten().copied().collect();
    let new_last = pairs
        .iter()
        .skip_while(|pair| pair.is_some())
        .all(Option::is_none);
    if !kept.is_sorted() || !new_last || known.iter().any(Option::is_none) {
        let first = old.iter().filter_map(toml_edit::Table::position).min();
        for (index, table) in list.iter_mut().enumerate() {
            forget_positions(table);
            if index == 0 {
                table.set_position(first);
            }
        }
    }
    tables.clear();
    for table in list {
        tables.push(table);
    }
}

fn change_array(array: &mut Array, path: &str, raw: &[Value], wanted: &[Value]) {
    let known = known_items(path, raw);
    let pairs = pair(path, &known, wanted);
    let old: Vec<toml_edit::Value> = array.iter().cloned().collect();
    let default = item_default(path);

    let mut list = Vec::new();
    let mut kept = vec![false; old.len()];
    for (wanted, pair) in wanted.iter().zip(&pairs) {
        let current = pair.and_then(|index| known.get(index)?.as_ref());
        let value = match pair.and_then(|index| Some((index, old.get(index)?))) {
            Some((index, value)) => {
                kept[index] = true;
                let mut value = value.clone();
                if current != Some(wanted) {
                    if let Some(table) = value.as_inline_table_mut() {
                        change_item(table, path, raw.get(index), current, wanted);
                    } else {
                        let decor = value.decor().clone();
                        value = build(wanted);
                        *value.decor_mut() = decor;
                    }
                }
                value
            }
            None => match wanted {
                Value::Table(wanted) => build(&Value::Table(differences(wanted, &default))),
                wanted => build(wanted),
            },
        };
        list.push(value);
    }
    for (index, (value, known)) in old.iter().zip(&known).enumerate() {
        if known.is_none() {
            kept[index] = true;
            list.push(value.clone());
        }
    }

    let decor = |value: Option<&toml_edit::Value>| {
        let decor = value.map(toml_edit::Value::decor);
        let part = |raw: Option<&toml_edit::RawString>| {
            raw.and_then(|raw| raw.as_str())
                .unwrap_or_default()
                .to_string()
        };
        (
            part(decor.and_then(|decor| decor.prefix())),
            part(decor.and_then(|decor| decor.suffix())),
        )
    };
    let lead = plain(&decor(old.first()).0);
    let between = match old.get(1) {
        Some(second) => plain(&decor(Some(second)).0),
        None if lead.contains('\n') => lead.clone(),
        None => " ".into(),
    };
    let tail = plain(&decor(old.last()).1);
    let last = list.len().saturating_sub(1);
    for (index, value) in list.iter_mut().enumerate() {
        let (prefix, suffix) = decor(Some(value));
        if !prefix.contains('#') {
            let prefix = if index == 0 { &lead } else { &between };
            value.decor_mut().set_prefix(prefix.as_str());
        }
        if !suffix.contains('#') {
            let suffix = if index == last { tail.as_str() } else { "" };
            value.decor_mut().set_suffix(suffix);
        }
    }

    let mut comments = String::new();
    for (value, kept) in old.iter().zip(kept) {
        if !kept {
            let (prefix, suffix) = decor(Some(value));
            for part in [prefix, suffix] {
                if part.contains('#') {
                    comments.push_str(&part);
                }
            }
        }
    }
    if !comments.is_empty() {
        let trailing = array.trailing().as_str().unwrap_or_default();
        let trailing = format!("{comments}{}", trailing.trim_start_matches([' ', '\t']));
        array.set_trailing(trailing);
    }
    array.clear();
    for value in list {
        array.push_formatted(value);
    }
}

fn plain(space: &str) -> String {
    if space.contains('#') {
        let indent = space.rsplit('\n').next().unwrap_or_default();
        format!("\n{indent}")
    } else {
        space.to_string()
    }
}

fn below(table: &mut toml_edit::Table, visit: &mut dyn FnMut(&mut toml_edit::Table)) {
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(table) => {
                visit(table);
                below(table, visit);
            }
            Item::ArrayOfTables(tables) => {
                for table in tables.iter_mut() {
                    visit(table);
                    below(table, visit);
                }
            }
            _ => {}
        }
    }
}

fn forget_positions(table: &mut toml_edit::Table) {
    table.set_position(None);
    below(table, &mut |table| table.set_position(None));
}

fn comment(space: Option<&toml_edit::RawString>) -> String {
    space
        .and_then(|space| space.as_str())
        .filter(|space| space.contains('#'))
        .map(String::from)
        .unwrap_or_default()
}

fn add_at_end(document: &mut DocumentMut, key: &str, change: impl FnOnce(&mut DocumentMut)) {
    let mut before = document
        .key(key)
        .map(|key| comment(key.leaf_decor().prefix()))
        .unwrap_or_default();
    document.remove(key);
    let mut last = 0;
    below(document, &mut |table| {
        last = last.max(table.position().unwrap_or(0));
    });
    change(document);
    let trailing = comment(Some(document.trailing()));
    if !trailing.is_empty() {
        before.push_str(&trailing);
        document.set_trailing("");
    }
    let first = match document.get_mut(key) {
        Some(Item::Table(table)) => Some(table),
        Some(Item::ArrayOfTables(tables)) => tables.get_mut(0),
        _ => None,
    };
    let Some(first) = first else {
        return;
    };
    first.set_position(Some(last + 1));
    if !before.is_empty() {
        let end = if before.ends_with('\n') { "\n" } else { "\n\n" };
        first.decor_mut().set_prefix(before + end);
    }
}

fn keep_header(document: &mut DocumentMut) {
    if !document.get_values().is_empty() {
        return;
    }
    let mut first = isize::MAX;
    below(document, &mut |table| {
        first = first.min(table.position().unwrap_or(isize::MAX));
    });
    let mut header = String::new();
    below(document, &mut |table| {
        if table.position() == Some(first) {
            let space = comment(table.decor().prefix());
            if let Some(end) = space.rfind("\n\n") {
                let (above, rest) = space.split_at(end + 2);
                header = above.into();
                table.decor_mut().set_prefix(rest);
            }
        }
    });
    if !header.is_empty() {
        let before = document.decor().prefix().and_then(|space| space.as_str());
        let header = before.unwrap_or_default().to_string() + &header;
        document.decor_mut().set_prefix(header);
    }
}
