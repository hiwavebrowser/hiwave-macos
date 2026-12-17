//! LOCALE-FROM-HOST: the languages the user chose in the OS, as one source for everything a page or a server can see of them:
//! `navigator.language` / `navigator.languages`, the `Accept-Language` request header, and (when the engine's own Intl takes
//! over, INTL-ON) Intl's default locale. Nothing else may spell a language.
//!
//! Shape (Chrome 148.0.7778.216, measured): `navigator.languages` is the OS preferred languages in order (`en-GB` is `["en-GB"]`).
//! The header follows each regional tag with its base language unless that is already listed (`en-GB` is `en-GB,en;q=0.9`;
//! `fr-FR, en-US` is `fr-FR,fr;q=0.9,en-US;q=0.8,en;q=0.7`): the first entry has no q, each later one q 0.9, 0.8, ... down to 0.1.
//!
//! Not pinned (needs Chrome on a Mac): how Chrome canonicalizes tags it has no UI locale for (`ja-JP` gave `ja`, script tags such
//! as `zh-Hans-CN`), where the base language lands when two listed variants share it (`en-GB, en-US`), and what it does with a
//! longer OS list beyond the order above. [`canonical`] drops a script subtag
//! when a region follows (`zh-Hans-CN` is `zh-CN`) and nothing else.

use std::sync::RwLock;

/// What a host with no usable language setting gets (Chrome's own default).
const FALLBACK: &str = "en-US";

static OVERRIDE: RwLock<Option<Vec<String>>> = RwLock::new(None);

/// Set the language list instead of reading the OS (a test, or a user setting the app owns). `None` goes back to the OS.
pub fn set_host_languages(list: Option<Vec<String>>) {
    *OVERRIDE.write().unwrap() = list.map(|l| l.iter().filter_map(|t| canonical(t)).collect());
}

/// The user's preferred languages, in order, as BCP 47 tags (`en-GB`, never `en_GB.UTF-8`). Never empty.
pub fn host_languages() -> Vec<String> {
    if let Some(list) = OVERRIDE.read().unwrap().as_ref() {
        if !list.is_empty() {
            return list.clone();
        }
    }
    let mut list: Vec<String> = Vec::new();
    for tag in sys_locale::get_locales() {
        if let Some(tag) = canonical(&tag) {
            if !list.contains(&tag) {
                list.push(tag);
            }
        }
    }
    if list.is_empty() {
        list.push(FALLBACK.to_string());
    }
    list
}

/// `tag` as Chrome spells it: `_` is `-`, no encoding or modifier (`.UTF-8`, `@euro`), language lower case, region upper case, and
/// no script subtag when a region follows. `None` for what is not a language (`C`, `POSIX`, empty).
pub fn canonical(tag: &str) -> Option<String> {
    let tag = tag.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    let mut parts = tag.split('-').filter(|p| !p.is_empty());
    let language = parts.next()?.to_ascii_lowercase();
    if language == "c" || language == "posix" || !(2..=3).contains(&language.len()) || !language.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let (mut script, mut region) = (None, None);
    for part in parts {
        let all_alpha = part.bytes().all(|b| b.is_ascii_alphabetic());
        if part.len() == 4 && all_alpha && script.is_none() && region.is_none() {
            let mut s = part.to_ascii_lowercase();
            s[..1].make_ascii_uppercase();
            script = Some(s);
        } else if region.is_none() && ((part.len() == 2 && all_alpha) || (part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))) {
            region = Some(part.to_ascii_uppercase());
        }
    }
    Some(match (script, region) {
        (_, Some(region)) => format!("{language}-{region}"),
        (Some(script), None) => format!("{language}-{script}"),
        (None, None) => language,
    })
}

/// `list` with each regional tag followed by its base language, unless that is listed already (anywhere).
pub fn expand(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in list {
        if !out.contains(tag) {
            out.push(tag.clone());
        }
        if let Some((base, _)) = tag.split_once('-') {
            if !list.iter().any(|t| t == base) && !out.iter().any(|t| t == base) {
                out.push(base.to_string());
            }
        }
    }
    out
}

/// `navigator.languages`: the host languages as they are, as Chrome reports them (`en-GB` is `["en-GB"]`; the header adds the
/// base language, this list does not).
pub fn navigator_languages() -> Vec<String> {
    host_languages()
}

/// `navigator.language`: the first of them.
pub fn navigator_language() -> String {
    navigator_languages().into_iter().next().unwrap_or_else(|| FALLBACK.to_string())
}

/// The `Accept-Language` header for `languages`: the first with no q, then q 0.9, 0.8, ... never below 0.1.
pub fn accept_language_for(languages: &[String]) -> String {
    let mut out = String::new();
    for (i, tag) in languages.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(tag);
        if i > 0 {
            let q = 10usize.saturating_sub(i).max(1);
            out.push_str(&format!(";q=0.{q}"));
        }
    }
    out
}

/// The `Accept-Language` header the host's languages give: the list [`navigator_languages`] returns, expanded with base languages.
pub fn accept_language() -> String {
    accept_language_for(&expand(&host_languages()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    /// Chrome 148.0.7778.216 (headful, Linux, fresh profile): en-US sent `en-US,en;q=0.9`, en-GB `en-GB,en;q=0.9`, de-DE
    /// `de-DE,de;q=0.9`.
    #[test]
    fn a_regional_language_is_followed_by_its_base_language() {
        assert_eq!(accept_language_for(&expand(&tags(&["en-US"]))), "en-US,en;q=0.9");
        assert_eq!(accept_language_for(&expand(&tags(&["en-GB"]))), "en-GB,en;q=0.9");
        assert_eq!(accept_language_for(&expand(&tags(&["de-DE"]))), "de-DE,de;q=0.9");
    }

    /// The header a French user with English second sends in every Chrome: each regional tag, then its base, q down by 0.1.
    #[test]
    fn several_languages_step_the_q_value_down_by_a_tenth() {
        let list = expand(&tags(&["fr-FR", "en-US"]));
        assert_eq!(list, tags(&["fr-FR", "fr", "en-US", "en"]));
        assert_eq!(accept_language_for(&list), "fr-FR,fr;q=0.9,en-US;q=0.8,en;q=0.7");
    }

    #[test]
    fn a_base_language_already_listed_is_not_added_again() {
        assert_eq!(expand(&tags(&["en-GB", "en"])), tags(&["en-GB", "en"]));
        assert_eq!(expand(&tags(&["en-GB", "en-US", "en"])), tags(&["en-GB", "en-US", "en"]));
        // Where the base lands when two variants share it (en-GB, en-US) is not pinned: Chrome on a Mac has to say.
        assert_eq!(accept_language_for(&tags(&["ja"])), "ja");
    }

    #[test]
    fn the_q_value_never_goes_below_a_tenth() {
        let many: Vec<String> = (0..14).map(|i| format!("x{}", (b'a' + i as u8) as char)).collect();
        let header = accept_language_for(&many);
        assert!(header.ends_with(";q=0.1"), "{header}");
        assert!(!header.contains("q=0.0"), "{header}");
    }

    #[test]
    fn os_spellings_become_bcp_47_tags() {
        assert_eq!(canonical("en_GB.UTF-8").as_deref(), Some("en-GB"));
        assert_eq!(canonical("de_DE@euro").as_deref(), Some("de-DE"));
        assert_eq!(canonical("EN-us").as_deref(), Some("en-US"));
        assert_eq!(canonical("zh-Hans-CN").as_deref(), Some("zh-CN"));
        assert_eq!(canonical("sr-Latn").as_deref(), Some("sr-Latn"));
        assert_eq!(canonical("es-419").as_deref(), Some("es-419"));
        assert_eq!(canonical("C"), None);
        assert_eq!(canonical("POSIX"), None);
        assert_eq!(canonical(""), None);
    }

    /// One test owns the override (it is process-wide).
    #[test]
    fn what_a_page_and_a_server_see_come_from_one_list() {
        set_host_languages(Some(tags(&["en_GB.UTF-8", "fr-FR"])));
        assert_eq!(host_languages(), tags(&["en-GB", "fr-FR"]));
        assert_eq!(navigator_languages(), tags(&["en-GB", "fr-FR"]), "Chrome's list is the OS list: no base languages");
        assert_eq!(navigator_language(), "en-GB");
        assert_eq!(accept_language(), "en-GB,en;q=0.9,fr-FR;q=0.8,fr;q=0.7");
        set_host_languages(Some(Vec::new()));
        assert!(!host_languages().is_empty(), "an empty setting falls back to the OS, and the OS to en-US");
        set_host_languages(None);
    }
}
