//! The emoji table (emoji-mart v5 ids, zh names and keywords): the picker in
//! the UI and the `data-emoji-id` attribute on paste both read it.

/// One line per emoji: category, id, char, zh name, en name, keywords, emoticons.
pub const TSV: &str = include_str!("emoji.tsv");

/// The character for an emoji-mart id (`chestnut` → 🌰).
pub fn by_id(id: &str) -> Option<&'static str> {
    TSV.lines().find_map(|l| {
        let mut f = l.split('\t').skip(1);
        (f.next()? == id).then(|| f.next()).flatten()
    })
}

/// Whether `s` is one of the table's emoji characters. A set made once: a Markdown file asks it
/// for every quote (`> 💡 body`, a callout as exported), and scanning the table each time took
/// half a second on a 100 MB file.
pub fn is_emoji(s: &str) -> bool {
    static SET: std::sync::LazyLock<std::collections::HashSet<&'static str>> =
        std::sync::LazyLock::new(|| TSV.lines().filter_map(|l| l.split('\t').nth(2)).collect());
    SET.contains(s)
}
