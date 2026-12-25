use std::fs;
use tempfile::tempdir;
use zestfiles_core::config::{self, Config};
use zestfiles_core::tags::{Colour, Tag, Tags};

fn tag(name: &str, colour: &str) -> Tag {
    Tag {
        name: name.into(),
        colour: Colour::parse(colour).unwrap(),
    }
}

fn saved(before: &str, change: impl FnOnce(&mut Config)) -> String {
    let folder = tempdir().unwrap();
    let file = folder.path().join("config.toml");
    fs::write(&file, before).unwrap();
    let (mut config, _) = config::load(&file).unwrap();
    change(&mut config);
    config::save(&file, &config).unwrap();
    let after = fs::read_to_string(&file).unwrap();
    assert_eq!(config::load(&file).unwrap().0, config, "{after}");
    after
}

#[test]
fn tags_are_read_from_blocks() {
    let text = "[[tags]]\nname = \"to do\"\ncolour = \"accent\"\n\n[[tags]]\nname = \" 仕事 \"\ncolour = \"#3daee9\"\n\n[[tags]]\nname = \"plain\"\n";
    let (config, warnings) = config::parse(text);
    assert_eq!(warnings, [""; 0]);
    assert_eq!(
        config.tags,
        Tags(vec![
            tag("to do", "accent"),
            tag("仕事", "#3daee9"),
            tag("plain", "grey"),
        ])
    );
    assert_eq!(config::parse("").0.tags, Tags::default());
    assert_eq!(config::parse("tags = []").0.tags, Tags(Vec::new()));
}

#[test]
fn wrong_tags_are_named_and_stay_in_the_file() {
    let text = "[[tags]]\nname = \"a, b\"\ncolour = \"red\"\n\n[[tags]]\nname = \"work\"\ncolour = \"pink\"\n\n[[tags]]\nname = \"work\"\n\n[[tags]]\ncolour = \"blue\"\nsize = 3\n";
    let (config, warnings) = config::parse(text);
    assert_eq!(config.tags, Tags(vec![tag("work", "grey")]));
    assert_eq!(
        warnings,
        [
            "tags[1].name: A tag cannot contain a comma, because commas separate the tags of a file",
            "tags[2].colour: expected one of red, orange, yellow, green, blue, purple, grey, accent, or a colour such as #3daee9",
            "tags[3]: listed twice",
            "tags[4].size: unknown key",
            "tags[4].name: A tag needs a name",
        ]
    );
    let after = saved(text, |config| config.tags.push(tag("new", "green")));
    assert!(after.contains("name = \"a, b\"") && after.contains("size = 3"));
    assert!(after.contains("name = \"new\"\ncolour = \"green\""));
}

#[test]
fn the_first_change_writes_the_whole_list() {
    let after = saved("[view]\nmode = \"details\"\n", |config| {
        config.tags.push(tag("work", "#102030"));
    });
    assert!(after.starts_with("[view]\nmode = \"details\"\n\n[[tags]]\nname = \"red\""));
    assert!(after.ends_with("[[tags]]\nname = \"work\"\ncolour = \"#102030\"\n"));
    assert_eq!(after.matches("[[tags]]").count(), 8);
}

#[test]
fn a_changed_tag_keeps_its_comments_and_extra_keys() {
    let text = "# mine\n[[tags]]\nname = \"a\"\ncolour = \"red\" # warm\nnote = 1\n\n# other\n[[tags]]\nname = \"b\"\ncolour = \"blue\"\n";
    let after = saved(text, |config| config.tags[0].name = "c".into());
    assert_eq!(after, text.replace("\"a\"", "\"c\""));
    let after = saved(text, |config| {
        config.tags[1] = tag("d", "accent");
    });
    assert_eq!(
        after,
        text.replace("\"b\"", "\"d\"")
            .replace("\"blue\"", "\"accent\"")
    );
    let after = saved(text, |config| {
        config.tags.remove(0);
    });
    assert!(after.contains("# other") && !after.contains("note"));
}

#[test]
fn an_empty_list_stays_empty() {
    let blocks = "# top\n\n[view]\nmode = \"details\"\n\n[[tags]]\nname = \"a\"\n";
    let inline = "tags = [{ name = \"a\", colour = \"red\" }]\n[view]\nmode = \"details\"\n";
    for text in ["", "[view]\nmode = \"details\"\n", blocks, inline] {
        let empty = saved(text, |config| config.tags.clear());
        assert!(empty.contains("tags = []"), "{empty}");
        assert!(!empty.contains("[[tags]]"));
        assert_eq!(empty.contains("mode = \"details\""), !text.is_empty());
        let other = saved(&empty, |config| config.view.icon_size = 96);
        assert!(other.contains("tags = []"));
        let again = saved(&empty, |config| config.tags.push(tag("b", "blue")));
        assert!(
            again.contains("[[tags]]\nname = \"b\"\ncolour = \"blue\""),
            "{again}"
        );
        assert!(!again.contains("tags = []"));
    }
}
