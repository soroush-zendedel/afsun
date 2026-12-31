//! Device policy and literal text mapping for the external keyboard.
use crate::Result;
use evdev::KeyCode as K;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const MAX_CHARS: usize = 64;
pub const CHUNKS_PER_SECOND: u32 = 256;

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Us,
    Fa,
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub enum Pace {
    #[default]
    Native,
    Fixed {
        cps: u16,
    },
    Natural {
        cps: u16,
        variation: u16,
        word_ms: u16,
        sentence_ms: u16,
    },
}

impl Pace {
    pub fn validate(self) -> Result<()> {
        match self {
            Self::Native
            | Self::Fixed { cps: 1..=1000 }
            | Self::Natural {
                cps: 1..=1000,
                variation: 0..=50,
                word_ms: 0..=5000,
                sentence_ms: 0..=5000,
            } => Ok(()),
            _ => Err("expected 1–1000 characters/s, 0–50% variation and 0–5000 ms pauses".into()),
        }
    }

    pub fn interval(self, c: char, sample: u32) -> Duration {
        let (cps, percent, extra) = match self {
            Self::Native => return Duration::ZERO,
            Self::Fixed { cps } => (cps, 100, 0),
            Self::Natural {
                cps,
                variation,
                word_ms,
                sentence_ms,
            } => {
                let extra = match c {
                    ' ' | '\t' => word_ms,
                    '.' | '!' | '?' | '؟' | '\n' => sentence_ms,
                    _ => 0,
                };
                let spread = u32::from(variation);
                (cps, 100 - spread + sample % (2 * spread + 1), extra)
            }
        };
        Duration::from_nanos(10_000_000 * u64::from(percent) / u64::from(cps))
            + Duration::from_millis(extra.into())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub default_device: bool,
    pub layout: Layout,
    pub pace: Pace,
    pub stop_on_press: bool,
    pub newline: bool,
    pub tab: bool,
}

impl Settings {
    pub fn describe(self) -> String {
        let pace = match self.pace {
            Pace::Native => "Native".into(),
            Pace::Fixed { cps } => format!("Fixed {cps} chars/s"),
            Pace::Natural {
                cps,
                variation,
                word_ms,
                sentence_ms,
            } => format!(
                "Natural {cps} chars/s ±{variation}% · word {word_ms} ms · sentence {sentence_ms} ms"
            ),
        };
        let on = |flag| if flag { "on" } else { "off" };
        format!(
            "default {} · {} · {pace}\nStop on press {} · Enter {} · Tab {}",
            on(self.default_device),
            if self.layout == Layout::Us {
                "English US"
            } else {
                "Persian"
            },
            on(self.stop_on_press),
            on(self.newline),
            on(self.tab)
        )
    }

    pub fn edit(&mut self, args: &[&str]) -> Result<()> {
        match args {
            ["layout", "us"] => self.layout = Layout::Us,
            ["layout", "fa"] => self.layout = Layout::Fa,
            ["native"] => self.pace = Pace::Native,
            ["fixed", rate] => self.pace = Pace::Fixed { cps: rate.parse()? },
            ["natural", rate, var, word, sentence] => {
                self.pace = Pace::Natural {
                    cps: rate.parse()?,
                    variation: var.parse()?,
                    word_ms: word.parse()?,
                    sentence_ms: sentence.parse()?,
                }
            }
            [key, value @ ("on" | "off")] => {
                let flag = match *key {
                    "default" => &mut self.default_device,
                    "stop-on-press" => &mut self.stop_on_press,
                    "newline" => &mut self.newline,
                    "tab" => &mut self.tab,
                    _ => return Err("unknown streaming switch".into()),
                };
                *flag = *value == "on";
            }
            _ => {
                return Err(concat!(
                    "expected layout us|fa, native, fixed CPS, ",
                    "natural CPS VAR_PERCENT WORD_MS SENTENCE_MS, ",
                    "or default|stop-on-press|newline|tab on|off"
                )
                .into());
            }
        }
        self.pace.validate()
    }

    pub fn keys(self, c: char) -> Option<Vec<K>> {
        match c {
            ' ' => return Some(vec![K::KEY_SPACE]),
            '\n' if self.newline => return Some(vec![K::KEY_ENTER]),
            '\t' if self.tab => return Some(vec![K::KEY_TAB]),
            _ => (),
        }
        // XKB us(basic) and ir(pes), in physical evdev row order.
        let rows: &[(u16, &str, &str)] = match self.layout {
            Layout::Us => &[
                (41, "`", "~"),
                (2, "1234567890-=", "!@#$%^&*()_+"),
                (16, "qwertyuiop[]", "QWERTYUIOP{}"),
                (30, "asdfghjkl;'", "ASDFGHJKL:\""),
                (43, "\\", "|"),
                (44, "zxcvbnm,./", "ZXCVBNM<>?"),
            ],
            Layout::Fa => &[
                (41, "\u{200d}", "÷"),
                (2, "۱۲۳۴۵۶۷۸۹۰-=", "!٬٫﷼٪×،*)(ـ+"),
                (16, "ضصثقفغعهخحجچ", "ًٌٍَُِّْ][}{"),
                (30, "شسیبلاتنمکگ", "ؤئيإأآة»«:؛"),
                (43, "\\", "|"),
                (44, "ظطزرذدپو./", "كٓژٰ\u{200c}ٔء><؟"),
            ],
        };
        for &(start, plain, shift) in rows {
            for (s, shifted) in [(plain, false), (shift, true)] {
                if let Some(i) = s.chars().position(|v| v == c) {
                    let key = K(start + i as u16);
                    return Some(if shifted {
                        vec![K::KEY_LEFTSHIFT, key]
                    } else {
                        vec![key]
                    });
                }
            }
        }
        if self.layout == Layout::Fa {
            if let Some(i) = "1234567890".find(c) {
                return Some(vec![K::KEY_LEFTSHIFT, K::KEY_RIGHTALT, K(2 + i as u16)]);
            }
            // Selected third-level punctuation and distinct letter variants.
            let key = match c {
                '`' => 2,
                '@' => 3,
                '#' => 4,
                '$' => 5,
                '%' => 6,
                '^' => 7,
                '&' => 8,
                '_' => 12,
                '−' => 13,
                'ى' => 32,
                'ۀ' => 34,
                'ٱ' => 35,
                ';' => 39,
                '"' => 40,
                '~' => 41,
                '…' => 50,
                ',' => 51,
                '\'' => 52,
                '?' => 53,
                _ => return None,
            };
            return Some(vec![K::KEY_RIGHTALT, K(key)]);
        }
        None
    }
}
