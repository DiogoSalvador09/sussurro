//! Is this a real word? Asks the Windows spell checker (the dictionaries
//! Windows already has for your languages), in English and Portuguese.
//!
//! Used before learning "misheard -> right": if the misheard form is a real
//! word ("security"), replacing it every time would break normal dictation, so
//! only the spelling is learned. Call on a thread where COM is initialised.

use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, ISpellingError, SpellCheckerFactory};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::HSTRING;

const LANGS: &[&str] = &["en-US", "en-GB", "pt-PT"];

pub struct Speller {
    checkers: Vec<ISpellChecker>,
}

impl Speller {
    /// None when Windows has no spell checker for any of the languages.
    pub fn new() -> Option<Speller> {
        unsafe {
            let f: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let checkers: Vec<ISpellChecker> = LANGS
                .iter()
                .filter(|l| f.IsSupported(&HSTRING::from(**l)).map(|b| b.as_bool()).unwrap_or(false))
                .filter_map(|l| f.CreateSpellChecker(&HSTRING::from(*l)).ok())
                .collect();
            (!checkers.is_empty()).then_some(Speller { checkers })
        }
    }

    /// True when any of the dictionaries knows `word`.
    pub fn is_real(&self, word: &str) -> bool {
        self.checkers.iter().any(|c| unsafe {
            let Ok(errors) = c.Check(&HSTRING::from(word)) else {
                return false;
            };
            let mut e: Option<ISpellingError> = None;
            // S_OK with an error = misspelled; S_FALSE / nothing = spelled right.
            errors.Next(&mut e).is_ok() && e.is_none()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    #[test]
    fn knows_real_words() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let Some(s) = Speller::new() else {
            eprintln!("spell: no dictionaries, skipped");
            return; // no dictionaries on this machine (e.g. CI)
        };
        assert!(s.is_real("security"));
        assert!(s.is_real("field"));
        assert!(!s.is_real("Mochu"));
        assert!(!s.is_real("Higsfield"));
        assert!(!s.is_real("seacurity"));
    }
}
