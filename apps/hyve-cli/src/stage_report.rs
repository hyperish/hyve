//! What `build` stages report for `hyve build` to show last
//! (`docs/01-dx-and-dsl.md`, 정적 사이트): `hyve` names a file in
//! `HYVE_STAGE_REPORT`, and a stage appends tab-separated records to it.
//! The one record so far is `site\t<package>\t<folder>`, a static site's
//! folder (serge's static export). Records `hyve` does not know are
//! skipped, and a stage that does not know the variable reports nothing.

use std::path::Path;

use crate::term::{accent, bold, dim, good, symbols};

/// The environment variable naming the report file.
pub(crate) const VAR: &str = "HYVE_STAGE_REPORT";

/// The lines `hyve build` prints after everything else for `report`, with
/// folders shown relative to `here` when they are under it.
pub(crate) fn lines(report: &str, here: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    for record in report.lines() {
        let mut fields = record.split('\t');
        if let (Some("site"), Some(package), Some(folder), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        {
            let folder = shown(folder, here);
            out.push(format!(
                "{} {} static site {}",
                good(symbols().done).for_stderr(),
                bold(package).for_stderr(),
                dim(&folder).for_stderr()
            ));
            out.push(format!(
                "  deploy: {}",
                accent(format!("wrangler pages deploy {}", shell_word(&folder))).for_stderr()
            ));
        }
    }
    out
}

/// `folder` relative to `here` when it is inside it.
fn shown(folder: &str, here: Option<&Path>) -> String {
    let path = Path::new(folder);
    match here.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rel) if !rel.as_os_str().is_empty() => rel.display().to_string(),
        _ => folder.to_owned(),
    }
}

/// `word` as one shell word: as it is when it has nothing a shell reads
/// specially, else in single quotes.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-+=:@%,".contains(&b));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: Vec<String>) -> Vec<String> {
        lines
            .into_iter()
            .map(|l| console::strip_ansi_codes(&l).into_owned())
            .collect()
    }

    #[test]
    fn a_site_record_becomes_its_folder_and_deploy_line() {
        let report =
            "site\tdocs\t/work/app/target/serge-site/docs\nnews\tsomething else\nsite\tbad\n";
        let shown = plain(lines(report, Some(Path::new("/work/app"))));
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(
            shown[0].ends_with("docs static site target/serge-site/docs"),
            "{shown:?}"
        );
        assert_eq!(
            shown[1],
            "  deploy: wrangler pages deploy target/serge-site/docs"
        );
        let elsewhere = plain(lines(
            "site\tdocs\t/tmp/my site\n",
            Some(Path::new("/work")),
        ));
        assert_eq!(
            elsewhere[1],
            "  deploy: wrangler pages deploy '/tmp/my site'"
        );
        assert!(lines("", None).is_empty());
    }

    #[test]
    fn shell_words_are_quoted_only_when_needed() {
        assert_eq!(shell_word("target/serge-site/a"), "target/serge-site/a");
        assert_eq!(shell_word("it's"), r"'it'\''s'");
        assert_eq!(shell_word("a$b"), "'a$b'");
    }
}
