use toml::{Table, Value};

pub fn tables(base: &Table, wanted: &Table, disk: &Table) -> Table {
    let mut merged = disk.clone();
    merged.retain(|key, _| wanted.contains_key(key) || !base.contains_key(key));
    for (key, wanted) in wanted {
        let base = base.get(key);
        if base == Some(wanted) {
            continue;
        }
        let value = match (base, wanted, merged.get(key)) {
            (Some(Value::Table(base)), Value::Table(wanted), Some(Value::Table(disk))) => {
                Value::Table(tables(base, wanted, disk))
            }
            (Some(Value::Array(base)), Value::Array(wanted), Some(Value::Array(disk))) => {
                Value::Array(lists(base, wanted, disk))
            }
            _ => wanted.clone(),
        };
        merged.insert(key.clone(), value);
    }
    merged
}

fn identity(item: &Value) -> &Value {
    ["column", "uri", "name"]
        .into_iter()
        .find_map(|key| item.get(key))
        .unwrap_or(item)
}

fn lists(base: &[Value], wanted: &[Value], disk: &[Value]) -> Vec<Value> {
    let mut merged = wanted.to_vec();
    let gone: Vec<&Value> = base.iter().filter(|item| !disk.contains(item)).collect();
    for item in disk.iter().filter(|item| !base.contains(item)) {
        let same = |other: &Value| identity(other) == identity(item);
        let outdated = merged
            .iter()
            .position(|other| same(other) && gone.contains(&other));
        match outdated {
            Some(place) => merged[place] = item.clone(),
            None if merged.iter().any(same) => {}
            None => merged.push(item.clone()),
        }
    }
    merged.retain(|item| !gone.contains(&item));
    merged
}
