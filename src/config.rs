//! User settings, stored as TOML in Application Support.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

use crate::jars::Jar;
use crate::pairs::Pair;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Alignment {
    #[default]
    Center,
    Left,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PinsOn {
    #[default]
    AllMonitors,
    PrimaryMonitor,
}

/// Whether the windows of an app share one button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Combine {
    #[default]
    Always,
    /// Each window has a labeled button, unless a bar has no room for that.
    WhenFull,
    Never,
}

/// The modifiers that, with a digit, act on a button of the bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NumberKeys {
    Off,
    #[default]
    ControlOption,
    Option,
    OptionCommand,
}

/// An sRGB color, written as `#rrggbb`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    /// Whether black shows better on it than white.
    pub fn is_light(self) -> bool {
        let [r, g, b] = [self.r, self.g, self.b].map(f64::from);
        0.299 * r + 0.587 * g + 0.114 * b > 140.0
    }
}

impl From<Color> for String {
    fn from(Color { r, g, b }: Color) -> Self {
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        s.strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .map(|n| Self { r: (n >> 16) as u8, g: (n >> 8) as u8, b: n as u8 })
            .ok_or_else(|| format!("{s:?} is not a color like \"#1e90ff\""))
    }
}

/// Smallest and largest bar height.
pub const HEIGHT: (f64, f64) = (32.0, 96.0);
/// Largest gap between the bar and the edges of the screen.
pub const GAP: f64 = 24.0;
pub const MAGNIFICATION: (f64, f64) = (1.0, 3.0);
pub const DUST_HOURS: f64 = 12.0;
pub const QUIET_SECONDS: (f64, f64) = (3.0, 60.0);
pub const MIN_ICON: f64 = 16.0;
/// The bar is at least this much higher than its icons.
pub const ICON_MARGIN: f64 = 12.0;

/// Apps that the settings offer to always show: the bundle identifier of each,
/// and what to call it if it is not installed.
pub const PREDEFINED: [(&str, &str); 2] =
    [("com.apple.systempreferences", "System Settings"), ("com.apple.Photos", "Photos")];

pub fn is_pinned(pins: &[String], key: &str) -> bool {
    pins.iter().any(|k| k == key)
}

/// Pins an app after the others, or unpins it. An app is never pinned twice.
pub fn set_pinned(pins: &mut Vec<String>, key: &str, pinned: bool) {
    if !pinned {
        pins.retain(|k| k != key);
    } else if !is_pinned(pins, key) {
        pins.push(key.to_owned());
    }
}

/// The Dock preferences in force before MacStart hid the Dock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DockBackup {
    pub autohide: Option<bool>,
    pub autohide_delay: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub alignment: Alignment,
    pub pins_on: PinsOn,
    pub combine: Combine,
    pub number_keys: NumberKeys,
    /// Bar height in points.
    pub height: f64,
    /// Between the bar and the edges of the screen, in points.
    pub gap: f64,
    /// Icon size in points.
    pub icon_size: f64,
    /// How much icons grow under the pointer. 1 turns magnification off.
    pub magnification: f64,
    /// Of the bar's background. Follows the system's appearance if missing.
    pub color: Option<Color>,
    /// Of the bar's background, in percent. 0 is solid, 100 is invisible.
    pub transparency: f64,
    /// Of the line around the bar. A light and a dark line if missing.
    pub outline_color: Option<Color>,
    /// Of the line around the bar, in percent. 0 is invisible, 100 is solid.
    pub outline_opacity: f64,
    /// In percent. 0 is square, 100 makes the ends of the bar half circles.
    pub corner_rounding: f64,
    /// Shorten zoomed and tiled windows so they end above the bar.
    pub keep_windows_clear: bool,
    /// Keep the macOS Dock out of the way while MacStart runs.
    pub hide_system_dock: bool,
    /// Icons fade when their app was not used for this many hours. 0 turns it off.
    pub dust_hours: f64,
    /// A watched window is done after this many seconds without a change.
    pub quiet_seconds: f64,
    /// Windows can be put in jars.
    pub window_jars: bool,
    /// Icons can be thrown to another monitor.
    pub throwing: bool,
    /// Icons of busy apps glow.
    pub heat: bool,
    /// Icons that have faded completely get cobwebs.
    pub cobwebs: bool,
    /// A penguin surfs on the magnified icons.
    pub penguin: bool,
    /// Show how many tabs and windows an app has.
    pub counts: bool,
    /// Show how much memory and processor time is in use.
    pub stats: bool,
    /// On every monitor, and not only on the primary one.
    pub stats_everywhere: bool,
    /// Suggest pairing windows that the user keeps switching between.
    pub suggest_pairs: bool,
    /// Show the Trash next to the folders.
    pub trash: bool,
    /// Show a warning in the bar while the Accessibility permission is missing.
    pub warn_accessibility: bool,
    /// Folders in the bar. Missing until the first run, which copies them from
    /// the Dock.
    pub folders: Option<Vec<String>>,
    /// Bundle identifiers of pinned apps. Missing until the first run, which
    /// copies them from the Dock.
    pub pins: Option<Vec<String>>,
    /// The apps in the order that the user dragged them into, also those that are
    /// not pinned.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    pub dock_backup: Option<DockBackup>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub jars: Vec<Jar>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<Pair>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            alignment: Alignment::Center,
            pins_on: PinsOn::AllMonitors,
            combine: Combine::Always,
            number_keys: NumberKeys::ControlOption,
            height: 48.0,
            gap: 6.0,
            icon_size: 28.0,
            magnification: 1.8,
            color: None,
            transparency: 80.0,
            outline_color: None,
            outline_opacity: 35.0,
            corner_rounding: 70.0,
            keep_windows_clear: true,
            hide_system_dock: false,
            dust_hours: 4.0,
            quiet_seconds: 10.0,
            window_jars: true,
            throwing: true,
            heat: true,
            cobwebs: true,
            penguin: true,
            counts: true,
            stats: true,
            stats_everywhere: false,
            suggest_pairs: true,
            trash: true,
            warn_accessibility: true,
            folders: None,
            pins: None,
            order: vec![],
            dock_backup: None,
            jars: vec![],
            pairs: vec![],
        }
    }
}

impl Config {
    /// `MACSTART_CONFIG` overrides the location.
    pub fn path() -> PathBuf {
        if let Some(path) = env::var_os("MACSTART_CONFIG") {
            return path.into();
        }
        let home = env::home_dir().unwrap_or_default();
        home.join("Library/Application Support/MacStart/config.toml")
    }

    /// Reads the settings, or the defaults if there are none. A file that does
    /// not parse is moved aside so that the next save cannot destroy it.
    pub fn load(path: &Path) -> Self {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    eprintln!("macstart: cannot read {}: {e}", path.display());
                }
                return Self::default();
            }
        };
        match toml::from_str::<Self>(&text) {
            Ok(config) => config.sanitized(),
            Err(e) => {
                let aside = path.with_extension("toml.invalid");
                eprintln!("macstart: {}: {e}\nmoved to {}", path.display(), aside.display());
                if let Err(e) = fs::rename(path, &aside) {
                    eprintln!("macstart: cannot move it: {e}");
                }
                Self::default()
            }
        }
    }

    fn sanitized(mut self) -> Self {
        self.sanitize();
        self
    }

    /// Brings every number into its valid range.
    pub fn sanitize(&mut self) {
        let default = Self::default();
        let or = |v: f64, default: f64| if v.is_finite() { v } else { default };
        self.height = or(self.height, default.height).clamp(HEIGHT.0, HEIGHT.1);
        self.gap = or(self.gap, default.gap).clamp(0.0, GAP);
        self.magnification =
            or(self.magnification, default.magnification).clamp(MAGNIFICATION.0, MAGNIFICATION.1);
        self.transparency = or(self.transparency, default.transparency).clamp(0.0, 100.0);
        self.outline_opacity = or(self.outline_opacity, default.outline_opacity).clamp(0.0, 100.0);
        self.corner_rounding = or(self.corner_rounding, default.corner_rounding).clamp(0.0, 100.0);
        self.dust_hours = or(self.dust_hours, default.dust_hours).clamp(0.0, DUST_HOURS);
        self.quiet_seconds =
            or(self.quiet_seconds, default.quiet_seconds).clamp(QUIET_SECONDS.0, QUIET_SECONDS.1);
        self.icon_size =
            or(self.icon_size, default.icon_size).clamp(MIN_ICON, self.height - ICON_MARGIN);
    }

    /// Changes the height, and the icons in proportion.
    pub fn scale_to_height(&mut self, height: f64) {
        self.icon_size *= height / self.height;
        self.height = height;
    }

    pub fn reset_appearance(&mut self) {
        let default = Self::default();
        self.alignment = default.alignment;
        self.combine = default.combine;
        self.height = default.height;
        self.gap = default.gap;
        self.icon_size = default.icon_size;
        self.magnification = default.magnification;
        self.color = default.color;
        self.transparency = default.transparency;
        self.outline_color = default.outline_color;
        self.outline_opacity = default.outline_opacity;
        self.corner_rounding = default.corner_rounding;
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("macstart-test-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("config.toml")
    }

    #[test]
    fn round_trips() {
        let path = temp("roundtrip");
        let mut config = Config {
            pins: Some(vec!["com.apple.finder".into()]),
            order: vec!["com.apple.Safari".into(), "com.apple.finder".into()],
            dock_backup: Some(DockBackup { autohide: Some(false), autohide_delay: None }),
            alignment: Alignment::Left,
            combine: Combine::WhenFull,
            penguin: false,
            stats: false,
            stats_everywhere: true,
            number_keys: NumberKeys::OptionCommand,
            color: Some(Color { r: 0x1e, g: 0x90, b: 0xff }),
            outline_color: Some(Color { r: 0xff, g: 0, b: 0 }),
            outline_opacity: 50.0,
            jars: vec![Jar {
                id: 1,
                name: "Work".into(),
                open: false,
                windows: vec![crate::jars::Stored {
                    key: "a".into(),
                    name: "A".into(),
                    path: None,
                    title: Some("\"quoted\" — é".into()),
                    pid: 1,
                    window: 2,
                    frame: crate::geometry::Rect::new(-1.5, 0.0, 10.0, 20.0),
                }],
            }],
            pairs: vec![Pair {
                color: 3,
                windows: vec![crate::pairs::Member {
                    key: "a".into(),
                    title: Some("localhost:3000".into()),
                    pid: 1,
                    window: 2,
                }],
            }],
            ..Default::default()
        };
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        // Nothing may end up in the table before it.
        config.jars.clear();
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        config.pairs.clear();
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn partial_file_gets_defaults_and_sane_sizes() {
        let config: Config = toml::from_str(
            "height = 5000\nmagnification = 0\npins_on = \"primary-monitor\"\nshow_clock = true",
        )
        .expect("settings from older versions are ignored");
        let config = config.sanitized();
        assert_eq!(config.height, 96.0);
        assert_eq!(config.magnification, 1.0);
        assert_eq!(config.pins_on, PinsOn::PrimaryMonitor);
        assert!(config.keep_windows_clear && config.penguin && config.stats);
        assert!(!config.stats_everywhere, "as before there was a choice");
        assert_eq!(config.combine, Combine::Always, "as before there was a choice");
        assert_eq!(config.number_keys, NumberKeys::ControlOption);
    }

    #[test]
    fn combining_is_written_in_kebab_case() {
        for (text, combine) in [
            ("always", Combine::Always),
            ("when-full", Combine::WhenFull),
            ("never", Combine::Never),
        ] {
            let config: Config = toml::from_str(&format!("combine = \"{text}\"")).unwrap();
            assert_eq!(config.combine, combine);
            assert!(toml::to_string(&config).unwrap().contains(&format!("combine = \"{text}\"")));
        }
    }

    #[test]
    fn number_keys_are_written_in_kebab_case() {
        for (text, keys) in [
            ("off", NumberKeys::Off),
            ("control-option", NumberKeys::ControlOption),
            ("option", NumberKeys::Option),
            ("option-command", NumberKeys::OptionCommand),
        ] {
            let config: Config = toml::from_str(&format!("number_keys = \"{text}\"")).unwrap();
            assert_eq!(config.number_keys, keys);
            let written = toml::to_string(&config).unwrap();
            assert!(written.contains(&format!("number_keys = \"{text}\"")));
        }
    }

    #[test]
    fn colors_are_written_as_hex() {
        let config: Config = toml::from_str("color = \"#1E90ff\"").unwrap();
        let color = config.color.unwrap();
        assert_eq!(color, Color { r: 0x1e, g: 0x90, b: 0xff });
        assert_eq!(String::from(color), "#1e90ff");
        for bad in ["1e90ff", "#1e90f", "#+e90ff", "#1e90ff00", "blue", ""] {
            assert!(Color::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }

    #[test]
    fn icons_scale_with_the_bar_and_reset_keeps_the_rest() {
        let mut c =
            Config { pins: Some(vec!["a".into()]), hide_system_dock: true, ..Config::default() };
        c.scale_to_height(96.0);
        c.sanitize();
        assert_eq!((c.height, c.icon_size), (96.0, 56.0));
        c.scale_to_height(48.0);
        assert_eq!(c.icon_size, 28.0);
        (c.transparency, c.alignment) = (400.0, Alignment::Left);
        c.combine = Combine::Never;
        c.number_keys = NumberKeys::Off;
        c.corner_rounding = -5.0;
        (c.outline_color, c.outline_opacity) = (Some(Color { r: 0, g: 255, b: 0 }), 101.0);
        c.gap = 1000.0;
        c.color = Some(Color { r: 255, g: 0, b: 0 });
        (c.dust_hours, c.quiet_seconds) = (-1.0, 0.0);
        c.sanitize();
        assert_eq!((c.transparency, c.corner_rounding), (100.0, 0.0));
        assert_eq!(c.gap, GAP);
        assert_eq!(c.outline_opacity, 100.0);
        assert_eq!((c.dust_hours, c.quiet_seconds), (0.0, 3.0));
        c.reset_appearance();
        assert_eq!((c.transparency, c.alignment), (80.0, Alignment::Center));
        assert_eq!((c.corner_rounding, c.color), (70.0, None));
        assert_eq!(c.combine, Combine::Always);
        assert_eq!((c.outline_opacity, c.outline_color), (35.0, None));
        assert_eq!(c.gap, 6.0);
        assert!(c.hide_system_dock && c.pins.is_some());
        assert_eq!(c.number_keys, NumberKeys::Off, "not part of the appearance");
    }

    #[test]
    fn pinning_adds_an_app_once_and_after_the_others() {
        let mut pins = vec!["a".to_owned(), "b".to_owned()];
        assert!(!is_pinned(&pins, "c"));
        set_pinned(&mut pins, "c", true);
        set_pinned(&mut pins, "c", true);
        set_pinned(&mut pins, "a", true);
        assert!(is_pinned(&pins, "c"));
        assert_eq!(pins, ["a", "b", "c"]);
    }

    #[test]
    fn unpinning_keeps_the_order_of_the_others() {
        let mut pins = ["a", "b", "c", "b"].map(str::to_owned).to_vec();
        set_pinned(&mut pins, "b", false);
        set_pinned(&mut pins, "d", false);
        assert!(!is_pinned(&pins, "b"));
        assert_eq!(pins, ["a", "c"]);
    }

    #[test]
    fn broken_file_is_kept_aside() {
        let path = temp("broken");
        fs::write(&path, "height = = 3").unwrap();
        assert_eq!(Config::load(&path), Config::default());
        assert!(path.with_extension("toml.invalid").exists() && !path.exists());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
