//! Recognize generated archives and summaries that describe tool activity.
//! Search can still return these as source evidence when other matches run out.

pub fn is_source_summary(summary: &str) -> bool {
    let first_line = summary.trim().lines().next().unwrap_or_default();
    if first_line.starts_with("Local session archive (")
        || (first_line.starts_with("Consolidated ")
            && first_line.ends_with(" overlapping fragments:"))
    {
        return true;
    }

    let line = first_line.to_ascii_lowercase();
    let line = line.strip_prefix("the ").unwrap_or(&line);
    let line = line
        .strip_prefix("user ")
        .or_else(|| line.strip_prefix("assistant "))
        .unwrap_or(line);
    let opening = line.split(". ").next().unwrap_or(line);
    if opening.starts_with("searched ")
        && opening.contains(" files ")
        && opening.contains("filesystem")
    {
        return true;
    }

    // The local extractor and older provider responses used these forms for
    // one-off commands and file operations. Keep conclusions that span lines.
    if summary.trim().contains('\n') {
        return false;
    }
    let line = line.split(" (as of ").next().unwrap_or(line);
    [
        "executed the command ",
        "executed a command ",
        "ran the command ",
        "ran a command ",
        "ran `",
        "issued the command ",
        "command `",
        "bash command ",
        "shell command ",
        "bash tool ",
        "shell tool ",
        "read the file `",
        "created the file `",
        "searched the filesystem ",
        "search returned ",
    ]
    .iter()
    .any(|prefix| line.starts_with(prefix))
        || (line.starts_with("modified `") && line.ends_with(" during the session."))
        || line
            .strip_prefix('`')
            .and_then(|text| text.split_once('`'))
            .is_some_and(|(_, tail)| tail.starts_with(" command "))
}
