//! The forms of a language tag.
use icu_locale::{Locale, LocaleCanonicalizer, LocaleExpander};
use sg_vm::TagForm;

thread_local! {
    /// `None` would mean that the data built into the app is damaged.
    static TOOLS: Option<(LocaleCanonicalizer, LocaleExpander)> = tools();
}

fn tools() -> Option<(LocaleCanonicalizer, LocaleExpander)> {
    let data = boa_icu_provider::buffer();
    let expander = || LocaleExpander::try_new_extended_with_buffer_provider(&data).ok();
    let canonicalizer = LocaleCanonicalizer::try_new_with_expander_with_buffer_provider(&data, expander()?).ok()?;
    Some((canonicalizer, expander()?))
}

/// `tag` in the form `form`, of any language. `None` for what is no tag, and for a tag that has more to it than a
/// language, a script and a region: those were not compared with Chrome.
pub fn retag(form: TagForm, tag: &str) -> Option<String> {
    let mut locale = Locale::try_from_str(tag).ok()?;
    if !locale.extensions.is_empty() || !locale.id.variants.is_empty() {
        return None;
    }
    TOOLS.with(|tools| {
        let (canonicalizer, expander) = tools.as_ref()?;
        canonicalizer.canonicalize(&mut locale);
        match form {
            TagForm::Canonical => {}
            TagForm::Likely => {
                expander.maximize(&mut locale.id);
            }
            TagForm::Short => {
                expander.minimize(&mut locale.id);
            }
        }
        Some(locale.to_string())
    })
}
