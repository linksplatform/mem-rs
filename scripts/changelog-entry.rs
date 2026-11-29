const INSERT_MARKER: &str = "<!-- changelog-insert-here -->";
const EMPTY_CHANGELOG: &str = "# Changelog\n\n\
    All notable changes to this project will be documented in this file.\n\n\
    The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),\n\
    and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).\n\n\
    <!-- changelog-insert-here -->\n";

pub fn prepend_release(content: &str, version: &str, date: &str, fragments: &str) -> String {
    let content = if content.is_empty() { EMPTY_CHANGELOG } else { content };
    let mut prefix_len = 0;
    let mut has_marker = false;
    for line in content.split_inclusive('\n') {
        if line.starts_with("## [") {
            break;
        }
        prefix_len += line.len();
        if line.trim_end() == INSERT_MARKER {
            has_marker = true;
            break;
        }
    }

    let (prefix, history) = content.split_at(prefix_len);
    let prefix = prefix.trim_end();
    let separator = if prefix.is_empty() {
        ""
    } else if has_marker {
        "\n"
    } else {
        "\n\n"
    };
    format!(
        "{prefix}{separator}## [{version}] - {date}\n\n{}\n\n{}",
        fragments.trim(),
        history.trim_start()
    )
}
