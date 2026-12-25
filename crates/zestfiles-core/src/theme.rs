use crate::common::read_settings;
use crate::{Error, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use toml::{Table, Value};

const RADIUS_LIMIT: f64 = 64.0;
const READABLE: f32 = 4.5;
const UNREADABLE: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const fn hex(value: u32) -> Self {
        Self([(value >> 16) as u8, (value >> 8) as u8, value as u8, 255])
    }

    pub fn parse(text: &str) -> Option<Self> {
        let digits = text
            .strip_prefix('#')?
            .chars()
            .map(|digit| digit.to_digit(16).map(|digit| digit as u8))
            .collect::<Option<Vec<u8>>>()?;
        match digits[..] {
            [r, g, b] => Some(Self([r * 17, g * 17, b * 17, 255])),
            [r, rr, g, gg, b, bb] => Some(Self([r * 16 + rr, g * 16 + gg, b * 16 + bb, 255])),
            [r, rr, g, gg, b, bb, a, aa] => {
                Some(Self([r * 16 + rr, g * 16 + gg, b * 16 + bb, a * 16 + aa]))
            }
            _ => None,
        }
    }

    pub fn mix(self, other: Self, amount: f32) -> Self {
        let amount = if amount.is_nan() {
            0.0
        } else {
            amount.clamp(0.0, 1.0)
        };
        Self(std::array::from_fn(|index| {
            let from = f32::from(self.0[index]);
            let to = f32::from(other.0[index]);
            (from + (to - from) * amount).round() as u8
        }))
    }

    pub fn with_alpha(self, alpha: u8) -> Self {
        let [red, green, blue, _] = self.0;
        Self([red, green, blue, alpha])
    }

    pub fn luminance(self) -> f32 {
        let [red, green, blue] = [self.0[0], self.0[1], self.0[2]].map(|channel| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }

    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    pub fn is_dark(self) -> bool {
        self.luminance() < 0.18
    }

    fn over(self, below: Self) -> Self {
        below
            .mix(self, f32::from(self.0[3]) / 255.0)
            .with_alpha(255)
    }

    fn reads_on(self, ground: Self) -> f32 {
        self.over(ground).contrast(ground)
    }
}

impl std::fmt::Display for Rgba {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [red, green, blue, alpha] = self.0;
        write!(formatter, "#{red:02x}{green:02x}{blue:02x}")?;
        if alpha != 255 {
            write!(formatter, "{alpha:02x}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub background: Rgba,
    pub sidebar: Rgba,
    pub toolbar: Rgba,
    pub surface: Rgba,
    pub surface_raised: Rgba,
    pub text: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub selection: Rgba,
    pub selection_text: Rgba,
    pub hover: Rgba,
    pub border: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
    pub shadow: Rgba,
    pub radius: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            name: "dark".into(),
            background: Rgba::hex(0x121216),
            sidebar: Rgba::hex(0x18181d),
            toolbar: Rgba::hex(0x18181d),
            surface: Rgba::hex(0x1e1e26),
            surface_raised: Rgba::hex(0x282832),
            text: Rgba::hex(0xe4e4e8),
            text_muted: Rgba::hex(0x9a9aac),
            accent: Rgba::hex(0x6aa4f5),
            accent_text: Rgba::hex(0x0c1526),
            selection: Rgba::hex(0x2c4266),
            selection_text: Rgba::hex(0xf6f6fa),
            hover: Rgba::hex(0x24242d),
            border: Rgba::hex(0x30303b),
            success: Rgba::hex(0x8ccf6e),
            warning: Rgba::hex(0xf0c45f),
            danger: Rgba::hex(0xf05f6a),
            shadow: Rgba([0, 0, 0, 120]),
            radius: 8.0,
        }
    }

    pub fn light() -> Self {
        Self {
            name: "light".into(),
            background: Rgba::hex(0xfcfcfe),
            sidebar: Rgba::hex(0xf0f0f5),
            toolbar: Rgba::hex(0xf0f0f5),
            surface: Rgba::hex(0xffffff),
            surface_raised: Rgba::hex(0xffffff),
            text: Rgba::hex(0x1c1c22),
            text_muted: Rgba::hex(0x636372),
            accent: Rgba::hex(0x2f6fd0),
            accent_text: Rgba::hex(0xffffff),
            selection: Rgba::hex(0xcfe0fb),
            selection_text: Rgba::hex(0x10233f),
            hover: Rgba::hex(0xe9e9f0),
            border: Rgba::hex(0xd8d8e2),
            success: Rgba::hex(0x2f8a3c),
            warning: Rgba::hex(0x9a6700),
            danger: Rgba::hex(0xc4313d),
            shadow: Rgba([0, 0, 0, 50]),
            radius: 8.0,
        }
    }

    pub fn is_dark(&self) -> bool {
        self.background.is_dark()
    }

    fn on(&self, colour: Rgba) -> Rgba {
        colour.over(self.background.with_alpha(255))
    }

    fn check(&self) -> std::result::Result<(), String> {
        let grounds = [
            ("text", self.text, "background", self.background),
            ("text", self.text, "sidebar", self.sidebar),
            ("text", self.text, "toolbar", self.toolbar),
            ("text", self.text, "surface", self.surface),
            ("text", self.text, "surface-raised", self.surface_raised),
            ("accent-text", self.accent_text, "accent", self.accent),
            (
                "selection-text",
                self.selection_text,
                "selection",
                self.selection,
            ),
        ];
        for (name, text, below, ground) in grounds {
            if text.reads_on(self.on(ground)) < UNREADABLE {
                return Err(format!("{name}: cannot be read on {below}"));
            }
        }
        Ok(())
    }

    pub fn to_toml(&self) -> String {
        let mut table = Table::new();
        table.insert("name".into(), Value::String(self.name.clone()));
        for (key, colour) in self.clone().colours() {
            table.insert(key.into(), Value::String(colour.to_string()));
        }
        let radius = self.radius.to_string().parse().unwrap_or(0.0);
        table.insert("radius".into(), Value::Float(radius));
        table.to_string()
    }

    fn colours(&mut self) -> [(&'static str, &mut Rgba); 17] {
        [
            ("background", &mut self.background),
            ("sidebar", &mut self.sidebar),
            ("toolbar", &mut self.toolbar),
            ("surface", &mut self.surface),
            ("surface-raised", &mut self.surface_raised),
            ("text", &mut self.text),
            ("text-muted", &mut self.text_muted),
            ("accent", &mut self.accent),
            ("accent-text", &mut self.accent_text),
            ("selection", &mut self.selection),
            ("selection-text", &mut self.selection_text),
            ("hover", &mut self.hover),
            ("border", &mut self.border),
            ("success", &mut self.success),
            ("warning", &mut self.warning),
            ("danger", &mut self.danger),
            ("shadow", &mut self.shadow),
        ]
    }
}

pub fn folder() -> PathBuf {
    crate::places::config_dir().join("zestfiles/themes")
}

pub fn parse(name: &str, text: &str) -> Result<Theme> {
    read(name, text).map_err(|problem| Error::Invalid(format!("Theme \"{name}\": {problem}")))
}

fn read(name: &str, text: &str) -> std::result::Result<Theme, String> {
    let table: Table = toml::from_str(text)
        .map_err(|error| crate::config::describe_syntax(text, error.span(), error.message()))?;
    let mut values = Table::new();
    for (key, value) in table {
        let plain = key.replace('_', "-");
        if values.insert(plain, value).is_some() {
            return Err(format!("{key}: set twice"));
        }
    }

    let background = values.get("background").and_then(colour);
    let mut theme = match values.remove("base") {
        None if background.is_some_and(|background| !background.is_dark()) => Theme::light(),
        None => Theme::dark(),
        Some(Value::String(base)) if base == "dark" => Theme::dark(),
        Some(Value::String(base)) if base == "light" => Theme::light(),
        Some(_) => return Err("base: expected \"dark\" or \"light\"".into()),
    };
    theme.name = match values.remove("name") {
        None => name.into(),
        Some(Value::String(name)) => name,
        Some(_) => return Err("name: expected text".into()),
    };
    if let Some(value) = values.remove("radius") {
        theme.radius = number(&value)
            .filter(|radius| (0.0..=RADIUS_LIMIT).contains(radius))
            .ok_or_else(|| format!("radius: expected a number from 0 to {RADIUS_LIMIT}"))?
            as f32;
    }
    let given: BTreeSet<String> = values.keys().cloned().collect();
    for (key, target) in theme.colours() {
        if let Some(value) = values.remove(key) {
            *target = colour(&value).ok_or_else(|| {
                format!("{key}: expected a colour such as \"#6aa4f5\" or \"#6aa4f5cc\"")
            })?;
        }
    }
    if let Some(key) = values.keys().next() {
        return Err(format!("{key}: unknown key"));
    }
    let [dark, light] = [Theme::dark(), Theme::light()];
    if !given.contains("accent-text") {
        let others = [dark.accent_text, light.accent_text];
        theme.accent_text = readable(theme.accent_text, others, theme.on(theme.accent));
    }
    if !given.contains("selection-text") {
        let others = [dark.selection_text, light.selection_text];
        theme.selection_text = readable(theme.selection_text, others, theme.on(theme.selection));
    }
    theme.check()?;
    Ok(theme)
}

fn readable(first: Rgba, others: [Rgba; 2], ground: Rgba) -> Rgba {
    if first.reads_on(ground) >= READABLE {
        return first;
    }
    others.into_iter().fold(first, |best, other| {
        if other.reads_on(ground) > best.reads_on(ground) {
            other
        } else {
            best
        }
    })
}

fn colour(value: &Value) -> Option<Rgba> {
    value.as_str().and_then(Rgba::parse)
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(value) => Some(*value as f64),
        Value::Float(value) => Some(*value),
        _ => None,
    }
}

pub fn load(name: &str, folder: &Path) -> Result<Theme> {
    find(name, folder)?.ok_or_else(|| Error::Invalid(format!("There is no theme named \"{name}\"")))
}

fn find(name: &str, folder: &Path) -> Result<Option<Theme>> {
    if name.is_empty() || name.contains(['/', '\0']) {
        return Err(Error::Invalid(format!(
            "\"{}\" is not a theme name",
            name.escape_debug()
        )));
    }
    match read_settings(&folder.join(format!("{name}.toml")))? {
        Some(bytes) => {
            let text = String::from_utf8(bytes).map_err(|_| {
                Error::Invalid(format!("Theme \"{name}\": the file is not UTF-8 text"))
            })?;
            parse(name, &text).map(Some)
        }
        None => Ok(match name {
            "dark" => Some(Theme::dark()),
            "light" => Some(Theme::light()),
            _ => None,
        }),
    }
}

fn is_automatic(name: &str) -> bool {
    matches!(name, "" | "auto" | "zesthue")
}

pub fn file(name: &str, folder: &Path) -> PathBuf {
    let name = if is_automatic(name) { "zesthue" } else { name };
    folder.join(format!("{name}.toml"))
}

pub fn load_or_default(name: &str, folder: &Path) -> (Theme, Option<String>) {
    let automatic = is_automatic(name);
    let name = if automatic { "zesthue" } else { name };
    match find(name, folder) {
        Ok(Some(theme)) => (theme, None),
        Ok(None) if automatic => (Theme::dark(), None),
        Ok(None) => (
            Theme::dark(),
            Some(format!("There is no theme named \"{name}\"")),
        ),
        Err(error) => (Theme::dark(), Some(error.to_string())),
    }
}

pub fn available(folder: &Path) -> Vec<String> {
    let mut names = BTreeSet::from(["dark".to_string(), "light".to_string()]);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let file = entry.file_name();
        if let Some(name) = file.to_str().and_then(|file| file.strip_suffix(".toml"))
            && !name.is_empty()
            && !name.starts_with('.')
            && entry.path().is_file()
        {
            names.insert(name.to_string());
        }
    }
    names.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use tempfile::tempdir;

    fn problem(text: &str) -> String {
        parse("mine", text).unwrap_err().to_string()
    }

    #[test]
    fn colours_parse_in_three_forms() {
        assert_eq!(Rgba::parse("#fa0"), Some(Rgba([255, 170, 0, 255])));
        assert_eq!(Rgba::parse("#1e90ff"), Some(Rgba([30, 144, 255, 255])));
        assert_eq!(Rgba::parse("#1E90FF80"), Some(Rgba([30, 144, 255, 128])));
        assert_eq!(Rgba::hex(0x1e90ff), Rgba([30, 144, 255, 255]));
    }

    #[test]
    fn other_colour_texts_are_refused() {
        for text in [
            "",
            "#",
            "#12",
            "#1234",
            "#12345",
            "#1234567",
            "#123456789",
            "1e90ff",
            "#1e90fg",
            "#+12345",
            " #123456",
            "red",
            "#ééé",
            "##12345",
        ] {
            assert_eq!(Rgba::parse(text), None, "{text}");
        }
    }

    #[test]
    fn colours_print_and_parse_back() {
        for colour in [
            Rgba([0, 0, 0, 0]),
            Rgba([1, 2, 3, 255]),
            Rgba([9, 200, 17, 120]),
        ] {
            assert_eq!(Rgba::parse(&colour.to_string()), Some(colour));
        }
        assert_eq!(Rgba([1, 2, 3, 255]).to_string(), "#010203");
        assert_eq!(Rgba([1, 2, 3, 4]).to_string(), "#01020304");
    }

    #[test]
    fn mixing_moves_between_two_colours() {
        let black = Rgba([0, 0, 0, 0]);
        let white = Rgba([255, 255, 255, 255]);
        assert_eq!(Rgba::mix(black, white, 0.0), black);
        assert_eq!(Rgba::mix(black, white, 1.0), white);
        assert_eq!(Rgba::mix(black, white, 0.5), Rgba([128, 128, 128, 128]));
        assert_eq!(Rgba::mix(black, white, 7.0), white);
        assert_eq!(Rgba::mix(black, white, -1.0), black);
        assert_eq!(Rgba::mix(black, white, f32::NAN), black);
        assert_eq!(white.with_alpha(3), Rgba([255, 255, 255, 3]));
    }

    #[test]
    fn missing_text_colours_are_readable() {
        for accent in ["#103070", "#ffffff", "#6aa4f5", "#ffe000", "#00000080"] {
            for base in ["dark", "light"] {
                let text =
                    format!("base = \"{base}\"\naccent = \"{accent}\"\nselection = \"{accent}\"");
                let theme = parse("mine", &text).unwrap();
                let texts = [
                    theme.accent_text.reads_on(theme.on(theme.accent)),
                    theme.selection_text.reads_on(theme.on(theme.selection)),
                ];
                assert!(
                    texts.iter().all(|contrast| *contrast >= 3.0),
                    "{text}: {texts:?}"
                );
            }
        }
        let theme = parse("mine", "accent = \"#103070\"\naccent-text = \"#808080\"").unwrap();
        assert_eq!(theme.accent_text, Rgba::hex(0x808080));
    }

    #[test]
    fn text_that_cannot_be_read_is_an_error() {
        for (text, problem) in [
            ("text = \"#121216\"", "text: cannot be read on background"),
            ("sidebar = \"#ffffff\"", "text: cannot be read on sidebar"),
            ("text = \"#ffffff00\"", "text: cannot be read on background"),
            (
                "base = \"light\"\nsurface-raised = \"#1c1c22\"",
                "text: cannot be read on surface-raised",
            ),
            (
                "accent = \"#000000\"\naccent-text = \"#101010\"",
                "accent-text: cannot be read on accent",
            ),
            (
                "selection = \"#ffffff\"\nselection-text = \"#f6f6fa\"",
                "selection-text: cannot be read on selection",
            ),
        ] {
            let error = parse("mine", text).unwrap_err().to_string();
            assert_eq!(error, format!("Theme \"mine\": {problem}"), "{text}");
        }
    }

    #[test]
    fn luminance_and_contrast_follow_wcag() {
        let black = Rgba::hex(0);
        let white = Rgba::hex(0xffffff);
        assert_eq!(black.luminance(), 0.0);
        assert!((white.luminance() - 1.0).abs() < 0.0001);
        assert!((Rgba::contrast(black, white) - 21.0).abs() < 0.01);
        assert_eq!(Rgba::contrast(white, black), Rgba::contrast(black, white));
        assert_eq!(Rgba::contrast(white, white), 1.0);
        assert!((Rgba::contrast(Rgba::hex(0x767676), white) - 4.54).abs() < 0.01);
    }

    #[test]
    fn built_in_themes_are_readable() {
        for theme in [Theme::dark(), Theme::light()] {
            let name = theme.name.clone();
            let check = |what: &str, front: Rgba, back: Rgba, least: f32| {
                let ratio = Rgba::contrast(front, back);
                assert!(ratio >= least, "{name}: {what} has a contrast of {ratio}");
            };
            for (place, back) in [
                ("background", theme.background),
                ("sidebar", theme.sidebar),
                ("toolbar", theme.toolbar),
                ("surface", theme.surface),
                ("raised surface", theme.surface_raised),
                ("hover", theme.hover),
            ] {
                check(&format!("text on {place}"), theme.text, back, 4.5);
                check(
                    &format!("muted text on {place}"),
                    theme.text_muted,
                    back,
                    4.5,
                );
                check(&format!("success on {place}"), theme.success, back, 3.0);
                check(&format!("warning on {place}"), theme.warning, back, 3.0);
                check(&format!("danger on {place}"), theme.danger, back, 3.0);
                check(&format!("accent on {place}"), theme.accent, back, 3.0);
            }
            check("selected text", theme.selection_text, theme.selection, 4.5);
            check("text on accent", theme.accent_text, theme.accent, 4.5);
        }
    }

    #[test]
    fn built_in_themes_know_their_brightness() {
        assert!(Theme::dark().is_dark());
        assert!(!Theme::light().is_dark());
        assert_eq!(Theme::default(), Theme::dark());
    }

    #[test]
    fn a_theme_survives_being_written_and_read() {
        let mut odd = Theme::light();
        odd.name = "quote \" and \n line".into();
        odd.radius = 0.1;
        odd.hover = Rgba([1, 2, 3, 4]);
        for theme in [Theme::dark(), Theme::light(), odd] {
            assert_eq!(parse("other", &theme.to_toml()).unwrap(), theme);
        }
    }

    #[test]
    fn every_key_is_read_in_both_spellings() {
        let template = Theme::dark();
        let keys: Vec<&str> = template.clone().colours().map(|(key, _)| key).to_vec();
        assert_eq!(keys.len(), 17);
        for (index, key) in keys.iter().enumerate() {
            let (text, value) = if key.starts_with("text") || key.ends_with("text") {
                ("#f1f2f3f4", Rgba([0xf1, 0xf2, 0xf3, 0xf4]))
            } else {
                ("#01020304", Rgba([1, 2, 3, 4]))
            };
            for spelling in [key.to_string(), key.replace('-', "_")] {
                let mut theme =
                    parse("mine", &format!("base = \"dark\"\n{spelling} = \"{text}\"")).unwrap();
                assert_eq!(*theme.colours()[index].1, value, "{spelling}");
                theme.accent_text = template.accent_text;
                theme.selection_text = template.selection_text;
                *theme.colours()[index].1 = *template.clone().colours()[index].1;
                theme.name = template.name.clone();
                assert_eq!(theme, template, "{spelling}");
            }
        }
    }

    #[test]
    fn missing_keys_come_from_the_base() {
        let theme = parse("mine", "base = \"light\"\naccent = \"#123456\"").unwrap();
        assert_eq!(theme.accent, Rgba::hex(0x123456));
        assert_eq!(theme.text, Theme::light().text);
        assert_eq!(theme.name, "mine");
        let theme = parse("mine", "base = \"dark\"\nbackground = \"#707070\"").unwrap();
        assert_eq!(theme.text, Theme::dark().text);
    }

    #[test]
    fn without_a_base_the_background_decides() {
        let light = parse("mine", "background = \"#f5f0e8\"").unwrap();
        assert_eq!(light.text, Theme::light().text);
        let dark = parse("mine", "background = \"#101820\"").unwrap();
        assert_eq!(dark.text, Theme::dark().text);
        assert_eq!(parse("dark", "").unwrap(), Theme::dark());
    }

    #[test]
    fn name_and_radius_are_optional() {
        let theme = parse("mine", "name = \"Night\"\nradius = 3").unwrap();
        assert_eq!((theme.name.as_str(), theme.radius), ("Night", 3.0));
        assert_eq!(parse("mine", "radius = 2.5").unwrap().radius, 2.5);
        assert_eq!(parse("mine", "radius = 0").unwrap().radius, 0.0);
    }

    #[test]
    fn wrong_theme_files_name_the_key() {
        assert_eq!(
            problem("accnt = \"#123456\""),
            "Theme \"mine\": accnt: unknown key"
        );
        assert!(problem("accent = \"blue\"").contains("accent: expected a colour"));
        assert!(problem("accent = 5").contains("accent: expected a colour"));
        assert!(problem("text_muted = \"x\"").contains("text-muted: expected a colour"));
        assert!(problem("background = \"x\"").contains("background: expected a colour"));
        assert!(problem("radius = \"big\"").contains("radius: expected a number"));
        assert!(problem("radius = -1").contains("radius: expected a number"));
        assert!(problem("radius = nan").contains("radius: expected a number"));
        assert!(problem("radius = 900").contains("radius: expected a number"));
        assert!(problem("base = \"grey\"").contains("base: expected"));
        assert!(problem("name = 5").contains("name: expected text"));
        assert!(
            problem("text-muted = \"#fff\"\ntext_muted = \"#000\"")
                .contains("text_muted: set twice")
        );
        assert!(problem("accent = \"#fff\"\naccent \"#000\"").contains("line 2"));
    }

    #[test]
    fn files_come_before_the_built_in_themes() {
        let folder = tempdir().unwrap();
        assert_eq!(load("dark", folder.path()).unwrap(), Theme::dark());
        assert_eq!(load("light", folder.path()).unwrap(), Theme::light());
        fs::write(folder.path().join("dark.toml"), "accent = \"#ff0000\"").unwrap();
        assert_eq!(
            load("dark", folder.path()).unwrap().accent,
            Rgba::hex(0xff0000)
        );
    }

    #[test]
    fn unknown_and_unsafe_names_are_errors() {
        let folder = tempdir().unwrap();
        fs::create_dir(folder.path().join("themes")).unwrap();
        fs::write(folder.path().join("secret.toml"), "").unwrap();
        let themes = folder.path().join("themes");
        assert_eq!(
            load("nope", &themes).unwrap_err().to_string(),
            "There is no theme named \"nope\""
        );
        for name in ["../secret", "/etc/passwd", "a/b", "", "a\0b"] {
            assert!(
                load(name, &themes)
                    .unwrap_err()
                    .to_string()
                    .ends_with("is not a theme name"),
                "{name}"
            );
        }
        assert!(load_or_default("../secret", &themes).1.is_some());
    }

    #[test]
    fn unreadable_files_are_errors() {
        let folder = tempdir().unwrap();
        fs::create_dir(folder.path().join("folder.toml")).unwrap();
        fs::write(folder.path().join("bytes.toml"), b"name = \"\xff\"").unwrap();
        std::os::unix::fs::symlink("/dev/zero", folder.path().join("endless.toml")).unwrap();
        assert!(matches!(
            load("endless", folder.path()),
            Err(Error::Io { .. })
        ));
        assert!(matches!(
            load("folder", folder.path()),
            Err(Error::Io { .. })
        ));
        assert!(matches!(
            load("bytes", folder.path()),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn the_automatic_theme_falls_back_to_dark_silently() {
        let folder = tempdir().unwrap();
        for name in ["auto", "zesthue", ""] {
            assert_eq!(load_or_default(name, folder.path()), (Theme::dark(), None));
        }
        fs::write(
            folder.path().join("zesthue.toml"),
            "background = \"#ffffff\"",
        )
        .unwrap();
        for name in ["auto", "zesthue"] {
            let (theme, warning) = load_or_default(name, folder.path());
            assert_eq!(theme.background, Rgba::hex(0xffffff));
            assert_eq!(warning, None);
        }
    }

    #[test]
    fn other_missing_or_broken_themes_fall_back_with_a_warning() {
        let folder = tempdir().unwrap();
        assert_eq!(
            load_or_default("nope", folder.path()),
            (
                Theme::dark(),
                Some("There is no theme named \"nope\"".into())
            )
        );
        fs::write(folder.path().join("zesthue.toml"), "accent = 1").unwrap();
        let (theme, warning) = load_or_default("zesthue", folder.path());
        assert_eq!(theme, Theme::dark());
        assert!(warning.unwrap().contains("accent"));
        assert_eq!(
            load_or_default("light", folder.path()),
            (Theme::light(), None)
        );
    }

    #[test]
    fn available_themes_are_sorted_and_unique() {
        let folder = tempdir().unwrap();
        assert_eq!(available(&folder.path().join("missing")), ["dark", "light"]);
        for name in [
            "zesthue.toml",
            "dark.toml",
            "a b.toml",
            "note.txt",
            ".toml",
            ".x.toml",
        ] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        fs::create_dir(folder.path().join("folder.toml")).unwrap();
        fs::write(
            folder
                .path()
                .join(std::ffi::OsStr::from_bytes(b"\xff.toml")),
            "",
        )
        .unwrap();
        std::os::unix::fs::symlink("zesthue.toml", folder.path().join("linked.toml")).unwrap();
        std::os::unix::fs::symlink("gone.toml", folder.path().join("broken.toml")).unwrap();
        assert_eq!(
            available(folder.path()),
            ["a b", "dark", "light", "linked", "zesthue"]
        );
    }
}
